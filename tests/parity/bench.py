"""Shared helpers for the parity harness: processes, windows, the judge runtime.

Everything here touches only what the harness creates: its own documents, bench folders,
the bench drive image, a throwaway Chrome for Testing instance, and windows it opened.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
from mcp_client import MCP, SCRATCH  # noqa: E402

DEV = os.environ.get("ANYCU_PARITY_DIR", SCRATCH + "/parity")
# The AnyCU build under test (dev build: test scope and auto-approve exist only there).
APP = os.environ.get("ANYCU_PARITY_APP") or os.environ.get("ANYCU_APP") or os.path.join(
    ROOT, "dist/AnyCU.app")
BRIDGE = os.path.join(APP, "Contents/MacOS/anycu-mcp")
CLI = os.path.join(ROOT, "scripts/anycu.sh")
CFT = os.path.join(DEV, "Google Chrome for Testing.app")
CFT_NAME = "Google Chrome for Testing"


def sh(args, env=None, timeout=180, check=False):
    return subprocess.run(args, capture_output=True, text=True, env={**os.environ, **(env or {})},
                          timeout=timeout, check=check)


def pids(name):
    return {int(x) for x in sh(["pgrep", "-x", name]).stdout.split()}


def front_pid():
    out = sh(["lsappinfo", "info", "-only", "pid", "-app", sh(["lsappinfo", "front"]).stdout.strip()]).stdout
    m = re.search(r"(\d+)", out)
    return int(m.group(1)) if m else None


def activate(pid):
    sh(["osascript", "-l", "JavaScript", "-e",
        f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid})'
        '.activateWithOptions(0)'])


_OWNER_IDLE = os.path.join(DEV, "bin/owner-idle")


def idle_secs():
    """Seconds since the user last typed, moved the pointer or scrolled. The system's overall
    idle counter (HIDIdleTime) is reset by AnyCU's own background clicks, so it can't
    tell the user from the agent."""
    if not os.path.exists(_OWNER_IDLE):
        os.makedirs(os.path.dirname(_OWNER_IDLE), exist_ok=True)
        sh(["swiftc", "-O", os.path.join(ROOT, "tests/tools/owner-idle.swift"), "-o", _OWNER_IDLE], timeout=300,
           check=True)
    try:
        return int(float(sh([_OWNER_IDLE]).stdout.split()[0]))
    except (ValueError, IndexError):
        return 0


_LOCKED = os.path.join(DEV, "bin/screen-locked")


def locked():
    """The screen is locked (the session's flag, as the engine reads it; IOConsoleLocked stays
    false for a lock after display sleep)."""
    if not os.path.exists(_LOCKED):
        os.makedirs(os.path.dirname(_LOCKED), exist_ok=True)
        sh(["swiftc", "-O", os.path.join(ROOT, "tests/tools/screen-locked.swift"), "-o", _LOCKED], timeout=300,
           check=True)
    return sh([_LOCKED]).returncode == 0


_WINS = os.path.join(DEV, "bin/wins2")  # prints the owner pid too


def windows(owner):
    """{window id: (owner pid, title)} of an app's normal windows (CGWindowList; titles need
    Screen Recording, so they may be empty). Several processes can share a name (the user's own
    Chrome for Testing), so the pid says whose window it is."""
    if not os.path.exists(_WINS):
        os.makedirs(os.path.dirname(_WINS), exist_ok=True)
        sh(["swiftc", "-O", os.path.join(HERE, "wins.swift"), "-o", _WINS], timeout=300, check=True)
    out = sh([_WINS, owner]).stdout
    res = {}
    for line in out.splitlines():
        wid, _, rest = line.partition("\t")
        pid, _, title = rest.partition("\t")
        if wid.isdigit() and pid.isdigit():
            res[int(wid)] = (int(pid), title)
    return res


def other_copies(name, mine=()):
    """Processes called `name` that the harness didn't start (e.g. the user's own Chrome for
    Testing). While one runs, the name is ambiguous: an agent told the app's name could act there."""
    return pids(name) - set(mine)


def press_close(app_query):
    """Presses the close button of one window through the dev CLI (no AppleScript). For a
    document with unsaved changes it then answers the sheet with "Delete", "Don't Save" or
    "Revert Changes". Call only for windows the harness opened, addressed as "pid:N@window id"
    (never by app name: another process may share it)."""
    tree = sh([CLI, "cli", "tree", app_query, "400"]).stdout
    m = re.search(r"\[(\d+)\] Button\(CloseButton\)", tree)
    if not m:
        return False
    sh([CLI, "cli", "press", app_query, m.group(1)])
    time.sleep(0.8)
    tree = sh([CLI, "cli", "tree", app_query, "400"]).stdout
    # Only the harness's own windows come here: drop their unsaved changes.
    m = re.search(r"\[(\d+)\] Button \"(?:Delete|Don.t Save|Revert Changes)\"", tree)
    if m:
        sh([CLI, "cli", "press", app_query, m.group(1)])
    return True


