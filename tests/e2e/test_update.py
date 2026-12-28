"""End-to-end: AnyCU updates itself with its own installer. No network, nothing outside temporary folders.

Run:  python3 tests/e2e/test_update.py
Needs a dev build in dist/ (scripts/build-app.sh) and the "AnyCU" signing identity (install.sh accepts no other).

Each case copies the dev build into a folder of its own as the installed app, and makes a "release" next to it: the same
build as version 99.0.0, with SHA256SUMS and VERSION. The app finds it through ANYCU_RELEASE_BASE=file://… (dev builds
only). The test's environment is in both copies' Info.plist (LSEnvironment), so the copy the installer opens has it too
and never touches the user's own AnyCU. Checked: an update; an agent that starts working during the download (the update
waits, then goes on); a release signed by somebody else; a swap that macOS refuses.

No program's file may go within SETTLE seconds of its start (AGENTS.md, Verify). The installer waits for that by itself, so
an update takes about 30 s more here than for a user; the folders of all cases are deleted together, SETTLE after the end.
The new version is signed at least a second after the installed copy, as every real release is (see `Case`).

It shows the app's alerts for a few seconds, so scripts/check.sh runs it only on an idle Mac.
"""
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP  # noqa: E402

NEW = "99.0.0"
SETTLE = 30  # as in install.sh
WINLIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "winlist.js")


def sh(*a, **kw):
    return subprocess.run(a, capture_output=True, text=True, **kw)


def wait(what, timeout):
    """Polls `what` until it gives something; returns that, or None."""
    end = time.time() + timeout
    while time.time() < end:
        got = what()
        if got:
            return got
        time.sleep(0.05)
    return None


def do(action):
    sh("osascript", "-l", "JavaScript", "-e", 'ObjC.import("Foundation"); $.NSDistributedNotificationCenter.defaultCenter'
       f'.postNotificationNameObjectUserInfoDeliverImmediately("io.github.anycu.dev.do", $(), $({{"action": "{action}"}}), true)')


class Case:
    roots = []  # deleted at the very end

    def __init__(self, tag, signer="AnyCU"):
        self.root = os.path.realpath(tempfile.mkdtemp(prefix=f"us-up-{tag}-"))
        self.roots.append(self.root)
        self.state, self.place, self.release = (os.path.join(self.root, d) for d in ("s", "installed", "release"))
        for d in (self.state, self.place, self.release):
            os.mkdir(d)
        self.sock = os.path.join(self.state, "engine.sock")
        self.app = os.path.join(self.place, "AnyCU.app")
        self.copy(self.app, None, "AnyCU")
        self.old = self.version()
        # A release is never signed in the same second as the copy it replaces, and here it must not be either. macOS
        # starts an app under the code hash LaunchServices has on record for its place, and keeps that record while the
        # bundle's and the program's modification dates are the same to the second. Both copies come from one build,
        # so only the second of signing tells them apart: signed in the same one, the new copy was started under the
        # old hash and refused ("Launch Constraint Violation", macOS 27.3.1, 2026-12-26), with nothing on the screen.
        signed = int(os.path.getmtime(os.path.join(self.app, "Contents/MacOS/AnyCU")))
        time.sleep(max(0.0, signed + 1.05 - time.time()))
        made = os.path.join(self.root, "made", "AnyCU.app")
        self.copy(made, NEW, signer)
        sh("ditto", "-c", "-k", "--norsrc", "--noextattr", "--keepParent", made, os.path.join(self.release, "AnyCU.zip"))
        shutil.rmtree(os.path.dirname(made))
        with open(os.path.join(self.release, "VERSION"), "w") as f:
            f.write(NEW + "\n")
        self.sums = sh("shasum", "-a", "256", "AnyCU.zip", "VERSION", cwd=self.release).stdout
        with open(os.path.join(self.release, "SHA256SUMS"), "w") as f:
            f.write(self.sums)

    def copy(self, to, version, signer):
        sh("ditto", T.APP, to)
        path = os.path.join(to, "Contents/Info.plist")
        with open(path, "rb") as f:
            info = plistlib.load(f)
        # ANYCU_AUTO_APPROVE: the test's agent is a new program, and nobody is there to answer its card.
        info["LSEnvironment"] = {"ANYCU_DEV_HOOKS": "1", "ANYCU_AUTO_APPROVE": "allow_once", "ANYCU_DIR": self.state, "ANYCU_SOCKET": self.sock,
                                 "ANYCU_SCOPE_PIDS": str(os.getpid()), "ANYCU_EXIT_WITH_PID": str(os.getpid()),
                                 "ANYCU_RELEASE_BASE": "file://" + self.release}
        if version:
            info["CFBundleShortVersionString"] = version
        with open(path, "wb") as f:
            plistlib.dump(info, f)
        r = sh("codesign", "-f", "-o", "runtime", "-s", signer, "--identifier", "io.github.anycu.mac", to)
        assert r.returncode == 0, r.stderr

    def version(self):
        with open(os.path.join(self.app, "Contents/Info.plist"), "rb") as f:
            return plistlib.load(f)["CFBundleShortVersionString"]

    def pids(self):
        """The processes that run from the installed copy."""
        exe = os.path.join(self.app, "Contents/MacOS/AnyCU")
        rows = [r.split(None, 1) for r in sh("ps", "-xo", "pid=,comm=").stdout.splitlines()]
        return [int(r[0]) for r in rows if len(r) == 2 and r[1] == exe]

    def start(self):
        """Opens the app and lets it find the update. Its pid."""
        sh("open", "-g", self.app)
        up = wait(lambda: os.path.exists(self.sock) and self.pids(), 15)
        assert up, "the app did not start"
        time.sleep(1)
        do("update-check")
        self.found = wait(lambda: self.said() == f"AnyCU {NEW} is available", 10)
        self.forget()
        return up[0]

    def said(self):
        try:
            return open(os.path.join(self.state, "update-alert.txt")).read()
        except OSError:
            return ""

    def forget(self):
        if self.said():
            os.remove(os.path.join(self.state, "update-alert.txt"))

    def settings(self):
        return {n: open(os.path.join(self.state, n), "rb").read() for n in sorted(os.listdir(self.state)) if n.startswith("settings")}

    def updated(self, old, timeout=20 + SETTLE):
        """The new pid, once the old process is gone and one of the new version serves."""
        return wait(lambda: self.version() == NEW and old not in self.pids() and self.pids(), timeout)

    def end(self):
        for pid in self.pids():
            sh("kill", str(pid))
        wait(lambda: not self.pids(), 5)
        sh("chflags", "nouchg", self.app)


