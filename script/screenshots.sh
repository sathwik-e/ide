#!/bin/bash
# Makes the README's screenshots from the real app: starts QStar with
# `--screenshots` (a demo project in a temporary folder, a fresh settings
# folder), and for each scene it sets up, captures QStar's window, and only
# that window, with macOS's screencapture.
#
#   script/screenshots.sh [output folder]     (default: docs/img)
#
# Needs the Swift compiler (Xcode or its command line tools), and Screen
# Recording permission for the app running this script. rust-analyzer
# (rustup component add rust-analyzer) and clangd (Xcode) color the code
# and list the types.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$here/docs/img}"
case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
qstar="${QSTAR:-$here/target/release/qstar}"
[ -x "$qstar" ] || { echo "No qstar binary at $qstar (cargo build --release, or set QSTAR)." >&2; exit 1; }
mkdir -p "$out"

work="$(mktemp -d /tmp/qstar-shots.XXXXXX)"
qpid=""
cleanup() {
  [ -n "$qpid" ] && kill "$qpid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

# Finds the largest on-screen window of a process.
cat > "$work/winid.swift" <<'SWIFT'
import CoreGraphics
import Foundation
let pid = Int32(CommandLine.arguments[1])!
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
var best: (Int, CGFloat)? = nil
for w in list {
    guard let owner = w[kCGWindowOwnerPID as String] as? Int32, owner == pid,
          let layer = w[kCGWindowLayer as String] as? Int, layer == 0,
          let num = w[kCGWindowNumber as String] as? Int,
          let b = w[kCGWindowBounds as String] as? [String: CGFloat] else { continue }
    let area = b["Width"]! * b["Height"]!
    if best == nil || area > best!.1 { best = (num, area) }
}
guard let (n, _) = best else { exit(1) }
print(n)
SWIFT
swiftc -O "$work/winid.swift" -o "$work/winid" 2>/dev/null

cat > "$work/capture.sh" <<'SH'
#!/bin/bash
# capture.sh <pid> <output folder> <scene>
id="$("$(dirname "$0")/winid" "$1")" || exit 0
screencapture -o -x -l"$id" "$2/$3.png"
echo "captured $3" >&2
SH
chmod +x "$work/capture.sh"

# A fresh settings folder, and a shell prompt with nothing personal in it.
home="$work/home"
mkdir -p "$home"
# rustup's toolchains, for the terminal's `cargo run` and rust-analyzer.
[ -d "$HOME/.cargo" ] && ln -s "$HOME/.cargo" "$home/.cargo"
[ -d "${RUSTUP_HOME:-$HOME/.rustup}" ] && ln -s "${RUSTUP_HOME:-$HOME/.rustup}" "$home/.rustup"
printf "PROMPT='%%1~ %%# '\n" > "$home/.zshrc"
printf "PS1='\\\\W \\\\$ '\n" > "$home/.bashrc"

export QSTAR_SHOT_CMD="'$work/capture.sh' \$QSTAR_PID '$work'"
HOME="$home" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" TMPDIR="$work/" \
  "$qstar" --screenshots >/dev/null 2>&1 &
qpid=$!
wait "$qpid" || true
qpid=""

# Smaller files for the README: WebP when cwebp is there, else PNG.
shopt -s nullglob
for png in "$work"/*.png; do
  name="$(basename "$png" .png)"
  if command -v cwebp >/dev/null; then
    cwebp -quiet -q 88 -resize 1600 0 "$png" -o "$out/$name.webp"
  else
    sips -Z 1600 "$png" --out "$out/$name.png" >/dev/null
  fi
  echo "$out/$name" >&2
done
