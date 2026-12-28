"""End-to-end on Electron: the web test page in a background Electron window.

Run:  scripts/electron-fixture.sh && python3 tests/e2e/test_electron.py
Needs a dev build in dist/ (scripts/build-app.sh). Skips when the fixture is missing.
Checks that a freshly launched Electron app exposes its web content, and that
clicks, typing, keys and links reach the page without changing the user's front app.
Then the native Save sheet (drawn by macOS's panel service, as in Chrome's "Save As"):
its controls show even past the node budget, x,y clicks map to the right place, and
typing, keys and buttons work through Accessibility.
"""
import os
import re
import tempfile
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP, SCRATCH  # noqa: E402

DIR = os.environ.get("ANYCU_ELECTRON_DIR", SCRATCH + "/electron-fixture")
ELECTRON = os.path.join(DIR, "Electron.app")
PAGE = os.path.join(T.ROOT, "fixtures/web/index.html")


def launch(*env):
    args = ["open", "-g", "-n", ELECTRON, "--env", f"FIXTURE_HTML={PAGE}"]
    for e in env:
        args += ["--env", e]
    subprocess.run(args + ["--args", os.path.join(DIR, "app")])
    time.sleep(3)


def quit_fixture():
    subprocess.run(["pkill", "-f", os.path.join(ELECTRON, "Contents/MacOS/Electron")])
    time.sleep(1)


def page(front):
    launch()
    proc, sock, _ = T.start_headless("electron", "allow_always")
    mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
    try:
        def state():
            return mcp.call("get_app_state", full=True, app="Electron")[0]

        t = state()
        T.check("fresh Electron app shows its web content", "WebArea" in t and "Increment" in t, t[:400])
        m = re.search(r'\[(\d+)\] TextField "Name"', t)
        if m:
            r, _, err = mcp.call("type_text", app="Electron", text="Ada", element_index=int(m.group(1)))
            t = state()
            T.check("typing reaches an Electron text field", not err and "typed: Ada" in t, r + " / " + t[:400])
        r, _, err = mcp.call("click", app="Electron", element_index=T.index_of(t, "Increment"))
        t = state()
        T.check("click reaches the page (trusted)", "incremented trusted=true" in t, r + " / " + t[:400])
        # Return on the focused Increment button activates it again: the count goes to 2.
        r, _, err = mcp.call("press_key", app="Electron", key="Return")
        time.sleep(0.2)
        t = state()
        T.check("keys reach the page", re.search(r'Count:"\n\s*\[\d+\] StaticText value="2"', t) is not None, r + " / " + t[:400])
        # A link gets a real click (Chromium doesn't follow AXPress like a user click).
        r, _, err = mcp.call("click", app="Electron", element_index=T.index_of(t, "Open details"))
        t = state()
        T.check("one click activates a link (trusted)", "link opened trusted=true" in t, r + " / " + t[:400])
        T.check("front app never changed", T.front_pid() == front, f"{front} → {T.front_pid()}")
    finally:
        mcp.close()
        proc.terminate()
        quit_fixture()


def save_panel(front):
    out = os.path.join(tempfile.mkdtemp(prefix="us-e2e-save-"), "result.txt")
    launch("FIXTURE_SAVE=1", f"FIXTURE_SAVE_OUT={out}")
    proc, sock, _ = T.start_headless("save", "allow_always")
    mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
    try:
        def state():
            return mcp.call("get_app_state", full=True, app="Electron")

        t, imgs, _ = state()
        head = t.splitlines()[0]
        T.check("the Save sheet is the window read", "sheet on" in head and 'Button "Save"' in t, t[:300])
        T.check("the panel is flagged as a system panel", "system panel" in t, t[-600:])
        m = re.search(r"· (\d+)×(\d+) pt · screenshot (\d+)×(\d+) px", head)
        ok = m and abs(int(m[1]) / int(m[2]) - int(m[3]) / int(m[4])) < 0.02
        T.check("screenshot proportions match the frame (sheet + window)", ok, head)
        field = re.search(r'\[(\d+)\] TextField value="anycu-fixture.txt"', t)
        r, _, err = mcp.call("type_text", app="Electron", element_index=int(field[1]), text="x")
        r2, _, err2 = mcp.call("press_key", app="Electron", key="cmd+a")
        r3, _, err3 = mcp.call("type_text", app="Electron", text="from-anycu.txt")
        t, imgs, _ = state()
        T.check("typing, cmd+A and typing again fill the name field",
                not (err or err2 or err3) and 'TextField value="from-anycu.txt"' in t, f"{r} / {r2} / {r3}")
        r, _, err = mcp.call("press_key", app="Electron", key="Tab")
        T.check("keys the panel can't take fail loudly", err and "system panel" in r, r)
        where = T.index_of(t, "Where:")
        clicked, _, _ = mcp.call("click", app="Electron", element_index=where)
        t, _, _ = state()
        opened = re.search(r"\] Menu(\s|$)", t) is not None
        r, _, err = mcp.call("press_key", app="Electron", key="Escape")
        t, imgs, _ = state()
        T.check("a panel menu opens and Escape closes it", opened and re.search(r"\] Menu(\s|$)", t) is None, f"{clicked} / {r}")
        # x,y click on the Save button: its screen frame mapped into screenshot pixels.
        m = re.search(r"· (\d+)×(\d+) pt · screenshot (\d+)×(\d+) px", t)
        scale = int(m[3]) / int(m[1])
        x, y = save_pixel(scale)
        r, _, err = mcp.call("click", app="Electron", x=x, y=y)
        time.sleep(0.5)
        result = open(out).read() if os.path.exists(out) else "(none)"
        T.check("an x,y click on Save saves with the typed name",
                result.endswith("/from-anycu.txt"), f"{r} / {result}")
        T.check("front app never changed (panel)", T.front_pid() == front, f"{front} → {T.front_pid()}")
    finally:
        mcp.close()
        proc.terminate()
        quit_fixture()


def save_pixel(scale):
    """The Save button's centre in screenshot pixels. The screenshot covers the sheet
    and its window together, so pixels start at the corner of both."""
    cli = subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "probe", "Electron", "=Save"],
                         capture_output=True, text=True).stdout
    num = r"\(([-\d.]+), ([-\d.]+), ([-\d.]+), ([-\d.]+)\)"
    sheet = re.search(r"window rect Some\(" + num, cli)
    parent = re.search(r"parent rect Some\(" + num, cli)
    ox = min(float(sheet[1]), float(parent[1]))
    oy = min(float(sheet[2]), float(parent[2]))
    b = re.search(r"origin: CGPoint \{ x: ([-\d.]+), y: ([-\d.]+) \}, size: CGSize \{ width: ([\d.]+), height: ([\d.]+)", cli)
    cx, cy = float(b[1]) + float(b[3]) / 2, float(b[2]) + float(b[4]) / 2
    return round((cx - ox) * scale), round((cy - oy) * scale)


def main():
    if not os.path.isdir(ELECTRON):
        print("SKIP: no Electron fixture (run scripts/electron-fixture.sh)")
        return 0
    front = T.front_pid()
    page(front)
    save_panel(front)
    passed = sum(1 for _, ok, _ in T.results if ok)
    print(f"\n{passed}/{len(T.results)} passed")
    return 0 if passed == len(T.results) else 1


if __name__ == "__main__":
    sys.exit(main())
