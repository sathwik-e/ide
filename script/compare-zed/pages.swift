// pages <pid> <x> <y> <width> <height> <hold-ms> [<apart-ms>]: how long after Page Down or
// Page Up the display shows the next page. Presses each 40 times, one every
// 50 ms or, given apart-ms, that long and up to 60 ms more. A page that takes
// longer than the keys are apart is counted for the next key, so to compare
// slower editors, keep them well apart. Watches that part of the screen (points from the top left of the
// main display) through ScreenCaptureKit, which says when each picture went to
// the display. It needs no frame log, so it checks what the log says. Prints
// one line per key: D or U with its number, milliseconds until most of the
// text changed or "missed", and when it was pressed.
import AppKit
import ScreenCaptureKit

let a = CommandLine.arguments
let pid = pid_t(a[1])!, area = CGRect(x: Double(a[2])!, y: Double(a[3])!, width: Double(a[4])!, height: Double(a[5])!), hold = useconds_t(Double(a[6])! * 1000)
let apart = a.count > 7 ? useconds_t(Double(a[7])! * 1000) : nil

var base = mach_timebase_info_data_t(); mach_timebase_info(&base)
func ms(_ ticks: UInt64) -> Double { Double(ticks) * Double(base.numer) / Double(base.denom) / 1e6 }

final class Watcher: NSObject, SCStreamOutput, @unchecked Sendable {
  private let lock = NSLock()
  private var last: [UInt8] = []
  private var pages: [UInt64] = []
  func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard let info = (CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first,
      info[.status] as? Int == SCFrameStatus.complete.rawValue, let shown = info[.displayTime] as? UInt64, let image = buffer.imageBuffer else { return }
    CVPixelBufferLockBaseAddress(image, .readOnly); defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
    let row = CVPixelBufferGetBytesPerRow(image), height = CVPixelBufferGetHeight(image)
    let pixels = UnsafeRawBufferPointer(start: CVPixelBufferGetBaseAddress(image)!, count: row * height)
    // The green value of every pixel: text is thin, so nothing is skipped.
    let now = stride(from: 1, to: pixels.count, by: 4).map { pixels[$0] }
    lock.withLock {
      if last.count == now.count {
        var changed = 0, text = 0
        for i in now.indices {
          let was = last[i] > 90, is_ = now[i] > 90
          if was || is_ { text += 1; if was != is_ { changed += 1 } }
        }
        // A new page changes most of its text; a cursor, hint or color doesn't.
        if text > 0, changed * 3 > text { pages.append(shown) }
      }
      last = now
    }
  }
  func shown(after pressed: UInt64) -> UInt64? { lock.withLock { pages.first { $0 > pressed } } }
}

let source = CGEventSource(stateID: .hidSystemState)
CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true)?.postToPid(getpid())
func key(_ code: CGKeyCode) {
  for down in [true, false] {
    CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)!.postToPid(pid)
    if down { usleep(hold) }
  }
}
let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
let display = content.displays.first { $0.displayID == CGMainDisplayID() }!
let setup = SCStreamConfiguration()
setup.sourceRect = area; setup.width = Int(area.width); setup.height = Int(area.height)
setup.minimumFrameInterval = CMTime(value: 1, timescale: 120); setup.queueDepth = 8; setup.showsCursor = false
setup.pixelFormat = kCVPixelFormatType_32BGRA
let watcher = Watcher()
let stream = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: setup, delegate: nil)
try stream.addStreamOutput(watcher, type: .screen, sampleHandlerQueue: DispatchQueue(label: "watch", qos: .userInteractive))
try await stream.startCapture()
usleep(700_000)
var pressed: [(String, UInt64, Double)] = []
for (name, code) in [("D", CGKeyCode(121)), ("U", CGKeyCode(116))] {
  for i in 0..<40 {
    pressed.append(("\(name)\(i)", mach_absolute_time(), Date().timeIntervalSince1970))
    key(code); usleep((apart.map { $0 + .random(in: 0..<60_000) } ?? 50_000) - hold)
  }
  usleep(300_000)
}
usleep(300_000)
for (name, at, clock) in pressed {
  print(name, watcher.shown(after: at).map { String(format: "%.1f", ms($0 - at)) } ?? "missed", String(format: "%.4f", clock))
}
try await stream.stopCapture()
