// cpu <pid>...: each pid's CPU time (user + system) in ms and footprint in MB
import Foundation
import Darwin
var tb = mach_timebase_info_data_t(); mach_timebase_info(&tb)
for a in CommandLine.arguments.dropFirst() {
  let pid = pid_t(a)!
  var info = rusage_info_v4()
  let r = withUnsafeMutablePointer(to: &info) { p in
    p.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) } }
  if r != 0 { print(a, "gone"); continue }
  let ns = Double(info.ri_user_time + info.ri_system_time) * Double(tb.numer) / Double(tb.denom)
  print(a, String(format: "%.1f", ns / 1e6), String(format: "%.1f", Double(info.ri_phys_footprint) / 1048576))
}
