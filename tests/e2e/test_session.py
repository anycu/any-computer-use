"""End-to-end: tasks end by themselves, and the preview follows them (G1-G5 of the parity plan).

Run:  python3 tests/e2e/test_session.py
Needs a dev build in dist/ (scripts/build-app.sh) with Accessibility and Screen Recording.
Starts the dev app in its normal UI mode with dev hooks (ANYCU_DEV_HOOKS=1), its own state
folder and socket, and a test scope of Calculator only. The app writes the preview's state to
<state folder>/preview-state.json and takes commands as distributed notifications (drag, close,
pill, window), which run the same code as the preview's controls.

Checks: the preview shows within 300 ms of a task's first call; it is the live window, shaped
like the app's window; a drag moves it and the place is kept for the next task; the turn-end
signal ends the task within 3 s, shows the end state, then nothing is left (no preview, no
capture); × hides it for that task only; the pill style sticks; a quiet agent's task ends after
the idle time; the preview is back for the next task each time.

Watching (the preview hides while the user is in the agent's window) and the agent's cursor on the
window (an overlay directly above its target, inside its frame, gone with it, on a full-screen target
too) are checked from the window server's list (tests/e2e/winlist.js, 20 ms samples). They bring
Calculator and TextEdit to the front and put a TextEdit window full screen, so they need the idle Mac.

Safety: only Calculator (quit at the end if this test started it) and the test's own app
instance (stopped by pid). The preview's saved position is the app's own preference, shared
with the installed app: it is saved first and put back. The preview floats over the screen
for about a minute, so scripts/check.sh runs this only on an idle Mac.
"""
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

SKIPPED = []


def low_power():
    """Low Power Mode on for the current power source (pmset -g shows the settings in use). The CPU
    budgets are set at full clocks; slower cores take about twice the CPU time for the same work."""
    out = subprocess.run(["pmset", "-g"], capture_output=True, text=True).stdout
    return re.search(r"^\s*(lowpowermode|powermode)\s+1\b", out, re.M) is not None


def skip(name, why):
    SKIPPED.append(name)
    print(f"SKIP {name}  — {why}")


def cpu_check(name, cpu, limit):
    """A CPU budget check: judged at full power only, and shown as skipped otherwise (never hidden)."""
    if low_power():
        skip(name, f"Low Power Mode is on ({cpu:.2f}%)")
    else:
        T.check(name, True, speed=(cpu, limit, "%"))
from mcp_client import MCP  # noqa: E402

DOMAIN = "io.github.anycu.mac"
KEY = "PreviewFrame"


def awake(pid):
    """Whether `pid` holds the display-awake assertion AnyCU takes while a task is open."""
    out = subprocess.run(["pmset", "-g", "assertions"], capture_output=True, text=True).stdout
    return any(f"pid {pid}(" in l and "An agent is working" in l for l in out.splitlines())


def post(action, **kw):
    info = ", ".join([f'"action": "{action}"'] + [f'"{k}": {v}' for k, v in kw.items()])
    subprocess.run(["osascript", "-l", "JavaScript", "-e",
                    'ObjC.import("Foundation"); $.NSDistributedNotificationCenter.defaultCenter'
                    f'.postNotificationNameObjectUserInfoDeliverImmediately("io.github.anycu.dev.preview", $(), '
                    f'$({{{info}}}), true)'], capture_output=True)


def do(action):
    """A dev action of the app itself (AnyCUApp.swift), e.g. appshot."""
    subprocess.run(["osascript", "-l", "JavaScript", "-e",
                    'ObjC.import("Foundation"); $.NSDistributedNotificationCenter.defaultCenter'
                    f'.postNotificationNameObjectUserInfoDeliverImmediately("io.github.anycu.dev.do", $(), $({{"action": "{action}"}}), true)'],
                   capture_output=True)


