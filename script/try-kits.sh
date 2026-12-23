#!/bin/bash
# Try the one-click language setup for real on a Mac: download each kit, then
# run, complete, format and debug a starter project with it, and remove it.
#   script/try-kits.sh <empty folder> <install|check|remove> <kit>...
# This Mac's own tools are hidden, nothing outside the folder can be changed,
# and only `install` may use the network. Apple's command line tools stay
# visible (without them the kits that need them open Apple's installer), but
# its python3 is hidden. Build first: cargo test --release --no-run
set -euo pipefail
[ $# -ge 3 ] || { sed -n '2,9p' "$0"; exit 2; }
mkdir -p "$1"; ROOT=$(cd "$1" && pwd -P); STEP=$2; shift 2
case $ROOT in *" "*) echo "The folder's path can't have a space"; exit 2;; esac
REPO=$(cd "$(dirname "$0")/.." && pwd -P)
BIN=${QSTAR_TEST_BIN:-}
if [ -z "$BIN" ]; then
  # The newest build that has these tests.
  for f in $(ls -t "$REPO"/target/release/build/qstar/*/out/qstar-* "$REPO"/target/release/deps/qstar-* 2>/dev/null); do
    if [ -f "$f" ] && [ -x "$f" ] && "$f" --list --ignored 2>/dev/null | grep kits_real_tests >/dev/null; then BIN=$f; break; fi
  done
fi
[ -x "$BIN" ] || { echo "Build the tests first"; exit 2; }
mkdir -p "$ROOT"/{config,tmp} "$ROOT/home/Library/Application Support"
net='(deny network-outbound (remote ip "*:*")) (allow network-outbound (remote ip "localhost:*"))'
[ "$STEP" = install ] && net=
cat > "$ROOT/profile.sb" <<SB
(version 1)
(allow default)
(deny file-read* file-write*
  (subpath "/opt/homebrew") (subpath "/usr/local") (subpath "/opt/local")
  (subpath "/Library/Java") (subpath "/Library/Frameworks/Python.framework")
  (literal "/usr/bin/python3") (literal "/usr/bin/pip3"))
(deny file-read* (subpath "$HOME"))
(allow file-read* (subpath "$ROOT") (subpath "$REPO") (literal "$BIN"))
(allow file-read-metadata (subpath "$HOME"))
(deny file-read* file-read-metadata (subpath "$HOME/.cargo") (subpath "$HOME/.rustup") (subpath "$HOME/.dotnet") (subpath "$HOME/.local") (subpath "$HOME/go"))
;; Microsoft's build tools open sockets right in /tmp.
(deny file-write* (require-not (require-any (subpath "$ROOT") (subpath "/dev") (vnode-type SOCKET))))
(deny mach-lookup (global-name "com.apple.SecurityServer"))
$net
SB
failed=0
for kit in "$@"; do
  env -i HOME="$ROOT/home" CFFIXED_USER_HOME="$ROOT/home" USER="$USER" LOGNAME="$USER" SHELL=/bin/zsh LANG=en_US.UTF-8 TMPDIR="$ROOT/tmp/" PATH=/usr/bin:/bin:/usr/sbin:/sbin \
    QSTAR_CONFIG_DIR="$ROOT/config" QSTAR_REAL_STEP="$STEP" QSTAR_REAL_KIT="$kit" \
    sandbox-exec -f "$ROOT/profile.sb" "$BIN" --ignored --exact "kits_real_tests::$STEP" --nocapture --test-threads=1 || failed=1
done
exit $failed
