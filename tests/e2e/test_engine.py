"""End-to-end: the signed app (headless) + anycu-mcp + real apps.

Run:  python3 tests/e2e/test_engine.py
Needs dist/AnyCU.app built and Accessibility granted to AnyCU.
Uses an isolated settings folder and socket; opens TextEdit and Calculator in
the background. The user's front app must not change at any point.
"""
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
from mcp_client import MCP, SCRATCH  # noqa: E402

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
# ANYCU_APP: test another copy of the dev build (e.g. a frozen one while dist/ is rebuilt).
APP = os.environ.get("ANYCU_APP") or os.path.join(ROOT, "dist/AnyCU.app")
BRIDGE = os.path.join(APP, "Contents/MacOS/anycu-mcp")
# A fresh document per run, so TextEdit never sees its open file change on disk.
DOC_NAME = f"anycu-e2e-{os.getpid()}"
FIXTURE_DOC = os.path.join(tempfile.gettempdir(), DOC_NAME + ".txt")

# A test stands in for the user touching a window: writing an app's pid here marks that app's windows
# touched (the hardware counters that detect a real touch can't be driven by a test).
TOUCH_FILE = os.environ.setdefault("ANYCU_DEV_TOUCH_FILE", os.path.join(tempfile.gettempdir(), f"us-touch-{os.getpid()}"))

results = []

# Set by tests/ci/mac.sh on GitHub's shared Macs, never on a person's. A release run ignores it.
SLOW_MAC = os.environ.get("ANYCU_SLOW_MAC") == "1" and os.environ.get("ANYCU_RELEASE") != "1"
PATIENCE = 3 if SLOW_MAC else 1  # how much longer a wait for something that has to happen may take


def owner_idle():
    """Seconds since the user touched the Mac (the tool scripts/check.sh waits with), or "?"."""
    try:
        return subprocess.run([os.path.join(SCRATCH, "parity/bin/owner-idle")],
                              capture_output=True, text=True).stdout.split()[0]
    except (OSError, IndexError):
        return "?"


def owner_came(since, detail):
    """Why a check that failed is no failure: the user used the Mac after `since`. None when they didn't, or can't tell."""
    idle = owner_idle()
    if idle != "?" and float(idle) < time.time() - since:
        return f"the user used the Mac {idle} s ago; without that it is a failure: {detail}"


def check(name, cond, detail="", speed=None):
    """`speed`: (measured, limit, unit[, factor]), a limit that is only about speed: `measured` has to be under it. On a
    slow Mac one missed by less than `factor` (3) is a SLOW line, which counts as passed. What must be true on every Mac
    belongs in `cond`; `factor` stays below what the check would measure if the thing were broken."""
    if speed:
        measured, limit, unit, factor = (*speed, 3)[:4]
        figures = f"{round(measured, 2)} {unit} against {limit} {unit}"
        if SLOW_MAC and cond and limit <= measured < limit * factor:
            results.append((name, True, figures))
            print(f"SLOW {name}  — {figures}")
            return
        cond, detail = cond and measured < limit, f"{figures}; {detail}"
    if not cond:  # (Input can get lost when someone uses the Mac during a run.)
        detail = f"{detail} [the Mac was last touched {owner_idle()} s ago]"
    results.append((name, bool(cond), detail))
    print(("PASS " if cond else "FAIL ") + name + (f"  — {detail}" if detail and not cond else ""))


def front_pid():
    out = subprocess.run(["lsappinfo", "info", "-only", "pid", "-app", subprocess.run(
        ["lsappinfo", "front"], capture_output=True, text=True).stdout.strip()], capture_output=True, text=True).stdout
    m = re.search(r"(\d+)", out)
    return int(m.group(1)) if m else None


def bring_back(pid):
    """Puts the app that was in front before a test back in front (nothing if it has quit)."""
    if pid:
        subprocess.run(["osascript", "-l", "JavaScript", "-e",
                        f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid})'
                        '.activateWithOptions(0)'], capture_output=True)