class App:
    def __init__(self, tag, scope, **more):
        self.dir = tempfile.mkdtemp(prefix=f"us-e2e-{tag}-")
        self.sock = os.path.join(self.dir, "engine.sock")
        self.log = os.path.join(self.dir, "app.log")
        env = {"ANYCU_DEV_HOOKS": "1", "ANYCU_AUTO_APPROVE": "allow_once", "ANYCU_DIR": self.dir, "ANYCU_SOCKET": self.sock,
               "ANYCU_SCOPE_PIDS": scope, "ANYCU_EXIT_WITH_PID": str(os.getpid()), **more}
        args = ["open", "-n", "-g", "--stdout", self.log, "--stderr", self.log]
        for k, v in env.items():
            args += ["--env", f"{k}={v}"]
        subprocess.run(args + [T.APP])
        for _ in range(100):
            if os.path.exists(self.sock):
                break
            time.sleep(0.1)

    def state(self):
        try:
            return json.load(open(os.path.join(self.dir, "preview-state.json")))
        except (OSError, ValueError):
            return {}

    def appshot(self, timeout=15):
        """Takes an Appshot; what AnyCU said about it."""
        def said():
            return re.findall(r"AnyCU appshot: (.*)", open(self.log).read())
        before, end = len(said()), time.time() + timeout
        do("appshot")
        while len(said()) == before and time.time() < end:
            time.sleep(0.05)
        return (said()[before:] or [f"nothing in {timeout} s"])[0]

    def wait(self, pred, timeout):
        """Polls the preview state until pred(state) holds; returns (state, seconds) or (last, None)."""
        t0 = time.time()
        s = {}
        while time.time() - t0 < timeout * T.PATIENCE:
            s = self.state()
            if s and pred(s):
                return s, time.time() - t0
            time.sleep(0.02)
        return s, None

    def pid(self):
        out = subprocess.run(["lsof", "-t", "--", self.sock], capture_output=True, text=True).stdout.split()
        return int(out[0]) if out else None

    def cpu(self, secs):
        """The app's CPU use (percent of one core) over `secs`."""
        def t():
            out = subprocess.run(["ps", "-o", "time=", "-p", str(self.pid())], capture_output=True, text=True).stdout
            m, sec = out.strip().split(":")
            return float(m) * 60 + float(sec)
        a = t()
        time.sleep(secs)
        return (t() - a) / secs * 100

    def settled_frame(self, timeout=3):
        """The preview's frame once it has stood still for 0.6 s (a resize animates for 0.25 s, and the app
        writes its state when it changed, looking twice a second)."""
        t0, last, since = time.time(), None, 0
        while time.time() - t0 < timeout:
            f = self.state().get("frame")
            if f and f == last and time.time() - since > 0.6:
                return f
            if f != last:
                last, since = f, time.time()
            time.sleep(0.05)
        return last

    def sample(self, name, secs):
        """With US_SAMPLE=<folder>: where the CPU goes, as a sample(1) call tree in <folder>/<name>.txt."""
        if os.environ.get("US_SAMPLE"):
            subprocess.Popen(["sample", str(self.pid()), str(secs), "-file", os.path.join(os.environ["US_SAMPLE"], name + ".txt")],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def stop(self):
        out = subprocess.run(["lsof", "-t", "--", self.sock], capture_output=True, text=True).stdout
        for pid in {int(x) for x in out.split() if x.isdigit()}:
            cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
            if T.APP in cmd:
                subprocess.run(["kill", str(pid)])


WINLIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "winlist.js")


def windows():
    """On-screen windows, front to back (JXA: no permissions needed)."""
    out = subprocess.run(["osascript", "-l", "JavaScript", WINLIST], capture_output=True, text=True).stdout
    return json.loads(out or "[]")


def front(name):
    """Brings an app to the front and checks that it got there (another app may take the front back)."""
    for _ in range(3):
        subprocess.run(["open", "-a", name], capture_output=True)
        time.sleep(0.5)
        now = subprocess.run(["osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit");'
                              "$.NSWorkspace.sharedWorkspace.frontmostApplication.localizedName.js"],
                             capture_output=True, text=True).stdout.strip()
        if now == name:
            return


def app_name(pid):
    out = subprocess.run(["ps", "-o", "comm=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return os.path.basename(out) or (f"pid {pid}" if pid else "nothing")


class FrontWatch(threading.Thread):
    """Looks for an app in front that isn't in `ours` (pids; the first is the one in front now): the user's,
    who is back at the Mac."""

    def __init__(self, ours):
        super().__init__(daemon=True)
        self.ours, self.last, self.other, self.done = ours, ours[0], None, threading.Event()
        self.start()

    def look(self):
        pid = T.front_pid()
        if pid in self.ours:
            self.last = pid
        elif pid:
            self.other = pid

    def run(self):
        while not self.done.wait(0.2):
            self.look()

    def change(self):
        """"the front app changed: A → B" if that happened since the last call, else None."""
        self.look()
        other, self.other = self.other, None
        return other and f"the front app changed: {app_name(self.last)} → {app_name(other)}"


def winflag(win, flag, on):
    """A window's AXFullScreen / AXMinimized, through the dev CLI (scratch apps only)."""
    return subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "winflag", win[0], str(win[1]),
                           flag, "true" if on else "false"], capture_output=True, text=True).stdout.strip()


