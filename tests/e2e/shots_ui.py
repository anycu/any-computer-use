"""Screenshots of the app's own windows for review (not a pass/fail test): every Settings pane,
a search and its result, the Add App sheet, the shortcut recorder, Activity, the welcome window (its five steps
live, then every sample state of each in light and dark) and the guides' floating panels.

Run:  python3 tests/e2e/shots_ui.py <out dir>
Starts the dev app (dist/) with its own state folder and socket, opens its windows, captures
only those windows (screencapture -l <window id>), and quits it. Windows are opened through
the dev hooks (never through LaunchServices, which could start the installed copy instead).
Brings the app's windows to the front for a few seconds: run on an idle Mac.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import SCRATCH  # noqa: E402

DOMAIN = "io.github.anycu.mac"
CLI = [os.path.join(T.ROOT, "scripts/anycu.sh"), "cli"]
WINS = os.path.join(SCRATCH, "parity/bin/wins2")  # tests/parity/wins.swift: window id, owner pid, title


def windows():
    """{window id: "pid\ttitle"} of every AnyCU's windows (the installed copy may be running too)."""
    if not os.path.exists(WINS):
        os.makedirs(os.path.dirname(WINS), exist_ok=True)
        subprocess.run(["swiftc", "-O", os.path.join(T.ROOT, "tests/parity/wins.swift"), "-o", WINS], check=True)
    out = subprocess.run([WINS, "AnyCU"], capture_output=True, text=True).stdout
    return {int(a): b for a, b in (l.split("\t", 1) for l in out.splitlines() if "\t" in l)}


def target(wid):
    """The dev CLI's name for one window of this app: by pid, never by name."""
    return f"pid:{windows()[wid].split(chr(9))[0]}@{wid}"


def wait_window(title, timeout=8):
    t0 = time.time()
    while time.time() - t0 < timeout:
        for w, t in windows().items():
            if title.lower() in t.lower():
                return w
        time.sleep(0.3)
    return None


def post(action, **info):
    info = json.dumps({"action": action, **info})
    subprocess.run(["osascript", "-l", "JavaScript", "-e",
                    'ObjC.import("Foundation"); $.NSDistributedNotificationCenter.defaultCenter'
                    '.postNotificationNameObjectUserInfoDeliverImmediately("io.github.anycu.dev.preview", $(), '
                    f'$({info}), true)'], capture_output=True)