def pids_of(name):
    out = subprocess.run(["pgrep", "-x", name], capture_output=True, text=True).stdout.split()
    return {int(x) for x in out}


def calculator(mcp, app="Calculator"):
    """Calculator's rows. (Up to macOS 26 its display holds invisible direction marks: "\u200e408".)"""
    return mcp.call("get_app_state", full=True, app=app)[0].replace("\u200e", "")


def display(tree, number):
    """Calculator shows this number: in one field from macOS 27 on, as a text before."""
    return re.search(rf'(Edit field"|StaticText) value="{number}"', tree) is not None


def clear_key(tree):
    """The key that takes back what was typed: Clear; on macOS 15 it is Delete, one digit at a time."""
    return "Clear" if index_of(tree, "Clear") is not None else "Delete"


def clear_all(mcp):
    """Takes back what was typed until the key reads All Clear, then All Clear."""
    for _ in range(12):
        text = calculator(mcp)
        i = index_of(text, "All Clear")
        if i is not None:
            mcp.call("click", app="Calculator", element_index=i)
            return
        mcp.call("click", app="Calculator", element_index=index_of(text, clear_key(text)))


class Headless:
    """The headless runtime. `open -W` only waits for the app, so stopping the
    launcher alone leaves the runtime running: stop the process that holds
    the socket too."""

    def __init__(self, launcher, sock):
        self.launcher, self.sock = launcher, sock

    def pids(self):
        out = subprocess.run(["lsof", "-t", "--", self.sock], capture_output=True, text=True).stdout
        mine = APP
        for pid in {int(x) for x in out.split() if x.isdigit()}:
            cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
            if mine in cmd and "--headless" in cmd:
                yield pid

    def terminate(self):
        for pid in self.pids():
            subprocess.run(["kill", str(pid)])
        self.launcher.terminate()


