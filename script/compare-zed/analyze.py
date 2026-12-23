import sys, re, statistics as st, json, math
from bisect import bisect_right
def load(D):
    marks = {"fronts": []}
    for l in open(D + "/marks.txt"):
        p = l.split()
        if p and p[0] == "front": marks["fronts"].append(p[1] if len(p) > 1 else "?")
        elif len(p) >= 4 and p[0].lstrip("-").isdigit():
            marks["geometry"] = tuple(map(float, p[:4]))
        elif len(p) == 2: marks[p[0]] = p[1]
    t0 = float(open(D + "/t0").read())
    frames = []  # (end time, ms)
    for l in open(D + "/frames.txt"):
        m = re.match(r"([\d.]+) frame duration: ([\d.]+)(ns|µs|us|ms|s)\b", l)
        if m:
            v = float(m.group(2)) * {"ns": 1e-6, "µs": 1e-3, "us": 1e-3, "ms": 1, "s": 1000}[m.group(3)]
            frames.append((float(m.group(1)), v))
    keys = lambda f: [float(x) for x in open(D + "/" + f)]
    def cpu(f):
        return {int(l.split()[0]): (float(l.split()[1]), float(l.split()[2])) for l in open(D + "/" + f) if "gone" not in l}
    return marks, t0, frames, keys, cpu
def pct(v, q):
    v = sorted(v); return v[min(len(v) - 1, int(q * len(v)))] if v else float("nan")
def summary(v):
    return {"n": len(v), "median": pct(v, .5), "p95": pct(v, .95), "p99": pct(v, .99), "max": max(v) if v else float("nan")}
def run(D):
    marks, t0, frames, keys, cpu = load(D)
    pid = int(marks["pid"]); lsp = int(marks["lsp"]) if marks.get("lsp") else None
    win = lambda a, b: [ms for t, ms in frames if float(marks[a]) <= t <= float(marks[b])]
    def lat(ks, a, b):
        # Key sent -> end of the first frame drawn after it.
        out = []
        start, stop = float(marks[a]), float(marks[b])
        ends = [t for t, _ in frames if start <= t <= stop]
        for k in ks:
            i = bisect_right(ends, k)
            if start <= k <= stop and i < len(ends):
                out.append((ends[i] - k) * 1000)
        return out
    def d(a, b, p):
        x, y = cpu(a), cpu(b); return y[p][0] - x[p][0] if p in x and p in y else float("nan")
    end = cpu("cpu-end.txt")
    memory = [float(l.split()[2]) for l in open(D + "/mem.txt") if "gone" not in l]
    end.setdefault(pid, (float("nan"), float("nan")))
    r = {
        "first_frame_ms": (frames[0][0] - t0) * 1000 if frames else None,
        "window_ms": (float(marks["window"]) - t0) * 1000,
        "idle_frames": len(win("idle_start", "idle_end")),
        "idle_cpu_ms": d("cpu-idle-a.txt", "cpu-idle-b.txt", pid),
        "typing_frames": summary(win("type_start", "type_end")),
        "typing_latency": summary(lat(keys("keys-type.txt"), "type_start", "type_end")),
        "typing_cpu_ms_per_key": d("cpu-type-a.txt", "cpu-type-b.txt", pid) / len(keys("keys-type.txt")),
        "typing_lsp_cpu_ms": d("cpu-type-a.txt", "cpu-type-b.txt", lsp) if lsp else None,
        "scroll_frames": summary(win("scroll_start", "scroll_end")),
        "scroll_latency": summary(lat(keys("keys-down.txt") + keys("keys-up.txt"), "scroll_start", "scroll_end")),
        "scroll_cpu_ms": d("cpu-scroll-a.txt", "cpu-scroll-b.txt", pid),
        "memory_mb": st.median(memory) if len(memory) == 9 else float("nan"),
        "lsp_mib": end.get(lsp, (None, None))[1],
        "geometry": marks.get("geometry"),
        "key_counts": [len(keys(f"keys-{phase}.txt")) for phase in ("type", "down", "up")],
        "stayed_in_front": all(f == str(pid) for f in marks["fronts"]) and len(marks["fronts"]) == 6,
        "children": {p: v[1] for p, v in end.items() if p != pid},
    }
    return r
def valid(r):
    # Reject partial samples rather than silently dropping long stalls or
    # counting another child (such as a shell) as the language server.
    required = ["first_frame_ms", "window_ms", "memory_mb", "lsp_mib",
                "idle_cpu_ms", "scroll_cpu_ms", "typing_cpu_ms_per_key", "typing_lsp_cpu_ms"]
    return (r["stayed_in_front"] and r["geometry"] == (100, 60, 1440, 900)
            and r["key_counts"] == [264, 40, 40]
            and r["typing_latency"]["n"] == 264 and r["scroll_latency"]["n"] == 80
            and r["typing_frames"]["n"] >= 200 and r["scroll_frames"]["n"] >= 60
            and r["idle_frames"] >= 5
            and all(r[k] is not None and math.isfinite(r[k]) and r[k] >= 0 for k in required)
            and r["memory_mb"] > 0 and r["lsp_mib"] > 0)

if __name__ == "__main__":
    for D in sys.argv[1:]:
        print(D.split("/")[-1], json.dumps(run(D), indent=1, default=lambda x: round(x, 2)))
