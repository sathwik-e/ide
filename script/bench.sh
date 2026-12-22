#!/bin/bash
# Measures QStar on this Mac, and VS Code the same way if it's installed,
# and writes what it found (with the machine and versions) to a text file.
#
#   script/bench.sh [results.txt]
#
# 1. `qstar --bench`: QStar measures itself. Whole-frame times while
#    scrolling and typing in a 12,000-line Rust file with rust-analyzer and
#    semantic highlighting running, startup to first frame, idle CPU and
#    memory. (rust-analyzer is used if `rustup component add rust-analyzer`
#    has been run.)
# 2. From outside, the same for both apps: each opens the same folder and
#    the same 12,000-line Go file (neither starts a language server for Go
#    here unless gopls is installed). After SETTLE seconds, the memory of
#    the app and every process it started (helpers, the terminal's shell)
#    is read with macOS's `footprint`, which counts shared memory once:
#    the number Activity Monitor shows. Plus each app's size on disk.
#
# VS Code runs with a fresh, throwaway profile (--user-data-dir and
# --extensions-dir in a temporary folder: no extensions, no telemetry),
# and QStar with a fresh settings folder. Your own settings, windows and
# extensions are never touched. Only the processes this script started
# are stopped.
#
# Environment: QSTAR (the qstar binary; default: this checkout's
# target/release/qstar, else /Applications/QStar.app), QSTAR_APP (the
# bundle to measure on disk), VSCODE_APP, SETTLE (seconds, default 20).
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-bench-results.txt}"
case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
settle="${SETTLE:-20}"
qstar="${QSTAR:-}"
if [ -z "$qstar" ]; then
  if [ -x "$here/target/release/qstar" ]; then qstar="$here/target/release/qstar"; else qstar="/Applications/QStar.app/Contents/MacOS/qstar"; fi
fi
qstar_app="${QSTAR_APP:-/Applications/QStar.app}"
vscode_app="${VSCODE_APP:-/Applications/Visual Studio Code.app}"
[ "$(uname)" = Darwin ] || { echo "This script measures on macOS (it uses footprint)." >&2; exit 1; }
[ -x "$qstar" ] || { echo "No qstar binary at $qstar (build with cargo build --release, or set QSTAR)." >&2; exit 1; }

# A neutral path, so nothing personal shows in titles or results.
work="$(mktemp -d /tmp/qstar-bench.XXXXXX)"
started=()
cleanup() {
  for pid in "${started[@]:-}"; do
    [ -n "$pid" ] && kill_tree "$pid" 2>/dev/null || true
  done
  rm -rf "$work"
}
trap cleanup EXIT

descendants() {
  local pid="$1" child
  for child in $(pgrep -P "$pid" 2>/dev/null); do
    echo "$child"
    descendants "$child"
  done
}
kill_tree() {
  local pid="$1" all
  all="$pid $(descendants "$pid" | tr '\n' ' ')"
  kill $all 2>/dev/null || true
  sleep 2
  kill -9 $all 2>/dev/null || true
}
# Footprint of a process and everything it started, in MB, and how many
# processes that was.
tree_footprint() {
  local pid="$1" pids args="" p total count
  pids="$pid $(descendants "$pid" | tr '\n' ' ')"
  count=0
  for p in $pids; do args="$args -p $p"; count=$((count + 1)); done
  total="$(footprint $args 2>/dev/null | sed -n 's/^.*Summary Footprint: //p' | tail -1)"
  if [ -z "$total" ]; then
    total="$(footprint $args 2>/dev/null | sed -n 's/^.*Footprint: \([0-9.]* [KMG]*B\).*/\1/p' | head -1)"
  fi
  echo "$total in $count processes"
}

# The test project: 12,000 lines of Go.
proj="$work/demo"
mkdir -p "$proj"
{
  echo "// Generated for script/bench.sh."
  echo "package main"
  echo
  echo 'import ("fmt"; "strings")'
  echo
  n=0
  while [ "$n" -lt 420 ]; do
    cat <<GO
// Record$n is kept by shelf $n.
type Record$n struct {
	ID    uint64
	Name  string
	Tags  []string
	Score float64
}

// Parse$n builds one from a line like "id,name,score".
func Parse$n(line string) (*Record$n, error) {
	parts := strings.Split(line, ",")
	if len(parts) < 3 {
		return nil, fmt.Errorf("shelf $n: want 3 fields, got %d", len(parts))
	}
	r := &Record$n{Name: strings.TrimSpace(parts[1]), Tags: []string{"shelf-$n"}}
	_, err := fmt.Sscan(parts[2], &r.Score)
	return r, err
}

func (r *Record$n) Rank(weights map[string]float64) float64 {
	bonus := 0.0
	for _, t := range r.Tags {
		bonus += weights[t]
	}
	return r.Score*1.25 + bonus
}

GO
    n=$((n + 1))
  done
} | head -n 12000 > "$proj/main.go"
printf 'module demo\n\ngo 1.22\n' > "$proj/go.mod"

