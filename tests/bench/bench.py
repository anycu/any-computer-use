"""Benchmarks: get_app_state and action latency through the whole path (MCP bridge →
socket → runtime → engine → app), on scratch targets only.

Run:  python3 tests/bench/bench.py [runs]
Needs a dev build in dist/. Opens Calculator, a scratch TextEdit document and the Finder
bench (scripts/finder-fixture.sh) in the background, scoped to those processes.
Prints median and p95 per target and writes tests/bench/results.md.
"""
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "e2e"))
import test_engine as T  # noqa: E402
from mcp_client import MCP, SCRATCH  # noqa: E402

RUNS = int(sys.argv[1]) if len(sys.argv) > 1 else 15
FIXTURE = os.path.join(T.ROOT, "scripts/finder-fixture.sh")
SRC = os.path.join(SCRATCH, "finder-bench/Bench Downloads")


def pid_of(name):
    out = subprocess.run(["pgrep", "-x", name], capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def pct(v, p):
    v = sorted(v)
    return v[min(len(v) - 1, int(round((len(v) - 1) * p)))]


def main():
    doc = os.path.join(tempfile.gettempdir(), f"anycu-bench-{os.getpid()}.txt")
    with open(doc, "w") as f:
        f.write("AnyCU benchmark document.\n" * 20)
    subprocess.run([FIXTURE, "up"], capture_output=True)
    subprocess.run(["open", "-g", "-a", "Calculator"])
    subprocess.run(["open", "-g", "-a", "TextEdit", doc])
    subprocess.run(["open", "-g", SRC])
    time.sleep(2.5)
    pids = [p for p in (pid_of("Calculator"), pid_of("TextEdit"), pid_of("Finder")) if p]
    env = {"ANYCU_SCOPE_PIDS": ",".join(map(str, pids)),
           "ANYCU_SCOPE_ROOTS": SCRATCH + "/finder-bench:/Volumes/US-Bench-Drive"}
    proc, sock, _ = T.start_headless("bench", "allow_once", env)
    m = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
    rows = []
    try:
        targets = [("Calculator", None), ("TextEdit", os.path.basename(doc)), ("Finder", "Bench Downloads")]
        for app, win in targets:
            args = {"app": app, "full": True}
            if win:
                args["window"] = win
            m.call("get_app_state", **args)  # warm
            for shot in (False, True):
                ts, size = [], 0
                for _ in range(RUNS):
                    t = time.perf_counter()
                    text, _, err = m.call("get_app_state", screenshot=shot, **args)
                    ts.append((time.perf_counter() - t) * 1000)
                    size = len(text)
                rows.append((f"get_app_state {app}{' + screenshot' if shot else ''}", ts, size))
        # Actions: a Calculator key press (AXPress) with its outcome report, and a TextEdit typing.
        text, _, _ = m.call("get_app_state", app="Calculator", full=True, screenshot=False)
        seven = int(re.search(r'\[(\d+)\][^\n]*"7"', text).group(1))
        ts = []
        for _ in range(RUNS):
            t = time.perf_counter()
            m.call("click", app="Calculator", element_index=seven)
            ts.append((time.perf_counter() - t) * 1000)
        rows.append(("click (AXPress + outcome) Calculator", ts, 0))
        text, _, _ = m.call("get_app_state", app="TextEdit", window=os.path.basename(doc), full=True, screenshot=False)
        ta = int(re.search(r"\[(\d+)\] TextArea", text).group(1))
        ts = []
        for _ in range(RUNS):
            t = time.perf_counter()
            m.call("type_text", app="TextEdit", text="abc ", element_index=ta)
            ts.append((time.perf_counter() - t) * 1000)
        rows.append(("type_text (verified) TextEdit", ts, 0))
        text, _, _ = m.call("get_app_state", app="Finder", window="Bench Downloads", full=True, screenshot=False)
        lst = int(re.search(r'\[(\d+)\] Outline desc="list view"', text).group(1))
        ts = []
        for _ in range(max(3, RUNS // 3)):
            t = time.perf_counter()
            m.call("select", app="Finder", element_index=lst, items=["Zara Sa.flac", "Blue Hour.flac", "Low Tide.flac"])
            ts.append((time.perf_counter() - t) * 1000)
        rows.append(("select 3 of 800 by name, Finder", ts, 0))
        ts = []
        for _ in range(max(3, RUNS // 3)):
            t = time.perf_counter()
            m.call("find", app="Finder", text="Zara")
            ts.append((time.perf_counter() - t) * 1000)
        rows.append(("find in 800 rows, Finder", ts, 0))
    finally:
        try:
            text, _, _ = m.call("get_app_state", app="TextEdit", window=os.path.basename(doc), full=True)
            c = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
            if c:
                m.call("click", app="TextEdit", element_index=int(c.group(1)))
                time.sleep(0.5)
                text, _, _ = m.call("get_app_state", app="TextEdit", full=True)
                for label in ["Delete", "Don’t Save", "Don't Save", "Revert Changes"]:
                    i = re.search(r"\[(\d+)\][^\n]*\"" + re.escape(label) + r"\"", text)
                    if i:
                        m.call("click", app="TextEdit", element_index=int(i.group(1)))
                        break
            text, _, _ = m.call("get_app_state", app="Finder", window="Bench Downloads", full=True)
            c = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
            if c:
                m.call("click", app="Finder", element_index=int(c.group(1)))
        except Exception:
            pass
        m.close()
        proc.terminate()
        try:
            os.remove(doc)
        except OSError:
            pass
    lines = ["| Call | Median ms | p95 ms | Text size (chars) |", "|---|---|---|---|"]
    for name, ts, size in rows:
        lines.append(f"| {name} | {statistics.median(ts):.0f} | {pct(ts, 0.95):.0f} | {size or ''} |")
    out = "\n".join(lines)
    print(out)
    with open(os.path.join(HERE, "results.md"), "w") as f:
        f.write(f"# Benchmarks ({time.strftime('%Y-%m-%d %H:%M')}, {RUNS} runs each, full MCP path)\n\n{out}\n")


if __name__ == "__main__":
    main()
