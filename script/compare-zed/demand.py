"""Summarise QSTAR_TRACE_DEMAND=1 events from one isolated qstar.log.

Use a new profile, then exercise each action. Missing events and any measured
delay >= 100 ms fail. This measures framework callbacks and shell wake-up.
Check real prompt readiness and displayed pixels separately.
"""
import argparse
from collections import defaultdict
from pathlib import Path
import re
from statistics import median

REQUIRED = {"main-to-callback", "activate-tab", "deferred-tab", "palette", "first-terminal",
            "terminal-first-wakeup", "toggle-terminal", "todo-results"}


def audit(log, required=REQUIRED):
    events = defaultdict(list)
    for line in log.splitlines():
        match = re.search(r"\bdemand ([\w-]+) (\d+\.\d+) ms under_100=(true|false)", line)
        if match:
            name, value, passed = match.groups()
            events[name].append((float(value), passed == "true"))
    missing = required.difference(events)
    failed = {key for key, samples in events.items() if any(not ok or v >= 100 for v, ok in samples)}
    return events, missing, failed


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("log", type=Path)
    events, missing, failed = audit(args.parse_args().log.read_text())
    for key, samples in sorted(events.items()):
        values = [v for v, _ in samples]
        print(f"{key:25} n={len(values):3} first={values[0]:8.3f} median={median(values):8.3f} max={max(values):8.3f} ms")
    print("Missing", sorted(missing), "Over budget", sorted(failed))
    raise SystemExit(int(bool(missing or failed)))
