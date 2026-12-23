#!/bin/bash
# startup.sh <folder> <launches>: starts each editor that many times, the two
# taking turns, and prints when each drew its first frame and showed its
# window. Every start has a fresh profile and project, as in measure.sh. The
# first start of each only warms the disk cache and doesn't count. Leave the
# Mac alone while it runs. The next start waits until the last editor and all
# it started are gone, and then two seconds: with less, the starts affected
# each other by up to 50 ms.
S=$(cd "$(dirname "$0")" && pwd); D=$1; N=$2; export WORK=${WORK:-$D} REAL_HOME=$HOME
mkdir -p "$D"
for i in $(seq 0 "$N"); do
  [ $((i % 2)) = 0 ] && order="qstar zed" || order="zed qstar"
  for e in $order; do
    R=$D/start-$e-$i
    bash "$S/setup.sh" $e "$R" && (HOME=$REAL_HOME bash "$S/launch.sh" $e "$R") || exit 1
    P=$(cat "$R/editor.pid"); w=$("$S/winwait" "$P"); sleep 1.5
    [ "$i" -gt 0 ] && echo "$e $(awk -v t="$(cat "$R/t0")" -v w="$w" '/frame duration/ {printf "%.1f %.1f %s", ($1-t)*1000, (w-t)*1000, $4; exit}' "$R/frames.txt")"
    K=$(pgrep -P "$P"); kill "$P"
    for k in $P $K; do while kill -0 "$k" 2>/dev/null; do sleep 0.1; done; done; sleep 2
    [ -n "$KEEP" ] || rm -rf "$R"
  done
done | tee "$D/startup.txt"
python3 -I - "$D/startup.txt" <<'P'
import sys, statistics as s
r = {}
for l in open(sys.argv[1]):
    e, first, window, _ = l.split(); r.setdefault(e, []).append((float(first), float(window)))
for e, v in r.items():
    f, w = zip(*v); print(f"{e}: {len(v)} starts, first frame {s.median(f):.0f} ms ({min(f):.0f}-{max(f):.0f}), window {s.median(w):.0f} ms ({min(w):.0f}-{max(w):.0f})")
print("pairs QStar won, first frame:", sum(q[0] < z[0] for q, z in zip(r["qstar"], r["zed"])), "window:", sum(q[1] < z[1] for q, z in zip(r["qstar"], r["zed"])), "of", len(r["qstar"]))
P