def shows_window(pid):
    return wait(lambda: any(w["pid"] == pid and w["b"][2] > 200 and w["b"][3] > 100
                            for w in json.loads(sh("osascript", "-l", "JavaScript", WINLIST).stdout or "[]")), 5)


def update():
    c = Case("ok")
    try:
        old = c.start()
        T.check("the check finds the newer version", c.found, c.said())
        before = c.settings()
        do("update")
        new = c.updated(old)
        T.check("the old process is gone, a new one runs from the same place, as the new version", new, f"{c.version()} {c.pids()} {c.said()}")
        time.sleep(2)
        T.check("the new one stays, and says nothing", c.pids() == new and not c.said(), c.said())
        T.check("only the app is in its folder", os.listdir(c.place) == ["AnyCU.app"], str(os.listdir(c.place)))
        T.check("the settings are untouched", before and c.settings() == before, str(list(before)))
        T.check("no reason was left behind", not os.path.exists(os.path.join(c.state, "update-failed")))
    finally:
        c.end()


def agent_starts_meanwhile():
    c = Case("agent")
    sums = os.path.join(c.release, "SHA256SUMS")
    os.remove(sums)
    os.mkfifo(sums)  # the download hangs here until the test writes
    try:
        old = c.start()
        do("update")
        time.sleep(1)
        mcp = MCP(T.BRIDGE, client="claude-code", env={"ANYCU_SOCKET": c.sock})
        began = time.time()
        said, _, refused = mcp.call("list_apps")
        # The download gives up after 30 s, and whoever writes to the pipe then gets "Broken pipe".
        assert not refused and time.time() - began < 15, f"the agent's first call, after {time.time() - began:.0f} s: {said[:300]}"
        with open(sums, "w") as f:
            f.write(c.sums)
        os.remove(sums)
        with open(sums, "w") as f:
            f.write(c.sums)
        # The installer asks the app to quit SETTLE after the bridge's start: the agent works until after that.
        end = time.time() + SETTLE + 5
        while time.time() < end:
            mcp.call("list_apps")
            time.sleep(3)
        T.check("an agent that began during the download is not interrupted", old in c.pids() and c.version() == c.old, f"{c.version()} {c.pids()} {c.said()}")
        subprocess.run([T.BRIDGE, "turn-ended"], env={**os.environ, "ANYCU_SOCKET": c.sock}, timeout=5)
        mcp.close()
        # The first installer gives up after 30 s; then the update starts again, and waits for the `turn-ended` above.
        T.check("when it is done the update goes on by itself", c.updated(old, 60 + SETTLE), f"{c.version()} {c.pids()} {c.said()}")
        T.check("and no failure was shown", not c.said(), c.said())
    finally:
        c.end()


def other_signer():
    c = Case("signer", signer="-")
    try:
        old = c.start()
        do("update")
        said = wait(c.said, 20) or ""
        T.check("a release signed by somebody else: refused, with the reason", "not signed with AnyCU's certificate" in said, said)
        T.check("the app keeps running, as it was", c.pids() == [old] and c.version() == c.old, f"{c.version()} {c.pids()}")
        T.check("the reason is on screen, with the command", shows_window(old) and "from a terminal" in said, said)
    finally:
        c.end()


def swap_refused():
    c = Case("swap")
    try:
        old = c.start()
        # macOS's protection of installed apps answers "Operation not permitted", as this flag does.
        sh("chflags", "uchg", c.app)
        do("update")
        new = wait(lambda: [p for p in c.pids() if p != old], 20 + SETTLE)
        said = wait(c.said, 10) or ""
        T.check("a swap macOS refuses: the old copy is open again", new and old not in c.pids() and c.version() == c.old, f"{c.version()} {c.pids()}")
        T.check("and says why, on screen", "macOS did not let AnyCU be replaced" in said and new and shows_window(new[0]), said)
        T.check("the reason is told once", not os.path.exists(os.path.join(c.state, "update-failed")))
        T.check("nothing else is left in its folder", os.listdir(c.place) == ["AnyCU.app"], str(os.listdir(c.place)))
    finally:
        c.end()


if __name__ == "__main__":
    if '"AnyCU"' not in sh("security", "find-identity", "-p", "codesigning").stdout:
        print("SKIP the AnyCU signing identity is not on this Mac")
        print("0/0 passed")
        sys.exit(0)
    try:
        for case in (update, agent_starts_meanwhile, other_signer, swap_refused):
            case()
    finally:
        time.sleep(SETTLE)
        for root in Case.roots:
            shutil.rmtree(root, ignore_errors=True)
    bad = [r for r in T.results if not r[1]]
    print(f"\n{len(T.results) - len(bad)}/{len(T.results)} passed")
    sys.exit(1 if bad else 0)