{
  echo "# QStar benchmark"
  echo
  echo "Date: $(date -u '+%Y-%m-%d %H:%M UTC')"
  echo "Machine: $(sysctl -n machdep.cpu.brand_string), $(( $(sysctl -n hw.memsize) >> 30 )) GB memory ($(sysctl -n hw.model)), macOS $(sw_vers -productVersion)"
  dirty=""
  (cd "$here" && git diff --quiet HEAD -- src vendor Cargo.toml Cargo.lock 2>/dev/null) || dirty=" plus uncommitted changes"
  echo "QStar: $("$qstar" --version)$(cd "$here" && git rev-parse --short HEAD 2>/dev/null | sed 's/^/, commit /')$dirty"
  if [ -d "$vscode_app" ]; then
    echo "VS Code: $("$vscode_app/Contents/Resources/app/bin/code" --version 2>/dev/null | head -1)"
  fi
  echo
} > "$out"

echo "1/3 QStar measures itself (about a minute)…" >&2
home="$work/qstar-home"
mkdir -p "$home"
# rustup's tools, for rust-analyzer.
[ -d "$HOME/.cargo" ] && ln -s "$HOME/.cargo" "$home/.cargo"
inner="$work/inner.txt"
HOME="$home" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" TMPDIR="$work/" \
  "$qstar" --bench --bench-out "$inner" >/dev/null 2>&1 || true
{
  echo "## Measured inside QStar (qstar --bench)"
  echo
  echo '```'
  if [ -s "$inner" ]; then cat "$inner"; else echo "(qstar --bench wrote nothing)"; fi
  echo '```'
  echo
} >> "$out"

echo "2/3 QStar from outside (${settle} s)…" >&2
home2="$work/qstar-home2"
mkdir -p "$home2"
HOME="$home2" "$qstar" "$proj" "$proj/main.go" >/dev/null 2>&1 &
qpid=$!
started+=("$qpid")
sleep "$settle"
qmem="$(tree_footprint "$qpid")"
kill_tree "$qpid"

vmem=""
if [ -d "$vscode_app" ]; then
  echo "3/3 VS Code from outside (${settle} s)…" >&2
  mkdir -p "$work/vsc-data/User" "$work/vsc-ext"
  cat > "$work/vsc-data/User/settings.json" <<'JSON'
{
  "telemetry.telemetryLevel": "off",
  "workbench.startupEditor": "none",
  "security.workspace.trust.enabled": false,
  "update.mode": "none",
  "extensions.autoCheckUpdates": false,
  "extensions.autoUpdate": false,
  "workbench.enableExperiments": false
}
JSON
  "$vscode_app/Contents/MacOS/Code" --user-data-dir "$work/vsc-data" --extensions-dir "$work/vsc-ext" \
    --new-window --skip-welcome --skip-release-notes "$proj" "$proj/main.go" >/dev/null 2>&1 &
  vpid=$!
  started+=("$vpid")
  sleep "$settle"
  vmem="$(tree_footprint "$vpid")"
  kill_tree "$vpid"
fi

size() { du -sk "$1" 2>/dev/null | awk '{printf "%.0f MB", $1/1024}'; }
archs() { lipo -archs "$1" 2>/dev/null || echo "?"; }
{
  echo "## Measured from outside, the same way for both"
  echo
  echo "Same folder, same 12,000-line Go file, ${settle} s after launch, fresh profiles, no extensions."
  echo
  echo "| | Memory (app and every process it started) | Size on disk |"
  echo "|---|---|---|"
  if [ -d "$qstar_app" ]; then
    echo "| QStar | $qmem | $(size "$qstar_app") ($(archs "$qstar_app/Contents/MacOS/qstar")) |"
  else
    echo "| QStar | $qmem | (no bundle at $qstar_app) |"
  fi
  if [ -n "$vmem" ]; then
    echo "| VS Code | $vmem | $(size "$vscode_app") ($(archs "$vscode_app/Contents/MacOS/Code")) |"
  fi
  echo
  echo "QStar's count includes the shell of the terminal it keeps docked. Memory is macOS's footprint (\`footprint\`), shared memory counted once."
  if [ -d "$qstar_app" ]; then
    bundle_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$qstar_app/Contents/Info.plist" 2>/dev/null || echo "?")"
    echo "QStar's size on disk is of the app bundle at $(basename "$qstar_app") (version $bundle_version); its memory, of the qstar measured above."
  fi
} >> "$out"

echo "Wrote $out" >&2