def close_doc(path):
    """Closes the TextEdit window that shows this document, found by its path (through Accessibility, with the
    dev CLI): the test's own, in a folder made for it, and no other. Nothing is in it to save."""
    subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "winclose", "TextEdit",
                    "/".join(path.split("/")[-2:])], capture_output=True, text=True)


def relation(ws, overlay, target):
    """The overlay against its target in one window list: target-off | absent | above (directly,
    same frame) | above-moved | buried | elsewhere (above, but with a window between)."""
    ids = [w["id"] for w in ws if w["b"][2] > 40 and w["b"][3] > 40 or w["id"] in (overlay, target)]
    if target not in ids:
        return "target-off"
    if overlay not in ids:
        return "absent"
    i, j = ids.index(overlay), ids.index(target)
    if i > j:
        return "buried"
    if i != j - 1:
        return "elsewhere"
    box = {w["id"]: w["b"] for w in ws}
    return "above" if box[overlay] == box[target] else "above-moved"


def timeline(app, overlay, target, secs, action, hold=None):
    """Samples the window server every 20 ms for `secs` while `action` runs at 0.5 s; returns
    [(seconds, relation)] at each change. `hold` is called in between to keep the task open."""
    p = subprocess.Popen(["osascript", "-l", "JavaScript", WINLIST, "sample", str(secs), "20"],
                         stdout=subprocess.PIPE, text=True)
    time.sleep(0.5)
    action()
    t0 = time.time()
    while time.time() - t0 < secs - 0.5 and hold:
        hold()
        time.sleep(0.3)
    out, _ = p.communicate()
    rows, t_first = [], None
    for line in out.splitlines():
        s = json.loads(line)
        t_first = t_first or s["t"]
        r = relation(s["w"], overlay, target)
        if not rows or rows[-1][1] != r:
            rows.append((round(s["t"] - t_first, 2), r))
    return rows


def longest(rows, state, secs):
    """The longest time `state` lasted in a timeline that ran `secs`."""
    ends = [t for t, _ in rows[1:]] + [secs]
    return max([e - t for (t, r), e in zip(rows, ends) if r == state] or [0])


def winmove(name, wid, x, y, raise_=False):
    """Moves (and optionally raises) one window through Accessibility, with the dev CLI (scratch apps only)."""
    subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "winmove", name, str(wid), str(x), str(y)]
                   + (["raise"] if raise_ else []), capture_output=True, text=True)


def on_screen(name, pid):
    """Moves an app's window up when it hangs below the main display: the preview hides only for a window that is
    mostly on screen (seen 2026-12-26: Calculator came up with just its title bar showing, and two checks failed)."""
    h = float(subprocess.run(["osascript", "-l", "JavaScript", "-e", 'ObjC.import("CoreGraphics");'
                              "$.CGDisplayBounds($.CGMainDisplayID()).size.height"], capture_output=True, text=True).stdout or 0)
    for w in windows():
        x, y, _, wh = w["b"]
        if str(w["pid"]) == str(pid) and w["layer"] == 0 and wh > 64 and y < h < y + wh:
            print(f"note: {name}'s window hung below the screen ({w['b']}): moved up")
            winmove(name, w["id"], x, h - wh)


def turn_ended(sock):
    """What an agent's Stop hook runs (here the test process is the agent: the bridge's parent)."""
    subprocess.run([T.BRIDGE, "turn-ended"], env={**os.environ, "ANYCU_SOCKET": sock}, timeout=5)


