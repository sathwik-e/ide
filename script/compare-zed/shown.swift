// shown <pid> <x> <y> <width> <height> <keys> [pause]: how long after a key press the
// display shows the letter. On the empty line above the cursor it types a
// letter and takes it back, over and over, at uneven moments, and watches that
// part of the screen (points from the top left of the main display) through
// ScreenCaptureKit, which says when each picture went to the display. First it
// learns which pixels are the letter's, so nothing else on screen counts.
// The same for any app. Prints one line per key: milliseconds, or "missed",
// and when it was pressed. Keys come [pause] to [pause] + 60 ms apart, 180 if
// not given.
import AppKit
import ScreenCaptureKit

let a = CommandLine.arguments
let pid = pid_t(a[1])!, area = CGRect(x: Double(a[2])!, y: Double(a[3])!, width: Double(a[4])!, height: Double(a[5])!), count = Int(a[6])!, pause = a.count > 7 ? UInt32(a[7])! * 1000 : 180_000

var base = mach_timebase_info_data_t(); mach_timebase_info(&base)
func ms(_ ticks: UInt64) -> Double { Double(ticks) * Double(base.numer) / Double(base.denom) / 1e6 }

final class Watcher: NSObject, SCStreamOutput, @unchecked Sendable {
  private let lock = NSLock()
  private var row = 1 // bytes
  private var last: [UInt8] = []
  // Pixels the letter changes, with their green value without and with it.
  private var letter: [(at: Int, off: UInt8, on: UInt8)] = []
  private var states: [(shown: UInt64, typed: Bool)] = []

  func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard let info = (CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first,
      info[.status] as? Int == SCFrameStatus.complete.rawValue, let shown = info[.displayTime] as? UInt64, let image = buffer.imageBuffer else { return }
    CVPixelBufferLockBaseAddress(image, .readOnly); defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
    let pixels = UnsafeRawBufferPointer(start: CVPixelBufferGetBaseAddress(image)!, count: CVPixelBufferGetBytesPerRow(image) * CVPixelBufferGetHeight(image))
    lock.withLock {
      if letter.isEmpty { last = [UInt8](pixels); row = CVPixelBufferGetBytesPerRow(image); return }
      let on = letter.filter { abs(Int(pixels[$0.at]) - Int($0.on)) < abs(Int(pixels[$0.at]) - Int($0.off)) }.count
      let typed = on * 2 > letter.count
      if states.last?.typed != typed { states.append((shown, typed)) }
    }
  }
  var picture: [UInt8] { lock.withLock { last } }
  func learn(_ pairs: [(off: [UInt8], on: [UInt8])]) -> Int {
    var found: [(at: Int, off: UInt8, on: UInt8)] = []
    let (off, on) = pairs[0]
    for i in stride(from: 1, to: off.count, by: 4) where abs(Int(on[i]) - Int(off[i])) > 40 {
      if pairs.allSatisfy({ abs(Int($0.off[i]) - Int(off[i])) < 6 && abs(Int($0.on[i]) - Int(on[i])) < 6 }) { found.append((i, off[i], on[i])) }
    }
    // The letter is on the top line of what changed; suggestions open below.
    let top = found.map { $0.at / row }.min() ?? 0
    found.removeAll { $0.at / row > top + 34 }
    let left = found.map { $0.at % row }.min() ?? 0
    found.removeAll { $0.at % row > left + 4 * 40 }
    lock.withLock { letter = found; states = [] }
    return found.count
  }
  func shown(_ typed: Bool, after pressed: UInt64) -> UInt64? { lock.withLock { states.first { $0.shown > pressed && $0.typed == typed }?.shown } }
}

let source = CGEventSource(stateID: .hidSystemState)
func key(_ code: CGKeyCode, _ text: String?) {
  for down in [true, false] {
    let e = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)!
    if let u = text.map({ Array($0.utf16) }) { e.keyboardSetUnicodeString(stringLength: u.count, unicodeString: u) }
    e.postToPid(pid)
    if down { usleep(20_000) }
  }
}
func type(_ letter: Bool) { letter ? key(7, "x") : key(51, nil) }

let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
let display = content.displays.first { $0.displayID == CGMainDisplayID() }!
let setup = SCStreamConfiguration()
setup.sourceRect = area; setup.width = Int(area.width * 2); setup.height = Int(area.height * 2)
setup.minimumFrameInterval = CMTime(value: 1, timescale: 120); setup.queueDepth = 8; setup.showsCursor = false
setup.pixelFormat = kCVPixelFormatType_32BGRA
let watcher = Watcher()
let stream = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: setup, delegate: nil)
try stream.addStreamOutput(watcher, type: .screen, sampleHandlerQueue: DispatchQueue(label: "watch"))
try await stream.startCapture()
key(53, nil); usleep(300_000) // no suggestions open, they would take the arrow
key(126, nil); usleep(700_000) // up, to the empty line
var pairs: [(off: [UInt8], on: [UInt8])] = []
for _ in 0..<3 {
  let off = watcher.picture; type(true); usleep(480_000)
  let on = watcher.picture; type(false); usleep(480_000)
  pairs.append((off, on))
}
let known = watcher.learn(pairs)
if known < 20 { FileHandle.standardError.write("could not make out the letter (\(known) pixels)\n".data(using: .utf8)!); exit(1) }
type(true); usleep(200_000); type(false); usleep(200_000) // a first change of state
for i in 0..<count {
  let pressed = mach_absolute_time(), at = Date().timeIntervalSince1970
  type(i % 2 == 0)
  usleep(useconds_t(pause + UInt32.random(in: 0..<60_000)))
  print(watcher.shown(i % 2 == 0, after: pressed).map { String(format: "%.1f", ms($0 - pressed)) } ?? "missed", String(format: "%.4f", at))
}
key(53, nil); usleep(300_000)
key(125, nil)
try await stream.stopCapture()