def shot(wid, path):
    subprocess.run(["screencapture", "-x", "-o", "-l", str(wid), path])
    print("saved", path)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="us-shots-")
    os.makedirs(out, exist_ok=True)
    front = T.front_pid()
    d = tempfile.mkdtemp(prefix="us-shots-app-")
    sock = os.path.join(d, "engine.sock")
    env = ["--env", "ANYCU_DEV_HOOKS=1", "--env", "ANYCU_AUTO_APPROVE=allow_once", "--env", f"ANYCU_DIR={d}", "--env", f"ANYCU_SOCKET={sock}",
           "--env", f"ANYCU_EXIT_WITH_PID={os.getpid()}"]
    subprocess.run(["open", "-n", "-g"] + env + [T.APP])
    try:
        for _ in range(100):
            if os.path.exists(sock):
                break
            time.sleep(0.1)
        time.sleep(1)

        def state(name="preview-state.json"):
            """What the app reports when it changed (`DevHooks.report`)."""
            try:
                with open(os.path.join(d, name)) as f:
                    return json.load(f)
            except (OSError, ValueError):
                return {}

        post("open-welcome")
        w = wait_window("Welcome")
        if w:
            # Active, so its buttons have their real colours; the hook's own request may be refused by macOS.
            T.bring_back(int(windows()[w].split("\t")[0]))
            time.sleep(1)
            print("the app is active:", state().get("active"))
        if w:
            for page in range(1, 6):
                post("welcome-step", step=page)
                time.sleep(3)  # into the scene, and the agents found
                shot(w, os.path.join(out, f"welcome-{page}.png"))
            states = state("welcome-states.json") or []
            print(len(states), "sample states")
            for look in ("light", "dark"):
                for s in states:
                    post("welcome-step", appearance=look, **s)
                    time.sleep(0.8)  # past the step's cross-fade
                    shot(w, os.path.join(out, f"welcome-{look}-{s['step']}-{s['state']}.png"))
                for name in ("control", "recording", "extension"):
                    post("show-panel", name=name, appearance=look)
                    time.sleep(1.2)  # the report comes every half second
                    panel = state().get("guide_panel")
                    if panel:
                        shot(panel, os.path.join(out, f"panel-{look}-{name}.png"))
                    else:
                        print("not shown: the panel", name)
                    post("hide-panel")
            post("welcome-step", step=1)
        before = set(windows())
        post("open-settings")
        w = None
        for _ in range(30):
            new = [i for i in windows() if i not in before]
            if new:
                w = new[0]
                break
            time.sleep(0.3)
        if not w:
            print("no Settings window:", windows())
            return
        time.sleep(1)

        def tree():
            return subprocess.run(CLI + ["tree", target(w), "800"], capture_output=True, text=True).stdout

        def press(pattern, what):
            m = re.search(pattern, tree())
            if not m:
                print(f"not found: {what}")
                return False
            subprocess.run(CLI + ["press", target(w), m.group(1)], capture_output=True)
            time.sleep(1.2)
            return True

        def settings(**info):
            js = ", ".join(f'"{k}": "{v}"' for k, v in info.items())
            subprocess.run(["osascript", "-l", "JavaScript", "-e",
                            'ObjC.import("Foundation"); $.NSDistributedNotificationCenter.defaultCenter'
                            '.postNotificationNameObjectUserInfoDeliverImmediately("io.github.anycu.dev.settings", $(), '
                            f'$({{{js}}}), true)'], capture_output=True)
            time.sleep(1.2)

        # Each pane, then scrolled to its last row (the window is as tall as the screen in a test instance).
        last = {"general": "pause-all", "agents": "same-window", "apps": "default-tier", "approvals": "touch-id",
                "browsers": "allowed-sites", "preview": "hide-full-screen", "privacy": "activity-files", "advanced": "reset"}
        for pane, row in last.items():
            settings(choose=pane)
            shot(w, os.path.join(out, f"settings-{pane}.png"))
            settings(choose=row)
            time.sleep(1.5)  # the row's highlight fades first
            shot(w, os.path.join(out, f"settings-{pane}-end.png"))
            if pane == "agents":
                settings(choose="connect")
                time.sleep(1.5)
                shot(w, os.path.join(out, "settings-agents-middle.png"))
            if pane == "general" and press(r"\[(\d+)\] Button desc=\"⌃⌥⌘P\"", "the Pause shortcut button"):
                shot(w, os.path.join(out, "settings-recorder.png"))
                subprocess.run(CLI + ["key", target(w).split("@")[0], "escape"], capture_output=True)
            if pane == "apps" and press(r"\[(\d+)\] Button[^\n]*\"Add App…\"", "Add App…"):
                shot(w, os.path.join(out, "settings-add-app.png"))
                subprocess.run(CLI + ["key", target(w).split("@")[0], "escape"], capture_output=True)
        # Search, then choose a result: its pane opens scrolled to the row, marked for a moment.
        settings(query="touch")
        shot(w, os.path.join(out, "settings-search.png"))
        settings(choose="touch-id")
        shot(w, os.path.join(out, "settings-search-chosen.png"))
        settings(query="")
        post("open-activity")
        a = wait_window("Activity")
        if a:
            time.sleep(1)
            shot(a, os.path.join(out, "activity.png"))
    finally:
        out_pids = subprocess.run(["lsof", "-t", "--", sock], capture_output=True, text=True).stdout.split()
        for p in out_pids:
            cmd = subprocess.run(["ps", "-o", "command=", "-p", p], capture_output=True, text=True).stdout
            if T.APP in cmd:
                subprocess.run(["kill", p])
        T.bring_back(front)
    print("out:", out)


if __name__ == "__main__":
    main()
