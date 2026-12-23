#!/bin/bash
# measure.sh <editor> <dir>: one full run. Writes marks.txt (phase times),
# keys-*.txt (key send times), cpu-*.txt, and frames.txt (from launch.sh).
E=$1; D=$2; S=$(cd "$(dirname "$0")" && pwd)
now() { perl -MTime::HiRes=time -e 'printf "%.4f", time'; }
bash "$S/setup.sh" "$E" "$D" || exit 1
bash "$S/launch.sh" "$E" "$D" || exit 1
P=$(cat "$D/editor.pid")
[[ "$P" =~ ^[1-9][0-9]+$ ]] || exit 1
same_run() {
  # Only the process that opened this exact, fresh benchmark project.
  [[ "$(ps -ww -p "$P" -o command=)" == *" $D/proj/src/main.rs:6000:1" ]]
}
finish_run() {
  if same_run; then kill "$P" 2>/dev/null; fi
}
trap finish_run EXIT
window_time=$("$S/winwait" "$P")
[ -n "$window_time" ] && same_run || exit 1
echo "window $window_time" > "$D"/marks.txt
echo "pid $P" >> "$D"/marks.txt
sleep 2
osascript -e "tell application \"System Events\" to tell (first process whose unix id is $P)
  set frontmost to true
  set position of window 1 to {100, 60}
  set size of window 1 to {1440, 900}
end tell" >/dev/null 2>&1
sleep 25   # language server indexing, first semantic answer
"$S/win" $P >> "$D"/marks.txt
osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $P) to true" >/dev/null 2>&1
sleep 1
front() { same_run || exit 1; osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $P) to true" >/dev/null 2>&1; sleep 0.5; }
# The pid of the app in front, to check the editor stayed there.
infront() { echo "front $(osascript -e 'tell application "System Events" to unix id of first process whose frontmost is true' 2>/dev/null)" >> "$D"/marks.txt; }
lsp() { pgrep -P $P rust-analyzer | head -1; }
L=$(lsp); echo "lsp $L" >> "$D"/marks.txt
front
# Idle, editor focused, cursor blinking.
infront; echo "idle_start $(now)" >> "$D"/marks.txt; "$S/cpu" $P $L > "$D"/cpu-idle-a.txt
sleep 20
infront; echo "idle_end $(now)" >> "$D"/marks.txt; "$S/cpu" $P $L > "$D"/cpu-idle-b.txt
front
# Typing: 264 keys, one every 40 ms (25 a second).
infront; "$S/cpu" $P $L > "$D"/cpu-type-a.txt; echo "type_start $(now)" >> "$D"/marks.txt
"$S/keys" $P "the quick brown fox jumps over the lazy dog
" 40 6 > "$D"/keys-type.txt
infront; sleep 1; echo "type_end $(now)" >> "$D"/marks.txt; "$S/cpu" $P $L > "$D"/cpu-type-b.txt
sleep 3
front
# Scrolling: Page Down 40 times, then Page Up 40 times, one every 50 ms.
infront; "$S/cpu" $P $L > "$D"/cpu-scroll-a.txt; echo "scroll_start $(now)" >> "$D"/marks.txt
"$S/keys" $P "vvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvv" 50 > "$D"/keys-down.txt
"$S/keys" $P "^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^" 50 > "$D"/keys-up.txt
infront; sleep 1; echo "scroll_end $(now)" >> "$D"/marks.txt; "$S/cpu" $P $L > "$D"/cpu-scroll-b.txt
sleep 3
# Memory, with everything it started.
same_run || exit 1
"$S/cpu" $P $(pgrep -P $P) > "$D"/cpu-end.txt
# The graphics driver holds some 50 MB of scratch memory while a window draws
# and drops it in between, so one reading can be that far off for either
# editor. Nine readings, half a second apart; the middle one counts.
for i in 1 2 3 4 5 6 7 8 9; do "$S/cpu" $P; sleep 0.5; done > "$D"/mem.txt
finish_run
trap - EXIT
sleep 3
if same_run; then echo "Benchmark editor did not exit" >&2; exit 1; fi
