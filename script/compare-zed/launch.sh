# launch.sh <editor> <dir>: starts it on the project, frame times to $D/frames.txt
E=$1; D=$2; S=$(cd "$(dirname "$0")" && pwd); R="${REAL_HOME:-$HOME}"
export HOME="$D/home" TMPDIR="$D/tmp/" RUSTUP_HOME=$R/.rustup CARGO_HOME=$R/.cargo PATH="$R/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin" ZED_MEASUREMENTS=1
if [ "$E" = zed ]; then
  set -- /Applications/Zed.app/Contents/MacOS/zed --user-data-dir "$D/zed-data"
else
  set -- "${QAPP:-$S/../../target/release/bundle/QStar.app}/Contents/MacOS/qstar"
fi
[ -x "$1" ] || { echo "Missing editor $1" >&2; exit 1; }
# Preserve the launched process ID rather than matching unrelated editors.
perl -MTime::HiRes=time -e 'printf "%.4f\n", time' > "$D/t0"
"$@" "$D/proj" "$D/proj/src/main.rs:6000:1" 2> >(perl -MTime::HiRes=time -ne '$|=1; printf "%.4f %s", time, $_' > "$D/frames.txt") >/dev/null &
echo "$!" > "$D/editor.pid"