def main():
    was_front = T.front_pid()
    had_calc = bool(subprocess.run(["pgrep", "-x", "Calculator"], capture_output=True).stdout.strip())
    subprocess.run(["open", "-g", "-a", "Calculator"])
    time.sleep(1.5)
    calc = subprocess.run(["pgrep", "-x", "Calculator"], capture_output=True, text=True).stdout.split()[0]
    on_screen("Calculator", calc)
    had_te =bool(subprocess.run(["pgrep", "-x", "TextEdit"], capture_output=True).stdout.strip())
    doc = os.path.join(tempfile.mkdtemp(prefix="us-e2e-doc-"), "scratch.txt")
    doc2 = os.path.join(os.path.dirname(doc), "scratch2.txt")
    open(doc, "w").write("hello\n")
    subprocess.run(["open", "-g", "-a", "TextEdit", doc])
    time.sleep(2)
    te = subprocess.run(["pgrep", "-x", "TextEdit"], capture_output=True, text=True).stdout.split()[0]
    saved = subprocess.run(["defaults", "export", DOMAIN, "-"], capture_output=True).stdout
    subprocess.run(["defaults", "delete", DOMAIN, KEY], capture_output=True)
    app = App("session", f"{calc},{te}")
    mcp = MCP(T.BRIDGE, client="claude-code", env={"ANYCU_SOCKET": app.sock})
    try:
        T.check("the dev app reports its preview state", app.wait(lambda s: "mode" in s, 10)[1] is not None,
                f"log: {open(app.log).read()[-400:] if os.path.exists(app.log) else ''}")

        # 1. Shows on the first call of a task, as the live window shaped like the app's window.
        t0 = time.time()
        text, _, err = mcp.call("get_app_state", app="Calculator", screenshot=False)
        s, dt = app.wait(lambda s: s.get("visible"), 3)
        shown_after = time.time() - t0 if dt is not None else None
        T.check("the preview shows within 300 ms of the first call",
                shown_after is not None, f"(the call took part of it) {s}", speed=(shown_after or 0, 0.3 + 0.25, "s"))
        T.check("a task is open: the app holds a display-awake assertion", awake(app.pid()), "pmset -g assertions")
        T.check("one agent: the live window (not a card deck)", s.get("mode") == "window", s)
        s, _ = app.wait(lambda s: s.get("streams", 0) >= 1, 3)
        T.check("the window is captured live while the agent works", s.get("streams", 0) >= 1, s)
        # The first call tells the preview the window's shape; the resize animates (0.25 s).
        s, _ = app.wait(lambda s: s.get("frame") and s["frame"][3] > s["frame"][2], 2)
        f = app.settled_frame() or s.get("frame") or [0, 0, 1, 1]
        T.check("shaped like Calculator's window (taller than wide)", f[3] > f[2], f)

        # Weight (T11): the live preview's steady cost (after capture start-up), while it streams.
        time.sleep(3)
        def picture(name):  # what the preview looks like, while the task is still open
            if os.environ.get("US_SAMPLE"):
                size = (app.state().get("frame") or f)[2:]
                wid = next((w["id"] for w in windows() if w["pid"] == app.pid() and w["b"][2:] == size), 0)
                subprocess.run(["screencapture", "-x", "-o", "-l", str(wid), os.path.join(os.environ["US_SAMPLE"], name)])
        picture("preview.png")
        # A quiet task ends 10 s after its last call, which fell into the end of these 6 s: the end state coming up
        # counted as the preview's steady cost (4.3-5.0 % against 1.8-4.2 %, nine runs of three builds, 2026-12-24).
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        time.sleep(1)
        app.sample("live", 5)
        cpu = app.cpu(6)
        open_still = all(t["state"] != "done" for t in app.state().get("tasks", [])) and app.state().get("streams") == 1
        print(f"note: app CPU with the live preview: {cpu:.1f}% (the task open to the end: {open_still})")
        cpu_check("the live preview costs under 5 % CPU", cpu, 5)
        if os.environ.get("US_SAMPLE"):  # …and that it follows a change after standing still
            # The agent acts again while the ended task still shows (seen as an empty grey box, 2026-12-24): first
            # both cards, then the new task's alone.
            s, dt = app.wait(lambda s: any(t["state"] == "done" for t in s.get("tasks", [])), 15)
            mcp.call("press_key", app="Calculator", key="7")
            s, both = app.wait(lambda s: s.get("mode") == "deck", 1)
            print(f"note: acted again while the ended task showed: {dt is not None}, both cards: {both is not None}")
            time.sleep(0.6)
            picture("preview-deck.png")
            app.wait(lambda s: s.get("mode") == "window" and [t["state"] != "done" for t in s.get("tasks", [])] == [True], 5)
            for name in ("preview-still.png", "preview-changed.png"):
                if name == "preview-changed.png":
                    mcp.call("press_key", app="Calculator", key="7")
                f = app.settled_frame() or f
                time.sleep(1.5)
                picture(name)

        # 1b. An open menu comes as its own image after the window's (T7). Calculator's Mode menu.
        text, _, _ = mcp.call("get_app_state", app="Calculator", full=True, screenshot=False)
        m = re.search(r'\[(\d+)\] (?:MenuButton|Button|PopUpButton)[^\n]*"Mode"', text)
        if m:
            mcp.call("click", app="Calculator", element_index=int(m.group(1)))
            text, images, _ = mcp.call("get_app_state", app="Calculator")
            opened = re.search(r"\] Menu(\s|$)", text) is not None
            T.check("an open menu is shown as a second image", not opened or len(images) >= 2,
                    f"menu open: {opened}; {len(images)} images; {text[-300:]}")
            for _ in range(3):
                if not re.search(r"\] Menu(\s|$)", text):
                    break
                mcp.call("press_key", app="Calculator", key="escape")
                text, _, _ = mcp.call("get_app_state", app="Calculator", screenshot=False)
            T.check("…and Escape closes it", re.search(r"\] Menu(\s|$)", text) is None, text[-300:])
        else:
            print("SKIP menu image: Calculator has no Mode button here")


        # 1c. Watching: the preview hides while the user is in the agent's window, comes back when
        # they go to another app, and stays when the setting is off.
        def calls():
            mcp.call("get_app_state", app="Calculator", screenshot=False)

        def until(pred, secs):
            t0 = time.time()
            s = app.state()
            while time.time() - t0 < secs * T.PATIENCE and not pred(s):
                calls()
                s = app.state()
                time.sleep(0.1)
            return s, time.time() - t0

        since = time.time()

        def checked(name, ok, detail="", speed=None):
            """T.check, but skipped when the user came back during it: what is on screen is then theirs."""
            why = watch.change() or (None if ok and (not speed or speed[0] < speed[1]) else T.owner_came(since, detail))
            if why:
                skip(name, why)
            else:
                T.check(name, ok, detail, speed)

        front("Calculator")
        watch = FrontWatch([int(calc), int(te), app.pid()])
        s, dt = until(lambda s: s.get("watched") and s.get("mode") == "hidden", 3)
        print("note: Calculator's windows while it is in front:", [(w["id"], w["layer"], w["b"]) for w in windows() if str(w["pid"]) == calc])
        checked("Calculator in front (the agent's window): the preview hides", s.get("watched") and s.get("mode") == "hidden", s)
        front("TextEdit")
        s, dt = until(lambda s: s.get("mode") == "window" and not s.get("watched"), 3)
        checked("another app in front: the preview is back", s.get("mode") == "window" and not s.get("watched"), s)
        post("watch", on="false")
        front("Calculator")
        s, _ = until(lambda s: s.get("watched"), 1.5)
        checked("setting off: the preview stays while the user is in the agent's window",
                s.get("mode") == "window" and not s.get("watched"), s)
        post("watch", on="true")
        front("TextEdit")
        until(lambda s: s.get("mode") == "window", 3)

        # 1d. The agent's cursor on the window, from the window server's list.
        ov = (app.state().get("overlays") or [{}])[0]
        cw, ow = ov.get("target"), ov.get("window")
        checked("an overlay window exists for the agent's window", bool(cw and ow), app.state())
        ws = windows()
        te_win = next((w for w in ws if str(w["pid"]) == te and w["layer"] == 0 and w["b"][2] > 100), None)
        checked("TextEdit's window is listed (scratch app)", te_win is not None, ws[:5])
        if cw and ow and te_win:
            checked("the overlay is directly above its window, with the same frame (no pad)",
                    relation(ws, ow, cw) == "above", relation(ws, ow, cw))
            checked("another app's window in front covers it (below that window)",
                    [w["id"] for w in ws if w["id"] in (te_win["id"], ow)] == [te_win["id"], ow], "")
            rows = timeline(app, ow, cw, 3.5, lambda: front("Calculator"), calls)
            # (The factors of the overlay's limits stay under its 0.2 s tick, which would bring it back by itself.)
            checked("the user raises the agent's window: the overlay is hidden for under 0.15 s",
                    rows[-1][1] == "above", rows, speed=(longest(rows, "buried", 3.5), 0.15, "s", 1.3))
            # The user in the agent's window with the overlay on it: the engine must read that app as the one in
            # front (an Appshot asks it), not AnyCU's overlay, the window server's frontmost window.
            said, n = [], 10
            for _ in range(n):
                front("TextEdit")
                calls()
                front("Calculator")
                calls()
                time.sleep(0.5)
                ws = [w for w in windows() if w["layer"] == 0]
                if [w["id"] for w in ws[:2]] == [ow, cw]:
                    said.append(app.appshot())
            none = said.count("No app is in front.")
            print(f"note: the overlay on the front window in {len(said)} of {n} rounds; no app in front for the engine in {none}")
            checked("the user in the agent's window, the overlay on it: that app is in front for the engine",
                    len(said) >= n / 2 and all(x.startswith("Appshot of Calculator") for x in said), said)
            rows = timeline(app, ow, cw, 3.0, lambda: front("TextEdit"), calls)
            checked("another app comes in front: the overlay is never over it",
                    {r for _, r in rows} == {"above"}, rows)
            rows = timeline(app, ow, cw, 3.0, lambda: winflag(("Calculator", cw), "AXMinimized", True), calls)
            checked("the window is minimized: the overlay goes with it", rows[-1][1] == "target-off"
                    and all(r != "elsewhere" for _, r in rows), rows)
            rows = timeline(app, ow, cw, 3.0, lambda: winflag(("Calculator", cw), "AXMinimized", False), calls)
            checked("…and comes back with it", rows[-1][1] == "above", rows)
            rows = timeline(app, ow, cw, 3.0, lambda: subprocess.run(
                ["osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit");'
                 f"$.NSRunningApplication.runningApplicationWithProcessIdentifier({calc}).hide"]), calls)
            checked("the app is hidden: the overlay goes with it", rows[-1][1] == "target-off", rows)
            subprocess.run(["osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit");'
                            f"$.NSRunningApplication.runningApplicationWithProcessIdentifier({calc}).unhide"])
            time.sleep(1.5)
            calls()
            # Another app's window goes full screen (its own Space): the agent's window is on another Space.
            rows = timeline(app, ow, cw, 6.0, lambda: winflag(("TextEdit", te_win["id"]), "AXFullScreen", True), calls)
            checked("a full-screen app's Space: no overlay on screen, not even during the switch",
                    rows[-1][1] == "target-off" and not any(r in ("buried", "elsewhere") for _, r in rows[1:]), rows)
            strays = [w for w in windows() if str(w["pid"]) == str(app.pid()) and w["layer"] == 0 and w["b"][2] > 40]
            checked("…and none of the app's windows is on that Space", not strays, strays)
            checked("…and the preview is hidden in it too", app.state().get("mode") == "hidden", app.state())
            winflag(("TextEdit", te_win["id"]), "AXFullScreen", False)
            time.sleep(4)
            calls()
            s, _ = until(lambda s: s.get("mode") == "window", 3)
            checked("leaving full screen: the preview is back", s.get("mode") == "window", s)
            ws = windows()
            checked("back on the agent's Space: the overlay is back above its window", relation(ws, ow, cw) == "above",
                    relation(ws, ow, cw))
            # The agent's window itself full screen: the cursor is drawn on it.
            ov2 = None
            for _ in range(10):
                mcp.call("get_app_state", app="TextEdit", screenshot=False)
                ov2 = next((o for o in app.state().get("overlays", []) if o["target"] == te_win["id"]), None)
                if ov2:
                    break
                time.sleep(0.3)
            checked("the agent moved to TextEdit's window", bool(ov2), app.state())
            # How fast the overlay follows what the user does inside the app (measured, printed as notes).
            if ov2:
                open(doc2, "w").write("second\n")
                subprocess.run(["open", "-g", "-a", "TextEdit", doc2])
                time.sleep(1.5)
                hold = lambda: mcp.call("get_app_state", app="TextEdit", screenshot=False)  # noqa: E731
                other = next((w for w in windows() if str(w["pid"]) == te and w["layer"] == 0 and w["id"] != te_win["id"]
                              and w["b"][2] > 100), None)
                checked("a second TextEdit window is listed (scratch app)", other is not None, windows()[:5])
                if other:
                    ow2, tw = ov2["window"], te_win["id"]
                    # Five runs of each (a single run is luck within the 0.2 s tick); the task is kept open by a call before each run, none while sampling.
                    buried, buried2, lag = [], [], []
                    for _ in range(5):
                        hold()  # no calls while sampling: only the overlay's own watching moves it
                        front("Calculator")
                        rows = timeline(app, ow2, tw, 2.5, lambda: front("TextEdit"))
                        buried.append(longest(rows, "buried", 2.5))
                    print(f"note: (i) the agent's app raised by activating it: overlay buried {buried} s (last: {rows})")
                    checked("the agent's app activated: the overlay is buried for under 0.1 s", True, buried,
                            speed=(max(buried), 0.1, "s", 1.5))
                    for _ in range(5):
                        # (ii) the app is in front with its other window over the agent's: raise the agent's.
                        hold()
                        winmove("TextEdit", other["id"], other["b"][0], other["b"][1], raise_=True)
                        time.sleep(0.8)
                        rows = timeline(app, ow2, tw, 2.0, lambda: winmove("TextEdit", tw, te_win["b"][0], te_win["b"][1], raise_=True))
                        buried2.append(longest(rows, "buried", 2.0))
                    print(f"note: (ii) the agent's window raised in its frontmost app: overlay buried {buried2} s (last: {rows})")
                    checked("raised inside its own frontmost app: back above the window within 0.1 s",
                            rows[-1][1] == "above", f"{buried2} {rows}", speed=(max(buried2), 0.1, "s", 1.5))
                    # (iii) the window is moved: how long the overlay stays at the old place.
                    for i in range(5):
                        hold()
                        dx = 120 if i % 2 == 0 else 0
                        rows = timeline(app, ow2, tw, 2.0, lambda: winmove("TextEdit", tw, te_win["b"][0] + dx, te_win["b"][1] + dx / 2))
                        lag.append(longest(rows, "above-moved", 2.0))
                    print(f"note: (iii) the window moved: overlay at the old place {lag} s (last: {rows})")
                    checked("the window is moved: the overlay follows within 0.1 s", rows[-1][1] == "above", f"{lag} {rows}",
                            speed=(max(lag), 0.1, "s", 1.5))
                    winmove("TextEdit", tw, te_win["b"][0], te_win["b"][1])
                    time.sleep(0.5)
                close_doc(doc2)
            if ov2:
                hold = lambda: mcp.call("get_app_state", app="TextEdit", screenshot=False)  # noqa: E731
                rows = timeline(app, ov2["window"], te_win["id"], 6.0,
                                lambda: winflag(("TextEdit", te_win["id"]), "AXFullScreen", True), hold)
                checked("the agent's window full screen: the overlay shows on it", rows[-1][1] == "above", rows)
                winflag(("TextEdit", te_win["id"]), "AXFullScreen", False)
                time.sleep(4)
                hold()
            front("TextEdit")
            calls()
        watch.done.set()
        # The preview is Calculator's shape again before the drag test measures it.
        app.wait(lambda s: s.get("frame") and s["frame"][3] > s["frame"][2], 3)
        app.settled_frame()

        # 2. Drag: moves, and the place is kept.
        before = app.settled_frame() or f  # the frame right before the drag
        post("drag", dx=-140, dy=-90)
        s, _ = app.wait(lambda s: s.get("frame") and abs(s["frame"][0] - (before[0] - 140)) < 2, 3)
        T.check("a drag moves the preview", s.get("frame") and abs(s["frame"][1] - (before[1] - 90)) < 2,
                f"{before} → {s.get('frame')}")
        T.check("the dragged place is saved", s.get("saved") and abs(s["saved"][0] - s["frame"][0]) < 2, s)
        moved = s.get("frame")

        # 3. The turn ends: end state, then nothing left.
        t0 = time.time()
        turn_ended(app.sock)
        s, dt = app.wait(lambda s: any(t.get("end_reason") == "turn_ended" for t in s.get("tasks", [])), 3)
        T.check("the turn-end signal ends the task within 3 s, with an end state", dt is not None, s,
                speed=(dt or 0, 3, "s"))
        s, dt = app.wait(lambda s: not s.get("visible") and s.get("streams", 1) == 0, 6)
        T.check("then no preview and no capture", dt is not None, s)
        T.check("…within 3 s of the turn's end plus the end state (2.5 s)", True, speed=(time.time() - t0, 6.5, "s"))
        T.check("no task left", app.wait(lambda s: not s.get("all_tasks"), 2)[1] is not None, app.state())
        T.check("…and the awake assertion is released", not awake(app.pid()), "pmset -g assertions")

        # 4. The next task: back, at the dragged place.
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        s, dt = app.wait(lambda s: s.get("visible"), 2)
        T.check("the next task shows the preview again", dt is not None, s)
        # Once its resize has settled; a resize keeps the top edge and the screen side it is on
        # (the left edge for a preview on the left, the right edge for one on the right).
        fr = app.settled_frame() or s.get("frame") or [0, 0, 0, 0]
        T.check("…where it was dragged (top edge and side kept)",
                moved and abs((fr[1] + fr[3]) - (moved[1] + moved[3])) < 3
                and (abs(fr[0] - moved[0]) < 3 or abs((fr[0] + fr[2]) - (moved[0] + moved[2])) < 3),
                f"{moved} vs {fr}")

        # 5. × hides it for this task only.
        post("close")
        s, dt = app.wait(lambda s: not s.get("visible"), 2)
        T.check("× hides the preview", dt is not None, s)
        s, _ = app.wait(lambda s: s.get("streams", 1) == 0, 2)
        T.check("…and stops the capture", s.get("streams") == 0, s)
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        time.sleep(0.5)
        T.check("…and stays hidden for the rest of that task", not app.state().get("visible"), app.state())
        turn_ended(app.sock)
        app.wait(lambda s: not s.get("all_tasks"), 5)
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        s, dt = app.wait(lambda s: s.get("visible"), 2)
        T.check("…and is back for the next task", dt is not None, s)

        # 6. Pill: sticks for later tasks; the window style comes back the same way.
        post("pill")
        s, dt = app.wait(lambda s: s.get("mode") == "pill", 2)
        T.check("minimize turns it into a pill", dt is not None, s)
        T.check("the pill captures nothing", app.wait(lambda s: s.get("streams") == 0, 2)[1] is not None, app.state())
        # A task open in pill mode (no capture): the cursor overlay's steady cost, with a cheap call every 4 s to keep it open.
        t_end, cpu_pill = time.time() + 20, []
        th = threading.Thread(target=lambda: cpu_pill.append(app.cpu(20)))
        th.start()
        while time.time() < t_end:
            mcp.call("get_app_state", app="Calculator", screenshot=False)
            time.sleep(4)
        th.join()
        print(f"note: app CPU, a task open in pill mode: {cpu_pill[0]:.2f}%")
        turn_ended(app.sock)
        app.wait(lambda s: not s.get("all_tasks"), 5)
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        s, dt = app.wait(lambda s: s.get("visible"), 2)
        T.check("the pill is remembered for the next task", s.get("mode") == "pill" and s.get("style") == "pill", s)
        post("window")
        s, dt = app.wait(lambda s: s.get("mode") == "window", 2)
        T.check("expand brings the live window back (and remembers it)", dt is not None and s.get("style") == "window", s)

        # 7. An agent that never says its turn ended: the task ends after the idle time. That is
        # 10 s for an agent that calls briskly, stretched (to 90 s at most) for one that has been
        # seen to take longer between its calls, as this test's own pauses do.
        mcp.call("get_app_state", app="Calculator", screenshot=False)
        t0 = time.time()
        s, dt = app.wait(lambda s: any(t.get("end_reason") == "idle" for t in s.get("tasks", [])), 100)
        T.check("a quiet agent's task ends by itself after the idle time (10 s, up to 90 s for a slow-paced agent)",
                dt is not None and 9 < time.time() - t0 < 95, f"{time.time() - t0:.1f} s; {s}")
        s, dt = app.wait(lambda s: not s.get("visible") and s.get("streams", 1) == 0 and not s.get("all_tasks"), 5)
        T.check("…and then nothing is left", dt is not None, s)
        time.sleep(2)  # past the capture and panel teardown
        app.sample("idle", 18)
        cpu = app.cpu(20)  # ps counts 0.01 s steps: 0.05 % over 20 s
        print(f"note: app CPU idle (no task): {cpu:.2f}%")
        cpu_check("idle, the app costs under 0.5 % CPU", cpu, 0.5)
    finally:
        try:
            mcp.close()
            app.stop()
        finally:
            close_doc(doc)
            close_doc(doc2)
            # Put the app's preferences back as they were (only the preview position changes).
            subprocess.run(["defaults", "delete", DOMAIN, KEY], capture_output=True)
            if saved:
                p = subprocess.run(["defaults", "import", DOMAIN, "-"], input=saved, capture_output=True)
                if p.returncode != 0:
                    print("note: could not restore the app's preferences: " + p.stderr.decode()[:200])
            if not had_calc:
                subprocess.run(["kill", calc])
            if not had_te:
                subprocess.run(["kill", te])
            T.bring_back(was_front)

    failed = [r for r in T.results if not r[1]]
    print(f"\n{len(T.results) - len(failed)}/{len(T.results)} passed"
          + (f", {len(SKIPPED)} skipped" if SKIPPED else ""))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
