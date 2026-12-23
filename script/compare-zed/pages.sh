# pages.sh <qstar|zed> <run folder> <hold-ms>: pages through the project while the screen is
# watched. Needs QAPP, WORK and REAL_HOME, like measure.sh; score it with pages.py.
C=$(cd "$(dirname "$0")" && pwd); R=$2; [ -e "$R" ] && { echo "Choose a fresh run name. Keeping $R"; exit 1; }
bash $C/setup.sh $1 $R; bash $C/launch.sh $1 $R; P=$(cat $R/editor.pid); $C/winwait $P >/dev/null; sleep 2
osascript -e "tell application \"System Events\" to tell (first process whose unix id is $P)
set frontmost to true
set position of window 1 to {100, 60}
set size of window 1 to {1440, 900}
end tell" >/dev/null
sleep 14; $C/pages $P 480 200 600 420 $3 > $R/pages.txt; sleep 0.5
F=$(osascript -e 'tell application "System Events" to unix id of first process whose frontmost is true'); [ "$F" = "$P" ] || echo "NOT IN FRONT"
kill $P; for k in $P; do while kill -0 $k 2>/dev/null; do sleep 0.1; done; done; sleep 1
