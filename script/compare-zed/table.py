import sys, statistics as st, re
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import analyze

prefix = sys.argv[2]
rounds = {}
for D in sys.argv[3:]:
    match = re.fullmatch(re.escape(prefix) + r"-(qstar|zed)-([1-9][0-9]*)", Path(D).name)
    if not match:
        continue
    ed, number = match.groups()
    pair = rounds.setdefault(int(number), {})
    if ed in pair:
        raise SystemExit(f"Duplicate run {D}")
    try:
        result = analyze.run(D)
        if analyze.valid(result):
            pair[ed] = result
        else:
            print(f"Excluded invalid run {D}", file=sys.stderr)
    except (OSError, ValueError, KeyError, IndexError, ZeroDivisionError) as err:
        print(f"Excluded {D} ({err})", file=sys.stderr)
valid = [i for i in sorted(rounds) if len(rounds[i]) == 2]
if len(valid) < 3:
    raise SystemExit(f"Need at least three valid paired rounds. Found {len(valid)}.")
print("Paired rounds " + ", ".join(map(str, valid)) + "\n")
groups = {ed: [rounds[i][ed] for i in valid] for ed in ("qstar", "zed")}
rows = [("Startup: first frame (ms)", lambda r: r["first_frame_ms"]),
 ("Startup: window on screen (ms)", lambda r: r["window_ms"]),
 ("Typing: frame median (ms)", lambda r: r["typing_frames"]["median"]),
 ("Typing: frame p95 (ms)", lambda r: r["typing_frames"]["p95"]),
 ("Typing: frame p99 (ms)", lambda r: r["typing_frames"]["p99"]),
 ("Typing: frame max (ms)", lambda r: r["typing_frames"]["max"]),
 ("Typing: key to frame, median (ms)", lambda r: r["typing_latency"]["median"]),
 ("Typing: key to frame, p95 (ms)", lambda r: r["typing_latency"]["p95"]),
 ("Typing: key to frame, p99 (ms)", lambda r: r["typing_latency"]["p99"]),
 ("Typing: key to frame, slowest (ms)", lambda r: r["typing_latency"]["max"]),
 ("Typing: editor CPU per key (ms)", lambda r: r["typing_cpu_ms_per_key"]),
 ("Typing: rust-analyzer CPU (ms)", lambda r: r["typing_lsp_cpu_ms"]),
 ("Scrolling: frame median (ms)", lambda r: r["scroll_frames"]["median"]),
 ("Scrolling: frame p95 (ms)", lambda r: r["scroll_frames"]["p95"]),
 ("Scrolling: frame p99 (ms)", lambda r: r["scroll_frames"]["p99"]),
 ("Scrolling: frame max (ms)", lambda r: r["scroll_frames"]["max"]),
 ("Scrolling: key to frame, median (ms)", lambda r: r["scroll_latency"]["median"]),
 ("Scrolling: key to frame, p95 (ms)", lambda r: r["scroll_latency"]["p95"]),
 ("Scrolling: key to frame, slowest (ms)", lambda r: r["scroll_latency"]["max"]),
 ("Scrolling: editor CPU (ms)", lambda r: r["scroll_cpu_ms"]),
 ("Idle 20 s: frames", lambda r: r["idle_frames"]),
 ("Idle 20 s: CPU (ms)", lambda r: r["idle_cpu_ms"]),
 ("Memory: editor (MiB)", lambda r: r["memory_mb"]),
 ("Memory: rust-analyzer (MiB)", lambda r: r["lsp_mib"]),
]
out = [f"| Measure ({sys.argv[2]}) | QStar | Zed | per-run QStar | per-run Zed |", "|---|---|---|---|---|"]
for label, f in rows:
    q = [f(r) for r in groups.get("qstar", [])]; z = [f(r) for r in groups.get("zed", [])]
    fmt = lambda v: ", ".join(f"{x:.1f}" if x >= 10 else f"{x:.2f}" for x in v)
    med = lambda v: (f"{st.median(v):.1f}" if st.median(v) >= 10 else f"{st.median(v):.2f}") if v else "-"
    out.append(f"| {label} | {med(q)} | {med(z)} | {fmt(q)} | {fmt(z)} |")
print("\n".join(out))
