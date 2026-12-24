#!/bin/bash
# threeway.sh <qstar|zed|vscode|sublime> <new run folder>: one run of one editor, all of it
# measured from outside, so the same way for any app. The editor alone: fresh
# profile, no extensions, no AI and no language server, on the 12,000-line Rust
# project. Needs a signed-in, unlocked Mac that nobody is using. threeway.py
# adds the runs up. QAPP is the QStar.app to test.
set -eu
E=$1; D=$2; S=$(cd "$(dirname "$0")" && pwd); WORK=${WORK:-${TMPDIR:-/tmp}/qstar-vs-zed}
for t in keys winwait cpu shown pages; do [ -x "$S/$t" ] || swiftc -O "$S/$t.swift" -o "$S/$t"; done
mkdir "$D" || { echo "Choose a fresh run name. Keeping $D" >&2; exit 1; }
mkdir -p "$D/home" "$D/tmp"; [ -d "$WORK/proj-template" ] || python3 -I "$S/gen.py" "$WORK/proj-template"
cp -R "$WORK/proj-template" "$D/proj"; F="$D/proj/src/main.rs"
case $E in
  qstar) mkdir -p "$D/home/Library/Application Support/qstar"
    printf '{ "tour_seen": true, "auto_update": false, "check_for_updates": false }\n' > "$D/home/Library/Application Support/qstar/settings.json"
    set -- "${QAPP:-$S/../../target/release/bundle/QStar.app}/Contents/MacOS/qstar" "$D/proj" "$F:6000:1";;
  zed) mkdir -p "$D/data/config"
    printf '{ "telemetry": { "diagnostics": false, "metrics": false }, "auto_update": false, "disable_ai": true, "enable_language_server": false, "buffer_font_size": 14, "session": { "trust_all_worktrees": true } }\n' > "$D/data/config/settings.json"
    set -- /Applications/Zed.app/Contents/MacOS/zed --user-data-dir "$D/data" "$D/proj" "$F:6000:1";;
  vscode) mkdir -p "$D/data/User"
    printf '{ "telemetry.telemetryLevel": "off", "workbench.startupEditor": "none", "security.workspace.trust.enabled": false, "update.mode": "none", "extensions.autoUpdate": false, "extensions.autoCheckUpdates": false, "chat.disableAIFeatures": true, "workbench.secondarySideBar.defaultVisibility": "hidden", "editor.fontSize": 14 }\n' > "$D/data/User/settings.json"
    set -- "/Applications/Visual Studio Code.app/Contents/MacOS/Code" --user-data-dir "$D/data" --extensions-dir "$D/ext" --new-window --skip-welcome --skip-release-notes "$D/proj" --goto "$F:6000:1";;
  sublime) U="$D/home/Library/Application Support/Sublime Text/Packages/User"; mkdir -p "$U"
    printf '{ "update_check": false, "hot_exit": "disabled", "scroll_speed": 0, "auto_complete": false, "font_size": 14, "theme": "Default Dark.sublime-theme", "color_scheme": "Mariana.sublime-color-scheme" }\n' > "$U/Preferences.sublime-settings"
    # scroll_speed 0: it glides from page to page otherwise, and has no moment when the page is there.
    # auto_complete off: no other editor here opens suggestions for the letter, and its list touches it.
    FIXED=$D/home # Sublime Text asks macOS, not $HOME, where the settings go.
    set -- "/Applications/Sublime Text.app/Contents/MacOS/sublime_text" "$D/proj" "$F";;
  *) exit 2;;
esac
[ -x "$1" ] || { echo "Missing $1" >&2; exit 1; }
now() { perl -MTime::HiRes=time -e 'printf "%.4f\n", time'; }
tree() { local p; echo "$1"; for p in $(pgrep -P "$1" || true); do tree "$p"; done; }
sum() { "$S/cpu" $(tree $P) | awk '{s+=$2} END {printf "%.1f", s}'; }
# Where the text starts: Zed has its file list on the right, Sublime Text a narrow one.
X=420; [ $E = zed ] && X=110; [ $E = sublime ] && X=320
now > "$D/t0"
# VS Code asks macOS for its keychain, which lives in the home folder, so it keeps
# the real one. Its profile and extensions are still its own.
H=$D/home; [ $E = vscode ] && H=$HOME
env HOME="$H" ${FIXED:+CFFIXED_USER_HOME="$FIXED"} TMPDIR="$D/tmp/" PATH=/usr/bin:/bin:/usr/sbin:/sbin "$@" > /dev/null 2> "$D/err.txt" & P=$!
echo $P > "$D/editor.pid"
# Asked to quit, an editor may ask about the unsaved text and stay.
quit() { local p all=$(tree $P | tail -r); for p in $all; do kill $p 2>/dev/null || true; done
  sleep 3; for p in $all; do kill -9 $p 2>/dev/null || true; done; wait $P 2>/dev/null || true; }
trap quit EXIT
"$S/winwait" $P > "$D/window"; sleep 2
osascript -e "tell application \"System Events\" to tell (first process whose unix id is $P)
set frontmost to true
set position of window 1 to {100, 60}
set size of window 1 to {1440, 900}
end tell" > /dev/null
# Sublime Text takes no line number when started this way: Control-G goes to it.
if [ $E = sublime ]; then
  sleep 1; osascript -e 'tell application "System Events"
keystroke "g" using control down
delay 0.5
keystroke "6000"
delay 0.3
key code 36
end tell' > /dev/null; sleep 15
else sleep 18; fi
{ a=""; n=0; for p in $(tree $P); do a="$a -p $p"; n=$((n+1)); done
  echo "processes $n"; echo "memory $(footprint $a 2>/dev/null | sed -nE 's/^.*(Summary Footprint|Footprint): ([0-9.]+ [KMG]*B).*/\2/p' | tail -1)"
  c=$(sum); sleep 10; echo "idle_cpu $(sum) $c"
  c=$(sum); "$S/pages" $P 480 200 600 420 20 150 > "$D/pages.txt"; echo "page_cpu $(sum) $c"
  sleep 1.5; c=$(sum); "$S/shown" $P $X 140 900 560 40 > "$D/typed.txt"; echo "type_cpu $(sum) $c"
  # What an editor puts off until the typing rests counts too, and at a slower
  # hand it may come after every key.
  sleep 3; echo "typed_cpu $(sum) $c"
  c=$(sum); "$S/shown" $P $X 140 900 560 40 400 > "$D/slow.txt"; sleep 3; echo "slow_cpu $(sum) $c"
} > "$D/numbers.txt"
[ "$(osascript -e 'tell application "System Events" to unix id of first process whose frontmost is true')" = "$P" ] && touch "$D/ok" || echo "not in front at the end"
