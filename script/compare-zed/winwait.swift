// winwait <pid>: waits until the process has a window on screen, prints when
// (seconds since 1970). Polls every 2 ms in one process, so the answer
// doesn't include starting a new program for each look.
import Foundation
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let end = Date().timeIntervalSince1970 + 15
while Date().timeIntervalSince1970 < end {
  let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
  for w in list where (w[kCGWindowOwnerPID as String] as? Int) == pid && (w[kCGWindowLayer as String] as? Int) == 0 {
    let b = w[kCGWindowBounds as String] as? [String: Any]
    if let h = b?["Height"] as? Double, h > 200 { print(String(format: "%.4f", Date().timeIntervalSince1970)); exit(0) }
  }
  usleep(2_000)
}
exit(1)
