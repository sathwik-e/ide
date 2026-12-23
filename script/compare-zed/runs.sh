# runs.sh <prefix> <rounds>  (results in $WORK, default $TMPDIR/qstar-vs-zed): alternating QStar/Zed runs; a run with missing frames is redone once.
S=$(cd "$(dirname "$0")" && pwd)
export WORK=${WORK:-${TMPDIR:-/tmp}/qstar-vs-zed}; mkdir -p "$WORK"
for t in keys win winwait cpu shown pages; do [ -x "$S/$t" ] || swiftc -O "$S/$t.swift" -o "$S/$t" || exit 1; done
[[ "$1" =~ ^[a-zA-Z0-9_][a-zA-Z0-9._-]*$ && "$2" =~ ^[1-9][0-9]*$ ]] || exit 2
valid_run() {
  python3 -I - "$S" "$1" <<'CHECK'
import sys
sys.path.insert(0,sys.argv[1])
import analyze
sys.exit(0 if analyze.valid(analyze.run(sys.argv[2])) else 1)
CHECK
}
for r in $(seq 1 "$2"); do
  for E in qstar zed; do
    D="$WORK/$1-$E-$r"
    if [ -e "$D" ] || [ -e "$D-rejected" ]; then
      echo "Choose a new prefix to preserve existing results" >&2
      exit 1
    fi
  done
done
for r in $(seq 1 "$2"); do
  # The one that goes first changes each round.
  [ $((r % 2)) = 1 ] && pair="qstar zed" || pair="zed qstar"
  for E in $pair; do
    D="$WORK/$1-$E-$r"
    bash "$S/measure.sh" "$E" "$D" || exit 1
    if ! valid_run "$D"; then
      mv "$D" "$D-rejected" || exit 1
      echo "Retrying $D"
      bash "$S/measure.sh" "$E" "$D" || exit 1
      valid_run "$D" || { echo "Invalid run $D" >&2; exit 1; }
    fi
  done
done
