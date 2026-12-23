"""Self-contained regression check. Run with python3 -I test_analysis.py."""

import subprocess, tempfile, sys
from pathlib import Path

s = Path(__file__).resolve().parent
sys.path.insert(0, str(s))
import analyze

with tempfile.TemporaryDirectory() as tmp:
    runs = []
    for i in range(1, 4):
        for app in ("qstar", "zed"):
            d = Path(tmp) / f"cmp-{app}-{i}"
            d.mkdir()
            runs.append(str(d))
            (d / "t0").write_text("0")
            (d / "marks.txt").write_text(
                "front 42\n" * 6
                + "window 0.23\npid 42\nlsp 43\n100 60 1440 900 Foo\nidle_start 1\nidle_end 21\ntype_start 22\ntype_end 34\nscroll_start 35\nscroll_end 40\n"
            )
            (d / "frames.txt").write_text(
                "".join(
                    f"{k / 50:.3f} frame duration: 3.5ms\n" for k in range(11, 2000)
                )
            )
            for phase, start, n in [
                ("type", 22, 264),
                ("down", 35, 40),
                ("up", 37, 40),
            ]:
                (d / f"keys-{phase}.txt").write_text(
                    "".join(f"{start + k * 0.04:.4f}\n" for k in range(n))
                )
            for k, phase in enumerate(
                ["idle-a", "idle-b", "type-a", "type-b", "scroll-a", "scroll-b", "end"]
            ):
                (d / f"cpu-{phase}.txt").write_text(
                    f"42 {k} 234\n43 {k} 123\n44 {k} 790\n"
                )
            # Nine readings, most of them with the driver's scratch memory.
            (d / "mem.txt").write_text(
                "".join(f"42 6 {m}\n" for m in [250] * 4 + [200.5] + [199] * 4)
            )
            result = analyze.run(str(d))
            assert analyze.valid(result) and result["memory_mb"] == 200.5

    def table():
        return subprocess.run(
            [sys.executable, "-I", s / "table.py", s, "cmp", *runs],
            capture_output=True,
            text=True,
        )

    result = table()
    assert (
        result.returncode == 0
        and "123.0" in result.stdout
        and "790.0" not in result.stdout
    )
    for name in ["marks.txt", "keys-up.txt", "cpu-end.txt", "frames.txt", "mem.txt"]:
        f = d / name
        original = f.read_text()
        f.write_text(
            original.replace("front 42", "front 54", 1)
            if name == "marks.txt"
            else original.replace("43 6 123", "43 gone")
            if name == "cpu-end.txt"
            else ""
        )
        assert table().returncode != 0, name
        f.write_text(original)
    print(
        "Accepted three pairs, selected actual server, rejected missing frames/keys, wrong focus, missing server and missing memory readings."
    )