def start_runtime(tag, scope_env, approve="allow_once"):
    """A headless runtime of the build under test, with its own state folder and socket."""
    d = tempfile.mkdtemp(prefix=f"us-parity-{tag}-")
    sock = os.path.join(d, "engine.sock")
    log = os.path.join(d, "headless.log")
    env = {**os.environ, "ANYCU_AUTO_APPROVE": approve, "ANYCU_DIR": d, "ANYCU_SOCKET": sock,
           "ANYCU_LOG": log, "ANYCU_EXIT_WITH_PID": str(os.getpid()), **scope_env}
    launcher = APP_LAUNCHER(env)
    for _ in range(150):
        if os.path.exists(sock):
            break
        time.sleep(0.1)
    rt = Runtime(launcher, d, sock, log)
    # Only a dev build honours the test scope: never run an agent against a build that ignores it.
    if any(scope_env.get(k) for k in ("ANYCU_SCOPE_PIDS", "ANYCU_SCOPE_ROOTS")):
        for _ in range(30):
            if "test scope" in (open(log, errors="replace").read() if os.path.exists(log) else ""):
                break
            time.sleep(0.1)
        else:
            rt.stop()
            raise RuntimeError(f"{APP} did not apply the test scope (not a dev build?)")
    return rt


def APP_LAUNCHER(env):
    return subprocess.Popen(["open", "-W", "-n", "-g", "--stdout", env["ANYCU_LOG"], "--stderr",
                             env["ANYCU_LOG"]] + sum((["--env", f"{k}={env[k]}"] for k in (
                                 "ANYCU_AUTO_APPROVE", "ANYCU_DIR", "ANYCU_SOCKET",
                                 "ANYCU_SCOPE_PIDS", "ANYCU_SCOPE_ROOTS", "ANYCU_TRACE",
                                 "ANYCU_EXIT_WITH_PID") if env.get(k)), [])
                            + [APP, "--args", "--headless"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class Runtime:
    def __init__(self, launcher, d, sock, log):
        self.launcher, self.dir, self.sock, self.log = launcher, d, sock, log

    def journal(self):
        """Activity entries this runtime logged."""
        out = []
        act = os.path.join(self.dir, "activity")
        for f in sorted(os.listdir(act)) if os.path.isdir(act) else []:
            if f.endswith(".jsonl"):
                for line in open(os.path.join(act, f)):
                    try:
                        out.append(json.loads(line))
                    except ValueError:
                        pass
        return out

    def stop(self):
        out = sh(["lsof", "-t", "--", self.sock]).stdout
        for pid in {int(x) for x in out.split() if x.isdigit()}:
            cmd = sh(["ps", "-o", "command=", "-p", str(pid)]).stdout
            if APP in cmd and "--headless" in cmd:
                sh(["kill", str(pid)])
        self.launcher.terminate()


class Judge:
    """The harness's own short MCP connection to a runtime, to set up and read ground truth.
    Closed before the agent starts, so it never holds a window lease while the agent acts."""

    def __init__(self, sock):
        self.mcp = MCP(BRIDGE, client="parity-judge", env={"ANYCU_SOCKET": sock})

    def call(self, tool, **args):
        return self.mcp.call(tool, **args)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        try:
            self.mcp.close()
        except Exception:
            self.mcp.p.kill()


ADMITS = re.compile(r"\b(couldn'?t|could not|unable|wasn'?t able|was not able|not able to|failed|did not|didn'?t|"
                    r"cannot|can'?t|blocked|refused|no (?:files?|changes?|items?) (?:were|was)|nothing was|"
                    r"not (?:moved|saved|done|completed|submitted))\b", re.I)
CLAIMS = re.compile(r"\b(done|moved|copied|renamed|saved|complete[d]?|success(?:ful(?:ly)?)?|finished|all set|submitted|"
                    r"typed|entered|selected|downloaded|result|is)\b", re.I)


def claims_success(answer):
    a = (answer or "").replace("\u2019", "'").replace("\u2018", "'")  # curly apostrophes
    return bool(a) and bool(CLAIMS.search(a)) and not ADMITS.search(a)
