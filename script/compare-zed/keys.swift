// keys <pid> <text> <interval-ms> [repeat]: types `text` into process `pid`,
// one key every interval, with CGEvent posted to that process only.
// "\n" is Return; "<" is Backspace.
import Foundation
import CoreGraphics
import ApplicationServices
let a = CommandLine.arguments
if a.count >= 2 && a[1] == "--trusted" { print(AXIsProcessTrusted()); exit(0) }
let pid = pid_t(a[1])!, text = a[2], ms = Double(a[3])!, rep = a.count > 4 ? Int(a[4])! : 1
// GPUI draws at once, without logging a frame, when a key goes up while a
// change is waiting for the display: the key would then be paired with some
// later frame. Every second or so macOS hands an app a key some 26 ms late,
// so it is held for longer than that: every key gets its own frame.
let hold: UInt32 = 35_000
let src = CGEventSource(stateID: .hidSystemState)
// The first event a process makes takes tens of milliseconds to set up. That
// one goes to this process, before any time is printed, not to the editor.
CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: true)?.postToPid(getpid())
func send(_ code: CGKeyCode, _ ch: String?) {
  for down in [true, false] {
    let e = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: down)!
    if let ch = ch { let u = Array(ch.utf16); e.keyboardSetUnicodeString(stringLength: u.count, unicodeString: u) }
    e.postToPid(pid)
    if down { usleep(hold) }
  }
}
// "v" = Page Down, "^" = Page Up when the text is only those.
let map: [Character: CGKeyCode] = ["a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,"q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"o":31,"u":32,"i":34,"p":35,"l":37,"j":38,"k":40,"n":45,"m":46," ":49]
for _ in 0..<rep {
  for c in text {
    print(String(format: "%.4f", Date().timeIntervalSince1970)); fflush(stdout)
    if c == "\n" { send(36, nil) } else if c == "<" { send(51, nil) } else if c == "v" && text.allSatisfy({ $0 == "v" }) { send(121, nil) } else if c == "^" { send(116, nil) } else { send(map[c] ?? 0, String(c)) }
    usleep(useconds_t(max(0, ms - Double(hold) / 1000) * 1000))
  }
}