def start_headless(tag, approve, extra_env=None):
    d = tempfile.mkdtemp(prefix=f"us-e2e-{tag}-")
    sock = os.path.join(d, "engine.sock")
    log = os.path.join(d, "headless.log")
    # ANYCU_EXIT_WITH_PID: the runtime exits when this test process is gone (even if killed).
    env = {**os.environ, "ANYCU_AUTO_APPROVE": approve, "ANYCU_DIR": d, "ANYCU_SOCKET": sock,
           "ANYCU_LOG": log, "ANYCU_EXIT_WITH_PID": str(os.getpid()),
           **(extra_env or {})}
    p = subprocess.Popen([os.path.join(ROOT, "scripts/anycu.sh"), "headless"], env=env,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists(sock):
            break
        time.sleep(0.1)
    return Headless(p, sock), sock, log


# Finder's codes for its views (`FXPreferredViewStyle`), as its view pop-up names them.
FINDER_VIEWS = {"icnv": "as Icons", "Nlsv": "as List", "clmv": "as Columns", "glyv": "as Gallery"}


def finder_default_view():
    """The view Finder opens a folder in that has none of its own (read only)."""
    r = subprocess.run(["defaults", "read", "com.apple.finder", "FXPreferredViewStyle"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else "icnv"


def finder_view(mcp, window, to, app="Finder"):
    """Chooses `to` ("as Icons", "as List", "as Columns", "as Gallery") with a Finder window's view
    pop-up, or the View menu where that pop-up can't be found, unless it shows that view already, and
    returns the window's full read. The caller checks the view (`finder_shows`).
    The view chosen last in any window also becomes Finder's default for folders without a view of
    their own (measured 2026-12-26): a suite that switches views must choose the one it started
    from again before it ends (`finder_restore_view`)."""
    def read():
        return mcp.call("get_app_state", app=app, window=str(window), full=True, screenshot=False)[0]
    text = read()
    if finder_shows(text, to):
        return text
    # By its value too: no pop-up described as "… view" was found on macOS 27.0.1, nor in gallery view on 26 (2026-12-27).
    m = re.search(r"\[(\d+)\] PopUpButton(?: desc=\"(?:icon|list|column|gallery) view\""
                  r"|[^\n]* value=\"as (?:Icons|List|Columns|Gallery)\")", text)
    if m:
        mcp.call("select", app=app, element_index=int(m.group(1)), items=[to])
        time.sleep(0.6)
        text = read()
    if not finder_shows(text, to):
        mcp.call("click", app=app, menu=f"View > {to}")
        time.sleep(0.6)
        text = read()
    return text


def finder_shows(text, view):
    """Whether a Finder window's read shows `view` ("as Icons"…), by its file list."""
    name = {"as Icons": "icon", "as List": "list", "as Columns": "column", "as Gallery": "gallery"}[view]
    return re.search(rf'^ *\[\d+\] (?:List|Outline|Table|Browser)\b[^\n]* desc="{name} view"', text, re.M) is not None


def finder_facts(text):
    """What a failed view check needs from a Finder window's read: its folder line, its lists, its toolbar's menus."""
    return "\n".join(re.findall(r"^(?:Folder: | *\[\d+\] (?:List|Outline|Table|Browser|PopUpButton|MenuButton|RadioGroup)\b)[^\n]*",
                                text, re.M))[:1500]


def finder_list_view(mcp, window, app="Finder"):
    """Puts one Finder window in list view: the Finder tests read list rows, and a folder a test
    has just created opens in the user's default view. That default changes with it
    (`finder_view`). Returns the window's state afterwards."""
    for _ in range(3):
        text = finder_view(mcp, window, "as List", app)
        if 'Outline desc="list view"' in text:
            break
    return text


def finder_restore_view(mcp, window, was):
    """At a suite's end: when Finder's default view isn't `was` any more, chooses that view again
    in `window` (best effort), then checks that the default is what it was."""
    try:
        if finder_default_view() != was:
            finder_view(mcp, window, FINDER_VIEWS[was])
    except Exception as e:
        print(f"  choosing Finder's old view again failed: {e!r}")
    end = time.time() + 3
    while (now := finder_default_view()) != was and time.time() < end:
        time.sleep(0.2)
    check("Finder's default view for new folders is what it was", now == was, f"{was} → {now}")


def index_of(tree, label):
    m = re.search(r"\[(\d+)\][^\n]*\"" + re.escape(label) + r"\"", tree)
    return int(m.group(1)) if m else None


def main():
    # The suite works in the background: with one of its own apps in front, nearly every check would fail.
    for name in ("TextEdit", "Calculator"):
        if front_pid() in pids_of(name):
            print(f"FAIL can't run now: {name} is the app in front, and this suite drives it in the background. "
                  "Put another app in front and run it again.")
            sys.exit(1)
    with open(FIXTURE_DOC, "w") as f:
        f.write("AnyCU end-to-end document.\n")
    subprocess.run(["open", "-g", "-a", "TextEdit", FIXTURE_DOC])
    subprocess.run(["open", "-g", "-a", "Calculator"])
    time.sleep(2)
    front = front_pid()

    proc, sock, log = start_headless("allow", "allow_once")
    mcp = MCP(BRIDGE, client="claude-code", env={"ANYCU_SOCKET": sock})
    try:
        tools = [t["name"] for t in mcp.rpc("tools/list")["result"]["tools"]]
        check("tools/list has the 11 ChatGPT tools plus open_window, select, find, wait_for, batch", len(tools) == 16 and tools[:11] == ["list_apps", "get_app_state", "click", "set_value", "type_text", "press_key", "scroll", "drag", "paste", "select_text", "perform_secondary_action"], str(tools))

        text, _, _ = mcp.call("list_apps")
        check("list_apps shows Calculator", "com.apple.calculator" in text.lower())
        check("list_apps hides Terminal", "com.apple.Terminal" not in text)
        check("list_apps hides agent apps (T3 Code)", "t3code" not in text.lower())

        text, _, err = mcp.call("get_app_state", full=True, app="Terminal")
        check("blocked app is refused without revealing it", err and "No app called" in text, text)

        t0 = time.time()
        text, images, err = mcp.call("get_app_state", full=True, app="Calculator")
        took = time.time() - t0
        check("get_app_state Calculator", not err and "Clear" in text and "Equals" in text, text[:300])
        check("get_app_state is fast", True, speed=(took, 2.5, "s"))

        # After the user touches the window, x,y input is refused until the next get_app_state.
        with open(TOUCH_FILE, "w") as f:
            f.write(str(next(iter(pids_of("Calculator")))))
        time.sleep(1.5)  # the sampler runs while a task is open (the task clock ticks every 0.5 s)
        r, _, err = mcp.call("click", app="Calculator", x=1, y=1)
        check("x,y click is refused after the user touched the window", err and "The user changed" in r and "Nothing was done" in r, r)
        text = calculator(mcp)
        r, _, err = mcp.call("click", app="Calculator", x=1, y=1)
        check("get_app_state clears the mark", "The user changed" not in r, r)

        # 12 × 34 = by element index, re-reading state after each press.
        clear_all(mcp)
        for label in ["1", "2", "Multiply", "3", "4", "Equals"]:
            r, _, err = mcp.call("click", app="Calculator", element_index=index_of(calculator(mcp), label))
            if err:
                check(f"click {label}", False, r)
        text = calculator(mcp)
        check("Calculator 12 × 34 = 408 via element clicks", display(text, 408), text[:400])

        # Several clicks from one get_app_state: allowed while each element is unchanged.
        clear_all(mcp)
        text = calculator(mcp)
        idx = {l: index_of(text, l) for l in ["5", "6", "Add", "7", "Equals"]}
        errs = []
        for l in ["5", "6", "Add", "7", "Equals"]:
            r, _, err = mcp.call("click", app="Calculator", element_index=idx[l])
            if err:
                errs.append(f"{l}: {r}")
        text = calculator(mcp)
        check("indices from one get_app_state keep working for unchanged elements (56 + 7 = 63)",
              not errs and display(text, 63), "; ".join(errs) + " / " + text[:300])

        # Stale indices are refused once the element changed ("Clear" becomes "All Clear").
        text = calculator(mcp)
        mcp.call("click", app="Calculator", element_index=index_of(text, "8"))
        text = calculator(mcp)
        key = clear_key(text)
        i = index_of(text, key)
        r1, _, _ = mcp.call("click", app="Calculator", element_index=i)
        for _ in range(10):  # the key's label changes to "All Clear" just after
            text = calculator(mcp)
            if index_of(text, key) is None:
                break
            time.sleep(0.1)
        r, _, err = mcp.call("click", app="Calculator", element_index=i)
        check("an element_index whose element changed (Clear → All Clear) is refused",
              err and ("no longer" in r or "now shows" in r) and "Nothing was done" in r, r1 + " / " + r)

        # Tree diffs: a second read with nothing changed is a one-line summary;
        # after a value-only change only that row comes back.
        mcp.call("get_app_state", app="TextEdit", window=DOC_NAME)
        r, _, _ = mcp.call("get_app_state", app="TextEdit", window=DOC_NAME)
        check("unchanged window returns a short summary", "No change since your last get_app_state" in r and "TextArea" not in r, r[:300])

        # Typing a whole expression reaches Calculator (one character per event).
        clear_all(mcp)
        r, _, err = mcp.call("type_text", app="Calculator", text="17*23=")
        time.sleep(0.3)
        text = calculator(mcp)
        check("type_text \"17*23=\" into Calculator gives 391", not err and display(text, 391), r + " / " + text[:300])
        clear_all(mcp)

        # A double click takes the SkyLight pixel path (no AXPress): the button registers.
        text, images, _ = mcp.call("get_app_state", full=True, app="Calculator")
        i7 = index_of(text, "7")
        r, _, err = mcp.call("click", app="Calculator", element_index=i7, click_count=2)
        text = calculator(mcp)
        check("pixel click (SkyLight) reached Calculator", display(text, "7+"), r + " / " + text[:300])
        clear_all(mcp)

        # Held click and held key (duration): the button and the key are released after the hold.
        text = calculator(mcp)
        r, _, err = mcp.call("click", app="Calculator", element_index=index_of(text, "4"), duration=0.6)
        text = calculator(mcp)
        check("click(duration) is a held pointer click that registers once",
              not err and "holding the button down 0.6 s" in r and display(text, 4),
              r + " / " + text[:300])
        r, _, err = mcp.call("press_key", app="Calculator", key="5", duration=0.6)
        text = calculator(mcp)
        check("press_key(duration) holds the key, then releases it (one 5, no repeats)",
              not err and "held down 0.6 s" in r and display(text, 45),
              r + " / " + text[:300])
        r, _, err = mcp.call("press_key", app="Calculator", key="cmd+c", duration=1)
        check("a held key with cmd is refused", err and "can't be held" in r and "Nothing was done" in r, r)

        # TextEdit: type with a line break, then select and set value.
        text, _, err = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
        ta = re.search(r"\[(\d+)\] TextArea", text)
        check("TextEdit text area found", ta is not None, text[:300])
        if ta:
            idx = int(ta.group(1))
            r, _, err = mcp.call("type_text", app="TextEdit", text="Line one\nLine two ", element_index=idx)
            check("type_text with a line break", not err, r)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("typed text landed", "Line one Line two" in text, text[:300])
            r, _, _ = mcp.call("type_text", app="TextEdit", text="Z")
            check("an action returns only the rows it changed", "Changed rows" in r and "TextArea" in r and "CloseButton" not in r, r[:400])
            check("typing reports the field's new text", "Verified: the field now reads" in r, r[:300])
            r, _, _ = mcp.call("get_app_state", app="TextEdit", window=DOC_NAME)
            check("after that, get_app_state has nothing new", "No change since your last get_app_state" in r, r[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="Line two")
            check("select_text", not err, r)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            r, _, err = mcp.call("paste", app="TextEdit", text="Pasted!", element_index=idx)
            check("paste", not err, r)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("paste replaced the selection", "Pasted!" in text and "Line two" not in text, text[:300])
            check("no false redaction of scroll values", "[redacted]" not in text, text[:400])
            # Formatted paste (Markdown): a plain-text document takes the plain-text fallback.
            r, _, err = mcp.call("paste", app="TextEdit", text="**Agenda**\n- Budget review", element_index=idx,
                                 format="markdown")
            check("paste format=markdown", not err and "formatted" in r, r[:300])
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("…a plain document gets the plain text (no Markdown marks)",
                  "Agenda" in text and "• Budget review" in text and "**" not in text, text[:400])
            r, _, err = mcp.call("paste", app="TextEdit", text="x", element_index=idx, format="rtf")
            check("an unknown paste format is refused", err and "Unknown format" in r, r)
            # cmd shortcuts go through the app's menu (works in the background).
            mcp.call("type_text", app="TextEdit", text=" XYZZY", element_index=idx)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("typed XYZZY", "XYZZY" in text, text[:300])
            # cmd+z through the Edit menu, with the agent's window made the main window.
            r, _, err = mcp.call("press_key", app="TextEdit", key="cmd+z")
            check("press_key cmd+z used the Edit menu", not err and "menu: Undo" in r, r)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("cmd+z undid the typing", "XYZZY" not in text, text[:300])
            # An ordinary shortcut is sent, even when a Services item (app menu) uses its letter
            # with other modifiers (⇧⌘S is not ⌘S).
            r, _, err = mcp.call("press_key", app="TextEdit", key="cmd+s")
            check("press_key cmd+s saves (not refused)", not err and "menu: Save" in r, r[:300])
            # Text with line breaks and no element_index (the focused field of a background app) goes
            # in through Accessibility: no keys are posted, so none can reach another window.
            r, _, err = mcp.call("type_text", app="TextEdit", text=" Line A\nLine B")
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME, screenshot=False)
            check("type_text with line breaks into a background app sends no keys",
                  not err and "no keys were sent" in r and "Line B" in text, r[:300])
            # The user's clipboard never goes in through press_key.
            r, _, err = mcp.call("press_key", app="TextEdit", key="cmd+v")
            check("press_key cmd+v is refused (clipboard stays private)", err and "paste tool" in r, r)
            # cmd+a in a background text field (menus there are often out of date): typing then replaces everything.
            r, _, err = mcp.call("press_key", app="TextEdit", key="cmd+a")
            check("press_key cmd+a selected all", not err and "selected all" in r, r)
            mcp.call("type_text", app="TextEdit", text="Replaced")
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            check("cmd+a selected everything", re.search(r'TextArea value="Replaced"', text) is not None, text[:300])
            # select_text: prefix/suffix pick one of several occurrences; several matches refuse; caret placement.
            mcp.call("press_key", app="TextEdit", key="cmd+a")
            mcp.call("type_text", app="TextEdit", text="cat one, cat two, cat three")
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="cat", prefix="one, ", suffix=" two")
            check("select_text with prefix and suffix", not err and "Verified: that range is selected" in r, r[:300])
            mcp.call("paste", app="TextEdit", text="dog", element_index=idx)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME, screenshot=False)
            check("…replaced the second occurrence only", 'value="cat one, dog two, cat three"' in text, text[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="cat", prefix="zzz ")
            check("select_text with a prefix that doesn't match selects nothing",
                  err and "with that prefix and suffix" in r and "Nothing was selected" in r, r[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="cat", suffix=" ")
            check("select_text refuses when several occurrences still match",
                  err and "appears 2 times" in r and "Nothing was selected" in r, r[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="cat")
            check("select_text without prefix/suffix uses the first and says so", not err and "the first was used" in r, r[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="three", selection_type="cursor_before")
            check("select_text cursor_before puts the caret", not err and "Put the caret before" in r, r[:300])
            mcp.call("type_text", app="TextEdit", text="big ")
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME, screenshot=False)
            check("…and typing goes in at the caret", 'value="cat one, dog two, cat big three"' in text, text[:300])
            r, _, err = mcp.call("select_text", app="TextEdit", element_index=idx, text="three", selection_type="cursor_after")
            mcp.call("type_text", app="TextEdit", text="!")
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME, screenshot=False)
            check("select_text cursor_after", not err and 'value="cat one, dog two, cat big three!"' in text, r[:200] + " / " + text[:300])
            # (The checks below expect the text as it was.)
            mcp.call("press_key", app="TextEdit", key="cmd+a")
            mcp.call("type_text", app="TextEdit", text="Replaced")
            # Menu bar commands by path (the parity 'menu' task): listed, run on the agent's window.
            text, _, _ = mcp.call("get_app_state", app="TextEdit", window=DOC_NAME, screenshot=False)
            check("get_app_state lists the menus", re.search(r"Menus: .*Edit.*Format", text) is not None, text[:400])
            r, _, err = mcp.call("find", app="TextEdit", menu="Edit")
            check("find(menu=Edit) lists its commands", not err and "Select All" in r and "Transformations" in r, r[:400])
            r, _, err = mcp.call("click", app="TextEdit", menu="Edit > Select All")
            check("click(menu=Edit > Select All)", not err, r[:300])
            r, _, err = mcp.call("click", app="TextEdit", menu="Edit > Transformations > Make Upper Case")
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME, screenshot=False)
            check("click(menu=Edit > Transformations > Make Upper Case) changed the text",
                  not err and 'TextArea value="REPLACED"' in text, r[:300] + " | " + text[:300])
            r, _, err = mcp.call("click", app="TextEdit", menu="Edit > Make Upper Case")
            check("an unknown menu name is refused, listing what is there",
                  err and "Nothing was done" in r and "Transformations" in r, r[:300])

        now = front_pid()
        # The user may switch apps during a run; only a switch to an app this test drives
        # (or to AnyCU) is ours.
        ours = set().union(*(pids_of(n) for n in ("TextEdit", "Calculator", "AnyCU")))
        check("front app never changed to an app the test drives", now == front or now not in ours,
              f"{front} → {now}")
        if now != front and now not in ours:
            print(f"note: the front app changed {front} → {now} (not an app this test drives: the user)")

        # Clean up: close the test document without saving (through the app's UI, in the background).
        text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
        m = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
        if m:
            mcp.call("click", app="TextEdit", element_index=int(m.group(1)))
            time.sleep(0.5)
            text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit", window=DOC_NAME)
            for label in ["Delete", "Don’t Save", "Don't Save", "Revert Changes"]:
                i = index_of(text, label)
                if i is not None:
                    mcp.call("click", app="TextEdit", element_index=i)
                    break
            # With no window left, TextEdit offers its menu bar; cmd+n opens a document.
            time.sleep(0.5)
            text, _, err = mcp.call("get_app_state", full=True, app="TextEdit")
            if "has no open window, so this is its menu bar" in text:
                r, _, err = mcp.call("press_key", app="TextEdit", key="cmd+n")
                check("cmd+n works in an app with no window", not err and "menu" in r, r)
                time.sleep(0.8)
                text, _, _ = mcp.call("get_app_state", full=True, app="TextEdit")
                check("the new document is there", "TextArea" in text, text[:300])
                m = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
                if m:
                    mcp.call("click", app="TextEdit", element_index=int(m.group(1)))
            else:
                print("skip: TextEdit has other windows open")
    finally:
        mcp.close()
        proc.terminate()
        # Close this test's document window (never another): later tests and the parity
        # harness refuse to work next to windows they didn't open.
        cli = [os.path.join(ROOT, "scripts/anycu.sh"), "cli"]
        w = f"TextEdit@{DOC_NAME}"
        tree = subprocess.run(cli + ["tree", w, "300"], capture_output=True, text=True).stdout
        m = re.search(r"\[(\d+)\] Button\(CloseButton\)", tree)
        if m and DOC_NAME in tree:
            subprocess.run(cli + ["press", w, m.group(1)], capture_output=True)
            time.sleep(1)
            tree = subprocess.run(cli + ["tree", w, "300"], capture_output=True, text=True).stdout
            d = re.search(r'\[(\d+)\] Button "(?:Delete|Don.t Save|Revert Changes)"', tree)
            if d:
                subprocess.run(cli + ["press", w, d.group(1)], capture_output=True)
        try:
            os.remove(FIXTURE_DOC)
        except OSError:
            pass

    # Declining approvals: a fresh runtime that answers "deny". Normal apps need
    # no first-use approval; an irreversible-looking action asks and is refused.
    proc, sock, log = start_headless("deny", "deny")
    mcp = MCP(BRIDGE, client="codex-mcp-client", env={"ANYCU_SOCKET": sock})
    try:
        text, _, err = mcp.call("get_app_state", full=True, app="Calculator")
        check("no first-use approval for a normal app", not err and "Clear" in text, text[:200])
        text, _, err = mcp.call("press_key", app="Calculator", key="cmd+delete")
        check("a declined action is refused and nothing is done", err and "declined" in text and "Nothing was done" in text, text)
    finally:
        mcp.close()
        proc.terminate()

    failed = [r for r in results if not r[1]]
    print(f"\n{len(results) - len(failed)}/{len(results)} passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
