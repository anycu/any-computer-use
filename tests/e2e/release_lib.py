"""Shared pieces of the release suites (test_faults, test_windows, test_studio, test_keyroute,
test_unseen).

Every suite runs the dev build headless in its own state folder and socket, scoped to the
processes (and Finder folders) it started, and reads ground truth from somewhere other than
the call under test: the activity log (one line per operation), a second read through the
dev CLI, files on disk, or a page's own event log.
"""
import glob
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP, SCRATCH as DEV  # noqa: E402


class Runtime:
    """The headless runtime in a state folder of its own, restartable in place (the same
    folder and socket), with test faults on."""

    def __init__(self, tag, pids=(), roots=(), approve="allow_once", extra=None):
        self.dir = tempfile.mkdtemp(prefix=f"us-rel-{tag}-")
        self.sock = os.path.join(self.dir, "engine.sock")
        self.log = os.path.join(self.dir, "headless.log")
        self.env = {
            "ANYCU_AUTO_APPROVE": approve, "ANYCU_DIR": self.dir, "ANYCU_SOCKET": self.sock,
            "ANYCU_LOG": self.log, "ANYCU_EXIT_WITH_PID": str(os.getpid()),
            "ANYCU_DEV_FAULTS": "1", "ANYCU_TRACE": "1",
            "ANYCU_SCOPE_PIDS": ",".join(str(p) for p in pids),
            "ANYCU_SCOPE_ROOTS": ":".join(roots), **(extra or {}),
        }
        self.launcher = None
        self.start()

    def start(self):
        if os.path.exists(self.sock):
            os.remove(self.sock)
        # scripts/anycu.sh passes on a fixed list of variables; the fault switch goes
        # through `open --env` here.
        args = ["open", "-W", "-n", "-g", "--stdout", self.log, "--stderr", self.log]
        for k, v in self.env.items():
            args += ["--env", f"{k}={v}"]
        self.launcher = subprocess.Popen(args + [T.APP, "--args", "--headless"],
                                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(150):
            if os.path.exists(self.sock) and self.pids():
                return
            time.sleep(0.1)
        raise RuntimeError("the headless runtime did not start: " + self.log)

    def pids(self):
        out = subprocess.run(["lsof", "-t", "--", self.sock], capture_output=True, text=True).stdout
        return [int(p) for p in out.split() if p.isdigit() and int(p) != os.getpid()]

    def alive(self):
        return bool(self.pids())

    def wait_gone(self, timeout=8.0):
        end = time.time() + timeout
        while time.time() < end:
            if not self.alive():
                return True
            time.sleep(0.05)
        return False

    def stop(self):
        for pid in self.pids():
            cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
            if T.APP in cmd and "--headless" in cmd:
                subprocess.run(["kill", str(pid)])
        if self.launcher:
            self.launcher.terminate()

    def fault(self, fault, tool):
        """One fault for the next call of `tool` (Runtime::take_fault)."""
        with open(os.path.join(self.dir, "dev-fault"), "w") as f:
            f.write(f"{fault} {tool}\n")

    def control(self, word, timeout=3.0):
        """The user's control (pause_all, resume_all, stop_all); returns once it has taken effect."""
        done = os.path.join(self.dir, "dev-control.done")
        if os.path.exists(done):
            os.remove(done)
        with open(os.path.join(self.dir, "dev-control"), "w") as f:
            f.write(word)
        end = time.time() + timeout
        while time.time() < end:
            if os.path.exists(done):
                return time.time()
            time.sleep(0.01)
        raise RuntimeError(f"{word} was not taken")

    def activity(self):
        rows = []
        for path in sorted(glob.glob(os.path.join(self.dir, "activity", "*.jsonl"))):
            with open(path) as f:
                rows += [json.loads(line) for line in f if line.strip()]
        return rows

    def mcp(self, client="plain-mcp", env=None):
        return MCP(T.BRIDGE, client=client, env={"ANYCU_SOCKET": self.sock, **(env or {})})


def cli(*args):
    """The dev CLI (a separate process with the app's permissions): an independent read."""
    return subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", *args],
                          capture_output=True, text=True).stdout


def windows_of(pid):
    """[(window id, title)] of a process, read by the dev CLI (not by the session under test)."""
    out = cli("wins", f"pid:{pid}")
    return [(int(i), t) for i, t in re.findall(r'^\s+Some\((\d+)\) "(.*?)" main=', out, re.M)]


def header(text):
    """(window title, window id) from a state's header line ("App: … · window "T" (window id N)")."""
    m = re.search(r'^App: .*? · window "(.*?)" \(window id (\d+)\)', text, re.M)
    return (m.group(1), int(m.group(2))) if m else (None, None)


def close_window(pid, wid):
    """Closes one window by its id through the dev CLI (its close button), whatever any agent
    session thinks of it. Returns whether it is gone."""
    tree = cli("tree", f"pid:{pid}@{wid}", "400")
    m = re.search(r"\[(\d+)\] Button\(CloseButton\)", tree)
    if m:
        cli("press", f"pid:{pid}@{wid}", m.group(1))
        time.sleep(0.5)
    return all(w != wid for w, _ in windows_of(pid))


def ref(tree, pattern):
    m = re.search(r"\[(\d+)\] " + pattern, tree)
    return int(m.group(1)) if m else None


def in_thread(fn):
    """Runs fn() in a thread; returns (thread, box) where box['r'] is its result."""
    box = {}

    def run():
        try:
            box["r"] = fn()
        except Exception as e:  # noqa: BLE001
            box["error"] = repr(e)
    t = threading.Thread(target=run, daemon=True)
    t.start()
    return t, box


def owner_idle():
    """Seconds since the user last typed, moved the pointer or scrolled (hardware only)."""
    tool = os.path.join(DEV, "parity/bin/owner-idle")
    if not os.path.exists(tool):
        os.makedirs(os.path.dirname(tool), exist_ok=True)
        subprocess.run(["swiftc", "-O", os.path.join(T.ROOT, "tests/tools/owner-idle.swift"), "-o", tool])
    out = subprocess.run([tool], capture_output=True, text=True).stdout.split()
    return float(out[0]) if out else 0.0


def finish(name, extra=None):
    """Prints the suite's summary line (parsed by scripts/check.sh) and returns the exit code."""
    passed = sum(1 for _, ok, _ in T.results if ok)
    print(f"{passed}/{len(T.results)} passed")
    out = os.path.join(T.ROOT, "tests/e2e/results")
    os.makedirs(out, exist_ok=True)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    with open(os.path.join(out, f"{name}-{stamp}.json"), "w") as f:
        json.dump({"suite": name, "at": stamp, "passed": passed, "total": len(T.results),
                   "checks": [{"name": n, "ok": ok, "detail": d if not ok else ""} for n, ok, d in T.results],
                   **(extra or {})}, f, indent=1)
    return 0 if passed == len(T.results) and T.results else 1
