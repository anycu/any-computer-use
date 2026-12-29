"""End-to-end on Google Chrome: links, tabs, a form, a download and a file upload,
in a separate, throwaway Chrome instance (scripts/chrome-fixture.sh).

Run:  python3 tests/e2e/test_chrome.py
Needs a dev build in dist/ (scripts/build-app.sh) and Google Chrome. Skips without Chrome.

Safety: the user's own Chrome may be running. Every call targets the bench instance by
pid (app="pid:N"), never by name; the fixture quits only that pid and deletes its
profile. Downloads go to the bench's folder; pages come from 127.0.0.1.

Steps the current tools can't do are printed as SKIP with the tool that would do them.
Each call's wall time is recorded; a summary is printed at the end.
"""
import base64
import contextlib
import ctypes
import glob
import http.server
import json
import os
import re
import shutil
import socketserver
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP  # noqa: E402

FIXTURE = os.path.join(T.ROOT, "scripts/chrome-fixture.sh")
CHROME_EXE = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
times = {}      # tool -> [ms]
skips = []      # (name, reason)
shots = None    # folder of the pictures `cover` looked at
notes = []      # observations for the lead (not pass/fail)
front_log = []  # (step, front pid) whenever the front app differs from the user's
began = time.time()


def skip(name, reason):
    skips.append((name, reason))
    print(f"SKIP {name}  — {reason}")


def note(text):
    notes.append(text)
    print(f"NOTE {text}")


def row(tree, pattern):
    """element_index of the first row matching `pattern` (regex, after the index)."""
    m = re.search(r"^\s*\[(\d+)\] " + pattern, tree, re.M)
    return int(m.group(1)) if m else None


def line(tree, pattern):
    m = re.search(r"^\s*\[\d+\] " + pattern + r".*$", tree, re.M)
    return m.group(0).strip() if m else "(no such row)"


OMNI = r'TextField "Address and search bar"'
# The engine takes this file's age for the time since the user's last key (dev builds, see coexist::keyboard_idle).
os.environ.setdefault("ANYCU_DEV_TYPIST_STAMP", os.path.join(tempfile.gettempdir(), f"us-typist-{os.getpid()}"))


def menu_seen(pid, work):
    """Runs `work` and says how often the program had a menu on the screen meanwhile, with what `work` returns."""
    watch = subprocess.Popen(["osascript", "-l", "JavaScript", os.path.join(os.path.dirname(os.path.abspath(__file__)), "winlist.js"),
                              "sample", "3", "30"], stdout=subprocess.PIPE, text=True)
    time.sleep(0.7)
    result = work()
    looks = [json.loads(l)["w"] for l in watch.communicate()[0].splitlines()]
    assert looks, "winlist.js answered nothing"
    return sum(any(w["pid"] == pid and w["layer"] == 101 for w in look) for look in looks), result


def a_key_of_the_users():
    open(os.environ["ANYCU_DEV_TYPIST_STAMP"], "w").close()


def goto(bench, page, marker):
    """Opens a bench page by typing its URL into the address bar. Returns (tree, (r, r2, err))."""
    t = bench.state()
    r, err = bench.call("type_text", step=f"(address bar: {page})", element_index=row(t, OMNI),
                        text=bench.url + page)
    r2, err2 = bench.call("press_key", step="(Return in address bar)", key="Return")
    t, _ = bench.wait(lambda t: marker in t)
    return t, (r, r2, err or err2)


def activate(pid):
    """Gives the front back to the user's app (JXA bridge, no Apple Events)."""
    subprocess.run(["osascript", "-l", "JavaScript", "-e",
                    f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid})'
                    '.activateWithOptions(0)'], capture_output=True)
    time.sleep(0.3)


def runtime_pids(sock):
    """The headless app serving `sock`. proc.terminate() stops only the `open -W` wrapper
    that scripts/anycu.sh execs, so the app itself must be stopped by pid."""
    out = subprocess.run(["lsof", "-t", "--", sock], capture_output=True, text=True).stdout
    return [int(p) for p in out.split() if p.isdigit() and int(p) != os.getpid()]


def other_chromes(bench_pid):
    out = subprocess.run(["ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
    return [int(l.split()[0]) for l in out.splitlines()
            if (l.strip().split(None, 1) + [""])[1].startswith(CHROME_EXE) and int(l.split()[0]) != bench_pid]


class Bench:
    def __init__(self, mcp, pid, user_front):
        self.mcp, self.app, self.user_front = mcp, f"pid:{pid}", user_front
        self.cold_ms = None
        self.url = ""

    def call(self, tool, step="", **args):
        assert "app" not in args, "the bench is always targeted by pid"
        t0 = time.perf_counter()
        text, _, err = self.mcp.call(tool, app=self.app, **args)
        ms = (time.perf_counter() - t0) * 1000
        if tool == "get_app_state" and self.cold_ms is None:
            self.cold_ms = ms  # first read: Chrome builds its web accessibility tree
        elif tool == "get_app_state" and "sheet on" in text.split("\n", 1)[0]:
            times.setdefault("get_app_state (Open panel)", []).append(ms)
        else:
            times.setdefault(tool, []).append(ms)
        f = T.front_pid()
        if f != self.user_front:
            front_log.append((f"{tool} {step}".strip(), f))
            activate(self.user_front)  # don't leave the user's keyboard on the bench
        return text, err

    def state(self):
        return self.call("get_app_state", full=True)[0]

    def wait(self, pred, timeout=6.0):
        """Reads the tree until pred(tree) holds. Returns (tree, reads)."""
        deadline, reads = time.time() + timeout, 0
        while True:
            t = self.state()
            reads += 1
            if pred(t) or time.time() > deadline:
                return t, reads
            time.sleep(0.15)

    def click(self, tree, pattern, step="", **kw):
        i = row(tree, pattern)
        if i is None:
            return f"(no row matching {pattern})", True
        return self.call("click", step=step or pattern, element_index=i, **kw)


def terminal(bench, log):
    """Text and keys for a terminal in a page ask, each with one card; its clicks and the field beside it don't."""
    asked = lambda: re.findall(r"^\[approval\] (.*)$", open(log).read(), re.M)
    t, _ = goto(bench, "terminal.html", "terminal status: ready")
    area = row(t, r'TextArea.*"Terminal input"')

    def new(tool, **args):
        n = len(asked())
        r, err = bench.call(tool, step="(terminal)", **args)
        return asked()[n:], err, r

    def one(cards, what):
        return (len(cards) == 1 and re.match(r"Let .+ type into the terminal in .+\?", cards[0]) is not None
                and what in cards[0] and "A terminal runs what is typed as a command." in cards[0])

    cards, err, r = new("click", element_index=row(t, r'StaticText.*"bench prompt"'))
    T.check("a click in a terminal asks nothing", not err and not cards, f"{cards} / {r[:300]}")
    cards, err, r = new("type_text", element_index=area, text="echo bench")
    T.check("typing into a terminal asks once, naming the text", not err and one(cards, "It would type “echo bench”."),
            f"{cards} / {r[:300]}")
    cards, err, r = new("press_key", key="Return")
    t, _ = bench.wait(lambda t: "terminal status: ran" in t, 3)
    T.check("Return in a terminal asks once, as a terminal and not as a message",
            not err and one(cards, "It would press Return.") and "terminal status: ran echo bench" in t, f"{cards} / {r[:300]}")
    cards, err, r = new("type_text", element_index=row(t, r'TextField.*"Plain notes"'), text="notes")
    T.check("typing into the field beside a terminal asks nothing", not err and not cards, f"{cards} / {r[:300]}")
    cards, err, r = new("press_key", key="Tab")
    T.check("a key in the field beside a terminal asks nothing", not err and not cards, f"{cards} / {r[:300]}")
    # Without macOS's "Keyboard navigation" (a new Mac, GitHub's) that Tab leads to the address bar, not to a button. `goto`
    # counts on a click there selecting the old address, which it does only in a bar that hasn't the focus: back to the page.
    bench.click(bench.state(), r'TextField.*"Plain notes"', step="(the focus back on the page)")


def run(bench, env, front):
    # 1. The page is in the tree.
    t, reads = bench.wait(lambda t: "links status: ready" in t)
    T.check("get_app_state shows the page (web area, status line, links)",
            'WebArea "Bench Links"' in t and row(t, r'Link "Go to page two"') is not None, t[:500])

    # A control that shows no menu: Chrome opens a bubble for it and comes to the front with it, and the
    # action fails. The user's app gets the front back at once, or their next words would go into the page.
    before, held, looks = len(front_log), [], []
    done = threading.Event()

    def watch():
        while not done.is_set():
            t0 = time.perf_counter()
            chrome = f"pid:{T.front_pid()}" == bench.app
            looks.append(time.perf_counter() - t0)
            if chrome:
                held.append(looks[-1])

    watcher = threading.Thread(target=watch)
    watcher.start()
    r, err = bench.call("select", step="(a toolbar button without a menu)", items=["8 guests"],
                        element_index=row(t, r'PopUpButton "View site information"'))
    done.set()
    watcher.join()
    T.check("an action that fails halfway leaves the user's app in front, at most a blink aside",
            # 0.6 s, not "a blink": the guard learns of the steal about 0.46 s after it started, on every Mac measured
            # (macOS names the active app that late), so this stood at 0.36 to 0.46 s against a limit of 0.4 and passed
            # or failed by the few hundredths at which Chrome came forward. A named limit (README). Back to 0.1 s once the guard asks the
            # window server itself.
            err and len(front_log) == before,
            # (Each look counts in full, so slow looks make this too long: how long they took, and what the guard says.)
            f"{r} / Chrome was in front for about {sum(held):.2f} s, in {len(held)} of {len(looks)} looks, the longest "
            f"{max(looks):.2f} s; {re.findall(r'front guard: .*', open(bench.log).read())}; {front_log[before:]}",
            # (Twice at most on a slow Mac: what is typed meanwhile goes into the page.)
            speed=(sum(held), 0.6, "s", 2))
    t, _ = bench.wait(lambda t: "links status: ready" in t)

    # 2. Same-tab link.
    r, err = bench.click(t, r'Link "Go to page two"')
    others = other_chromes(int(env["CHROME_PID"]))
    hint = re.search(r'get_app_state\("([^"]*)"\)', r)
    if others and hint:
        T.check("result hints name the instance the agent targeted (another Chrome is running)",
                hint.group(1) == bench.app, f'hint says get_app_state("{hint.group(1)}") but the agent used '
                f'app="{bench.app}"; "{hint.group(1)}" can resolve to the user\'s Chrome (pids {others}). Result: {r}')
    t, reads = bench.wait(lambda t: "page two status: loaded" in t)
    T.check("clicking a link loads page two in the same tab",
            not err and "page two status: loaded" in t and 'window "Bench Page Two' in t
            and re.search(r'Address and search bar" value="[^"]*/page2\.html"', t), r + " / " + t[:400])
    if reads > 1:
        note(f"same-tab link: {reads} get_app_state reads before page two showed (wait_for / load state would remove the polling)")

    # 3. Back button (toolbar).
    r, err = bench.click(t, r'Button "Back"')
    t, _ = bench.wait(lambda t: "links status: ready" in t)
    T.check("the toolbar Back button returns to the first page", not err and "links status: ready" in t, r)

    # 4. target=_blank opens a new tab.
    before = len(front_log)
    r, err = bench.click(t, r'Link "Open the new tab page"')
    T.check("opening a new tab from a link kept the user's front app", len(front_log) == before,
            f"the bench Chrome came to the front right after the click: {front_log[before:]} "
            "(it gives the front back by itself about a second later; the test restored it at once)")
    first = bench.state()
    t, reads = bench.wait(lambda t: "new tab status: opened" in t)
    tabs = re.findall(r'RadioButton\(TabButton\) "([^"]*)" value="(true|false)"', t)
    T.check("a target=_blank link opens a new tab, shown selected in the tab strip",
            not err and "new tab status: opened" in t and len(tabs) == 2
            and any(n.startswith("Bench New Tab") and v == "true" for n, v in tabs), f"{r} / tabs={tabs}")
    if "WebArea" not in first:
        title = re.search(r'window "([^"]*)"', first)
        note(f"new tab: the first get_app_state after the click had no web area yet (window "
             f"{title.group(1) if title else '?'!r}), {reads + 1} reads in all; nothing in the tree says the page is "
             "still loading (expected to need wait_for or a load-state field)")
    if any("Memory usage" in n for n, _ in tabs):
        note("tab titles carry live memory figures (\"… - Memory usage - 19.0 MB\"), so tab rows change between reads "
             "and break 'No change' diffs")

    # 5. Switch back to the first tab.
    r, err = bench.click(t, r'RadioButton\(TabButton\) "Bench Links')
    t, _ = bench.wait(lambda t: 'WebArea "Bench Links"' in t)
    T.check("clicking a tab switches to it",
            not err and re.search(r'TabButton\) "Bench Links[^"]*" value="true"', t) is not None, r)

    # 6. Address bar: type_text + Return navigates (the route the rest of the test uses).
    t, (r, r2, err) = goto(bench, "form.html", "form status: not submitted")
    T.check("type_text into the address bar + Return opens the form page",
            not err and "form status: not submitted" in t, f"{r} / {r2}")
    # set_value + Return (what an agent tries first). On this fresh page the focus is the
    # web area, so a Return that misses the address bar does nothing visible.
    r, err = bench.call("set_value", element_index=row(t, OMNI), value=env["URL"] + "page2.html")
    r2, err2 = bench.call("press_key", key="Return")
    time.sleep(0.6)
    t = bench.state()
    went = "page two status: loaded" in t
    page = re.search(r'WebArea "([^"]*)"', t)
    T.check("set_value on the address bar + Return navigates, or says the field lost focus",
            went or err or err2, f"{r} / {r2} / page is still {page.group(1) if page else '?'!r}: set_value doesn't "
            "focus the field, so Return went to the page (earlier run: it hit a focused target=_blank link and "
            "opened an extra tab)")
    if went:
        t, _ = goto(bench, "form.html", "form status: not submitted")

    form(bench, t, env)
    download(bench, env)
    upload(bench, env)
    overlay(bench)
    article(bench)
    hold(bench)

    # The bench's Chrome in front is a failure whoever uses the Mac; another app there can be the user's doing.
    detail = f"user front {front}; changed at: {front_log}"
    ours = any(f"pid:{pid}" == bench.app for _, pid in front_log)
    why = T.owner_came(began, detail) if front_log and not ours else None
    if why:
        skip("front app never changed", why)
    else:
        T.check("front app never changed", not front_log, detail)


def form(bench, t, env):
    r, err = bench.call("set_value", element_index=row(t, r'TextField "Full name"'), value="Ada Lovelace")
    r2, err2 = bench.call("type_text", element_index=row(t, r'TextArea "Comments"'), text="Line one\nLine two")
    t = bench.state()
    T.check("set_value fills a text input; type_text fills a textarea",
            not (err or err2) and 'TextField "Full name" value="Ada Lovelace"' in t
            and row(t, r'TextArea "Comments" value="Line one.Line two"') is not None, f"{r} / {r2} / "
            + line(t, 'TextArea'))
    if 'Typed "Line one Line two"' in r2:
        note('type_text result flattens the line break: it says Typed "Line one Line two" (the page got a newline)')

    # <select>: set_value first (one call), then the two-step popup route.
    sel = r'PopUpButton "Colour"'
    r, err = bench.call("set_value", element_index=row(t, sel), value="Blue")
    t = bench.state()
    ok = 'PopUpButton "Colour" value="Blue"' in t
    T.check("set_value on a <select> changes it, or fails loudly", ok or err,
            f"result: {r!r} but the tree still has {line(t, sel)}")
    if not ok:
        r, err = bench.click(t, sel)
        t, _ = bench.wait(lambda t: row(t, r'MenuItem "Blue"') is not None, 3)
        r2, err2 = bench.click(t, r'MenuItem "Blue"')
        if err2 and "out of date" in r2:
            # The menu was still settling when read (its items' frames moved): read again, as an agent would.
            note(f"<select> option click refused as out of date right after the menu opened ({r2[:60]}…); "
                 "a second read + click worked. wait_for(menu shown) would save the round trip")
            t = bench.state()
            r2, err2 = bench.click(t, r'MenuItem "Blue"')
        t, _ = bench.wait(lambda t: 'PopUpButton "Colour" value="Blue"' in t, 3)
        T.check("choose a <select> option: click the popup, then the option",
                not (err or err2) and 'PopUpButton "Colour" value="Blue"' in t, f"{r} / {r2} / {line(t, sel)}")
    # One call: the select tool picks an option by name and closes the menu.
    t = bench.state()
    r, err = bench.call("select", element_index=row(t, sel), items=["Green"])
    t = bench.state()
    T.check("select picks a <select> option by name in one call (verified)",
            not err and "Verified" in r and 'PopUpButton "Colour" value="Green"' in t,
            f"{r} / {line(t, sel)}")
    # An open menu takes the user's keys, from another app too (macOS gives it the keyboard): while they type, the
    # option is chosen without one. (Nobody types the first time: its menu shows, so this check can see one.)
    pid, seen = int(env["CHROME_PID"]), []
    for name, types in (("Red", False), ("Blue", True)):
        time.sleep(0 if types else 3)
        times_seen, (r, err) = menu_seen(pid, lambda: (types and a_key_of_the_users(), bench.call("select", element_index=row(t, sel), items=[name]))[1])
        seen.append(times_seen)
        t = bench.state()
    T.check("while the user types, a <select> option is chosen without opening its menu",
            not err and 'PopUpButton "Colour" value="Blue"' in t and seen[0] > 0 and seen[1] == 0, f"{r} / {line(t, sel)} / menu seen {seen}")
    r, err = bench.click(t, sel)
    t, _ = bench.wait(lambda t: row(t, r'MenuItem "Red"') is not None, 3)
    opened = row(t, r'MenuItem "Red"') is not None
    a_key_of_the_users()
    time.sleep(0.8)
    t = bench.state()
    T.check("an open menu closes as soon as the user types",
            opened and row(t, r'MenuItem "Red"') is None and 'PopUpButton "Colour" value="Blue"' in t, f"{r} / opened {opened} / {line(t, sel)}")

    r, err = bench.click(t, r'CheckBox "Subscribe to updates"')
    t = bench.state()
    T.check("click ticks a checkbox", not err and 'CheckBox "Subscribe to updates" value="1"' in t, r)
    r, err = bench.click(t, r'RadioButton "Large"')
    t = bench.state()
    T.check("click picks a radio button (and clears the others)",
            not err and 'RadioButton "Large" value="1"' in t and 'RadioButton "Small" value="0"' in t, r)
    r, err = bench.click(t, r'Button "Submit form"')
    t, _ = bench.wait(lambda t: "form status: submitted" in t, 3)
    want = "name=Ada Lovelace comments=Line one|Line two colour=blue subscribe=true size=large"
    status = re.search(r'value="(form status: [^"]*)"', t)
    T.check("submit shows every value in the status line", not err and status and want in status.group(1),
            f"{r} / {status.group(1) if status else t[:300]}")
    log = open(os.path.join(env["BENCH"], "server.log")).read()
    T.check("submitting made no network request", "fullname=" not in log, log[-300:])


def download(bench, env):
    t, _ = goto(bench, "download.html", "download status: ready")
    r, err = bench.click(t, r'Link "Download the sample file"')
    path = os.path.join(env["DOWNLOADS"], "anycu-bench-download.txt")
    deadline = time.time() + 8
    while time.time() < deadline and not os.path.exists(path):
        time.sleep(0.1)
    got = open(path).read() if os.path.exists(path) else None
    T.check("download lands in the bench's downloads folder (not ~/Downloads)",
            not err and got == "AnyCU Chrome bench download.\n", f"{served(bench)} / {r} / files: {os.listdir(env['DOWNLOADS'])}")
    t, _ = bench.wait(lambda t: "anycu-bench-download.txt" in t, 3)
    T.check("the tree shows the finished download (download bubble)",
            "anycu-bench-download.txt" in t and "Done" in t, t[-500:])
    if row(t, r'Group\(ApplicationDialog\) "Recent Download History"') is not None:
        r, err = bench.call("press_key", key="Escape")
        t, _ = bench.wait(lambda t: "Recent Download History" not in t, 2)
        T.check("Escape closes the download bubble", not err and "Recent Download History" not in t, r)


def upload(bench, env):
    t, _ = goto(bench, "upload.html", "upload status: no file")
    before = len(front_log)
    r, err = bench.click(t, r'Button "Attachment: No file chosen"', step="(file input → Open panel)")
    # The agent's workspace stays its browser window; the panel is the sheet on it.
    # (TextField: a column view's name of a file. A Mac whose Open panels were never changed shows columns.)
    item = r'(Image|Cell|Row\(OutlineRow\)|StaticText|TextField)( value=)? ?"anycu-upload\.txt"'
    is_open = lambda t: 'Sheet desc="open"' in t
    listed = lambda t: is_open(t) and 'Button "Open"' in t and row(t, item) is not None
    t, reads = bench.wait(listed)
    T.check("clicking a file input opens the macOS Open panel, read as a system panel",
            not err and 'Sheet desc="open"' in t and "system panel" in t, r + " / " + t[-400:])
    T.check("…and the click's own result already lists the panel's controls",
            "A sheet opened on your window" in r and 'Button "Open"' in r, r[:300])
    T.check("opening the Open panel kept the user's front app", len(front_log) == before,
            f"front changed to the bench Chrome at: {front_log[before:]} (restored by the test)")
    if row(t, item) is None:
        T.check("the panel opens in the bench's upload folder (selectfile.last_directory)", False, t[t.find('Sheet desc="open"'):])
    r, err = bench.call("press_key", key="Escape")
    t, _ = bench.wait(lambda t: not is_open(t), 3)
    T.check("Escape closes the Open panel", not err and not is_open(t), r[:300])
    if is_open(t):
        # A panel left open is what every later group would read instead of its page.
        bench.click(t, r'Button "Cancel"')
        bench.wait(lambda t: not is_open(t), 3)
        return
    bench.click(t, r'Button "Attachment: No file chosen"', step="(file input → Open panel, again)")
    t, _ = bench.wait(listed)
    if row(t, item) is None:
        T.check("the Open panel lists the file when it is opened again", False, t[-600:])
        bench.click(t, r'Button "Cancel"')
        return

    # Select, then Open (what a user does). Icon view items are AXImage with AXSelected and AXOpen.
    r, err = bench.click(t, item, step="(select file)")
    t = bench.state()
    OPEN = r'Button "Open"'
    selected = not err and row(t, OPEN + r'(?! disabled)') is not None
    T.check("a single click selects the file in the Open panel (Open becomes enabled)", selected,
            f"{r[:160]} / {line(t, OPEN)}")
    if selected:
        r, err = bench.click(t, r'Button "Open"', step="(Open)")
    else:
        # Double-click opens (AXOpen) = choose the file.
        r, err = bench.click(t, item, step="(double-click file)", click_count=2)
    t, _ = bench.wait(lambda t: "upload status: chosen" in t)
    size = os.path.getsize(env["UPLOAD_FILE"])
    chosen = f"upload status: chosen anycu-upload.txt ({size} bytes)" in t
    status = re.search(r'upload status: [^"]*', t)
    T.check("file upload: the page shows the chosen file's name and size", chosen,
            f"{r} / {status.group(0) if status else t[:300]}")
    T.check("choosing the file reports success (it worked)", not (chosen and err), f"result was an error: {r!r}")
    if is_open(t):
        bench.click(t, r'Button "Cancel"')  # (or every later group reads the panel)
        return

    # The same with Return, which presses the panel's default button: judged as a click on it.
    t, _ = goto(bench, "upload.html", "upload status: no file")
    bench.click(t, r'Button "Attachment: No file chosen"', step="(file input → Open panel, for Return)")
    t, _ = bench.wait(listed)
    if row(t, item) is not None:
        bench.click(t, item, step="(select file, for Return)")
    r, err = bench.call("press_key", key="Return")
    t, _ = bench.wait(lambda t: "upload status: chosen" in t)
    T.check("Return in the Open panel presses its Open button, by name",
            not err and 'the panel\'s "Open" button' in r and "upload status: chosen anycu-upload.txt" in t, r[:300])
    if is_open(t):
        bench.click(t, r'Button "Cancel"')


def pointer():
    """Where the user's own pointer is."""
    class Point(ctypes.Structure):
        _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]
    cg = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    cg.CGEventCreate.restype, cg.CGEventCreate.argtypes = ctypes.c_void_p, [ctypes.c_void_p]
    cg.CGEventGetLocation.restype, cg.CGEventGetLocation.argtypes = Point, [ctypes.c_void_p]
    cg.CFRelease.argtypes = [ctypes.c_void_p]
    e = cg.CGEventCreate(None)
    p = cg.CGEventGetLocation(e)
    cg.CFRelease(e)
    return round(p.x), round(p.y)


def overlay(bench):
    """A click by element number through an empty cover works; a backdrop, text or a control on top still refuse."""
    t, _ = goto(bench, "overlay.html", "status: none")
    r, err = bench.click(t, r'Button "Plain cover"')
    t, _ = bench.wait(lambda t: "status: Plain cover" in t, 3)
    T.check("click by element number goes through an empty cover over the button",
            not err and "status: Plain cover" in t, f"{r[:300]} / {line(t, 'StaticText value=.status')}")
    for name in ("Cover with text", "Cover with control"):
        r, err = bench.click(t, rf'Button "{name}"')
        t = bench.state()
        T.check(f"click is still refused when the cover has {name.split(' with ')[1]} of its own",
                err and "Nothing was done" in r and f"status: {name}" not in t, r[:300])
    at = pointer()
    r, err = bench.click(t, r'Button "Shown on hover"')
    t = bench.state()
    T.check("a button that shows only under the pointer is refused, naming what is there",
            err and "Nothing was done" in r and "Project row" in r and "status: Plain cover" in t,
            f"{r[:300]} / {line(t, 'StaticText value=.status')}")
    T.check("the user's own pointer did not move for it", pointer() == at, f"{at} -> {pointer()}")
    bench.click(t, r'Button "Show backdrop"')
    t, _ = bench.wait(lambda t: row(t, r'Button "Backdrop"') is not None, 3)
    r, err = bench.click(t, r'Button "Backdrop"')
    t = bench.state()
    T.check("click is still refused when a page-wide backdrop is on top",
            err and "Nothing was done" in r and "status: Backdrop" not in t, r[:300])


def article(bench):
    """A page of 65,000 characters of prose: its long texts are cut in a read, nothing else is; the rest can be read."""
    t, _ = goto(bench, "article.html", "article status: ready")
    note(f"first read of article.html: {len(t)} characters")
    heads = [f"Section {n}: the " for n in range(1, 13)] + ["Write to the editors"]
    links = [f"Source {s}.{p}.{n}" for s in range(1, 13) for p in range(1, 5) for n in (1, 2)]
    missing = ([h for h in heads if row(t, f'Heading "{h}') is None]
               + [n for n in links if row(t, f'Link "{re.escape(n)}"') is None]
               + [f for f in ('TextField "Your name"', 'TextArea "Correction"', 'CheckBox "Reply by mail"',
                              'Button "Send correction"') if row(t, f) is None])
    T.check("a long page's read has every heading, link and field", not missing, f"missing: {missing[:8]}")
    T.check("its long texts are cut and counted, and the last line says how to read the rest",
            len(t) < 29_000 and len(re.findall(r"… \+[\d,]+ characters\"", t)) > 150
            and t.count("long texts are cut") == 1
            and "find(text=" in t.rstrip().split("\n")[-1], f"{len(t)} characters, ends {t[-300:]}")
    said = "The heron keeper of Marrow Lane signed the last page in green ink."
    T.check("(that sentence is in a cut text)", said not in t, "it is in the read")
    r, err = bench.call("find", text="heron keeper of marrow lane")
    T.check("find sees all of a cut text and shows the passage", not err and said in r and len(r) < 1500, r[:900])
    found = row(r, "StaticText")
    T.check("a cut text keeps its element number", found is not None
            and re.search(rf"^\s*\[{found}\] StaticText value=", t, re.M) is not None, f"{found}")
    r, err = bench.call("wait_for", text="heron keeper of Marrow Lane", timeout=3)
    T.check("wait_for sees it too", not err and said in r, r[:600])
    r, err = bench.call("scroll", direction="down", collect=True)
    T.check("scroll(collect=true) returns the whole text", not err and said in r and len(r) > 55_000,
            f"{len(r)} characters: {r[:200]}")


def hold(bench):
    """click(duration) holds the button down: a "hold 1 s to confirm" button confirms; a plain click is too short."""
    t, _ = goto(bench, "hold.html", "status: none")
    bench.click(t, r'Button "Hold 1 s to confirm"')
    t, _ = bench.wait(lambda t: "status: too short" in t, 3)
    T.check("a plain click on a hold-to-confirm button is too short", "status: too short" in t,
            line(t, 'StaticText value=.status'))
    r, err = bench.click(t, r'Button "Hold 1 s to confirm"', duration=1.3)
    t, _ = bench.wait(lambda t: "status: confirmed" in t, 4)
    T.check("click(duration=1.3) holds the button long enough to confirm",
            not err and "status: confirmed" in t and "holding the button down" in r,
            f"{r[:300]} / {line(t, 'StaticText value=.status')}")


def signin(bench, log):
    """Sign-ins are handed to the user (the test's auto-approve lets the agent's action continue, or says Done)."""
    handed = lambda: open(log).read().count("needs you to sign in |")
    n = handed()
    t, _ = goto(bench, "signin.html", "signin status: waiting")
    T.check("a hidden password field is no sign-in page", "asks for a sign-in" not in t, t[-400:])
    r, err = bench.click(t, r'Button "Next"')
    t, _ = bench.wait(lambda t: "password asked" in t, 3)
    T.check("Next on the page before the password asks nothing", not err and handed() == n, r[:300])
    T.check("a window with a password field says whose step it is", "This page asks for a sign-in" in t, t[-400:])
    r, err = bench.call("type_text", element_index=row(t, r'TextField.*"Your password"'), text="hunter2")
    T.check("the password is the user's to type", not err and handed() == n + 1 and "says they are done" in r
            and "was not sent" in r, r[:400])
    r, err = bench.click(t, r'Button "Sign in with Google"')
    T.check("signing in with another account asks, and goes ahead when let", not err and handed() == n + 2, r[:300])
    r, err = bench.call("wait_for", user="Solve the CAPTCHA")
    T.check("wait_for(user=) returns when the user is done", not err and "says they are done" in r, r[:300])


def paying(bench, log):
    """Return in a field of a page with a control that pays asks as paying; in a search field it doesn't."""
    asked = lambda: re.findall(r"^\[approval\] (.*)$", open(log).read(), re.M)
    card = r"Press Return on \S+, on a page with “{}” \|"

    def ret(page, field, text):
        t, _ = goto(bench, page, "checkout status: ready")
        bench.call("type_text", element_index=row(t, field), text=text)
        n, t0 = len(asked()), time.perf_counter()
        r, err = bench.call("press_key", step=f"(Return on {page})", key="Return")
        note(f"Return on {page}: {(time.perf_counter() - t0) * 1000:.0f} ms")
        t, _ = bench.wait(lambda t: " by " in t, 3)
        return asked()[n:], t, r

    new, t, r = ret("checkout.html", r'TextField.*"Card holder"', "Ada")
    T.check("Return in a field of a checkout form asks as paying, naming the button",
            len(new) == 1 and bool(re.match(card.format("Place order"), new[0])) and "order by Place order" in t, f"{new} / {r[:300]}")
    new, t, r = ret("checkout.html?shop", r'TextField.*"Search products"', "ada")
    T.check("Return in the search field of a shop page asks nothing", not new and "shop by Go" in t, f"{new} / {r[:300]}")
    new, t, r = ret("checkout.html?plain", r'TextField.*"Nickname"', "Ada")
    T.check("Return in a form of a page where nothing pays but the footer's newsletter asks nothing", not new and "plain by Apply" in t, f"{new} / {r[:300]}")
    new, t, r = ret("checkout.html?outside", r'TextField.*"Street"', "Main Street")
    T.check("Return in a named form whose button stands outside it asks as paying",
            len(new) == 1 and bool(re.match(card.format("Pay now"), new[0])) and "outside by Pay now" in t, f"{new} / {r[:300]}")
    t, _ = goto(bench, "checkout.html", "checkout status: ready")
    n = len(asked())
    r, err = bench.call("type_text", element_index=row(t, r'TextField.*"Card holder"'), text="Ada\n")
    T.check("typed text that ends in a line break asks the same", [bool(re.match(card.format("Place order"), a)) for a in asked()[n:]] == [True],
            f"{asked()[n:]} / {r[:300]}")


def images(bench):
    return [c for c in bench.mcp.last["content"] if c["type"] == "image"]


def pixels(image, name):
    """An agent's picture (an MCP image) as (width, height, at(x, y) -> (r, g, b)). Saved in a folder named in a note."""
    global shots
    shots = shots or tempfile.mkdtemp(prefix="us-covers-")
    jpg, bmp = os.path.join(shots, name + ".jpg"), os.path.join(shots, name + ".bmp")
    with open(jpg, "wb") as f:
        f.write(base64.b64decode(image["data"]))
    note(f"picture to look at: {jpg}")
    subprocess.run(["sips", "-s", "format", "bmp", jpg, "--out", bmp], check=True, capture_output=True)
    with open(bmp, "rb") as f:
        b = f.read()
    os.remove(bmp)
    start, (w, h), bits = struct.unpack_from("<I", b, 10)[0], struct.unpack_from("<ii", b, 18), struct.unpack_from("<H", b, 28)[0]
    assert bits in (24, 32), f"{bits} bits a pixel"
    stride = (w * bits + 31) // 32 * 4

    def at(x, y):
        # Rows go from the bottom up, unless the height is negative. Blue comes first.
        i = start + (y if h < 0 else h - 1 - y) * stride + x * bits // 8
        return b[i + 2], b[i + 1], b[i]
    return w, abs(h), at


def greys(picture, top):
    """The solid blocks of the cover's flat grey (`capture::encode_covered`) in a picture (`pixels`) from row `top` down,
    as [(x, y, width, height)] in its pixels, each within 4 of the truth. Text and thin borders are too small to be one."""
    w, h, at = picture
    n = 4
    flat = {(i, j) for j in range(top // n, h // n) for i in range(w // n)
            if all(abs(c - 128) <= 14 for x in (0, 2) for y in (0, 2) for c in at(i * n + x, j * n + y))}
    boxes = []
    while flat:
        todo, block = [flat.pop()], []
        while todo:
            i, j = todo.pop()
            block.append((i, j))
            near = {(i + 1, j), (i - 1, j), (i, j + 1), (i, j - 1)} & flat
            flat -= near
            todo += near
        xs, ys = zip(*block)
        box = (min(xs) * n, min(ys) * n, (max(xs) - min(xs) + 1) * n, (max(ys) - min(ys) + 1) * n)
        # A block, not a line or a frame around something else.
        if min(box[2:]) >= 12 and len(block) * n * n >= 0.5 * box[2] * box[3]:
            boxes.append(box)
    return sorted(boxes)


def field_at(tree, width, window):
    """From the `places:` line of index.html?places, for a picture this wide: (the row the page begins at, the
    password field's [x, y, width, height]). `window`: the picture is of the whole browser window, not of the page's view."""
    n = [int(v) for v in re.search(r"places: ([-\d ]+)", tree).group(1).split()]
    (x, y, fw, fh), (iw, ih, ow, oh) = n[:4], n[8:]
    # The browser's bars are above the page; any border is the same on both sides.
    dx, dy, scale = ((ow - iw) / 2, oh - ih, width / ow) if window else (0, 0, width / iw)
    return int(dy * scale), [round(v * scale) for v in (x + dx, y + dy, fw, fh)]


def same_box(a, b):
    return all(abs(p - q) <= 8 for p, q in zip(a, b))


def cover(tree, images, name, window):
    """Whether the grey cover sits on the password field of index.html?places in an agent's picture, and nowhere else
    on the page (`window`: see `field_at`). Returns (ok, what was seen)."""
    if "places: " not in tree or len(images) != 1:
        return False, f"{len(images)} pictures; {tree[-300:]}"
    picture = pixels(images[0], name)
    top, field = field_at(tree, picture[0], window)
    boxes = greys(picture, top)
    return len(boxes) == 1 and same_box(boxes[0], field), f"grey blocks at {boxes}, the field at {field}; picture {picture[0]}x{picture[1]}"


def covers(bench):
    """The password field is covered in the picture an agent gets, also when the page shows it in clear."""
    t, _ = goto(bench, "index.html?places", "places: ")
    r, err = bench.call("type_text", element_index=row(t, r'TextField.*"Name"'), text="Ada Lovelace")
    t, _ = bench.wait(lambda t: "typed: Ada Lovelace" in t, 3)
    T.check("text goes into the field beside the password", not err and "typed: Ada Lovelace" in t, r[:300])
    look = lambda name: cover(t, images(bench), name, True)
    ok, seen = look("accessibility-hidden")
    T.check("the picture has the password field covered, and nothing else", ok, seen)
    r, err = bench.click(t, r'Button "Reveal"')
    t, _ = bench.wait(lambda t: "revealed" in t, 3)
    ok, seen = look("accessibility-in-clear")
    T.check("…also when the page shows the password in clear", not err and "revealed" in t and ok,
            f"{r[:200]} / {seen} / the page's last mouse events: {re.findall(r'/places-(\S+)', open(os.path.join(bench.dir, 'server.log')).read())[-6:]}")
    T.check("…and its text is in no row", "hunter2" not in t and "hunter2" not in r, t[-600:])
    r, err = bench.click(t, r'Button "Remove"')
    t, _ = bench.wait(lambda t: "removed" in t, 3)
    pic = pixels(images(bench)[0], "accessibility-removed")
    boxes = greys(pic, field_at(t, pic[0], True)[0])
    T.check("a field the page took away is not covered afterwards", not err and "removed" in t and not boxes, f"{r[:200]} / {boxes}")


def covers_left(bench):
    """A page the window no longer shows gets no cover, and its password field has one again when it is back."""
    t, _ = goto(bench, "index.html?places", "places: ")
    width = pixels(images(bench)[0], "left-start")[0]
    top, field = field_at(t, width, True)

    def boxes(name):
        got = images(bench)
        return greys(pixels(got[0], name), top) if len(got) == 1 else f"{len(got)} pictures"

    def is_field(found, fw, fh):
        """One cover, as large as the field (in points; the window is 1100 wide)."""
        return len(found) == 1 and same_box(found[0][2:], (fw * width / 1100, fh * width / 1100))

    def ask_password():
        t, _ = goto(bench, "signin.html", "signin status: waiting")
        bench.click(t, r'Button "Next"')
        t, _ = bench.wait(lambda t: "password asked" in t, 3)
        return t

    ask_password()
    before = boxes("signin")
    T.check("the sign-in page's password field is covered, and nothing else", is_field(before, 336, 38), str(before))
    t, _ = goto(bench, "page2.html", "page two status: loaded")
    found = boxes("signin-left")
    T.check("the page after a sign-in page has no cover", "page two status: loaded" in t and not found, str(found))
    bench.click(t, r'Button "Back"')
    t, _ = bench.wait(lambda t: "password asked" in t)
    found = boxes("signin-back")
    T.check("Back: the sign-in page's field is covered again", "password asked" in t and found == before, f"{before} -> {found}; {t[-300:]}")

    t, _ = goto(bench, "index.html?places", "places: ")
    ok, seen = cover(t, images(bench), "places-after-signin", True)
    T.check("a page with a password field after a sign-in page has the one cover", ok, seen)
    bench.click(t, r'Button "Reveal"')
    bench.wait(lambda t: "revealed" in t, 3)
    t, _ = goto(bench, "page2.html", "page two status: loaded")
    found = boxes("revealed-left")
    T.check("the page after one that showed its password in clear has no cover", "page two status: loaded" in t and not found, str(found))
    bench.click(t, r'Button "Back"')
    t, _ = bench.wait(lambda t: "places: " in t)
    ok, seen = cover(t, images(bench), "revealed-back", True)
    T.check("Back: a password the page still shows in clear is covered, and in no row", "revealed" in t and ok and "hunter2" not in t,
            f"{seen} / {t[-300:]}")

    # Chrome keeps the old page's picture up while the next one is not drawn yet: the field in it stays covered.
    def leave(name, arrive, kept):
        """From the page `arrive` shows (it gives its field's place) to one that takes 3 s to draw, three times at most.
        A page Chrome keeps still tells where its field is, so a picture with the cover has to go out, not just none."""
        for attempt in range(3):
            at = arrive()
            bench.call("type_text", element_index=row(bench.last, OMNI), text=bench.url + "busy.html")
            t0 = time.time()
            r, _ = bench.call("press_key", key="Return")
            held, withheld, bare = [], [], []
            while time.time() - t0 < 8:
                t = bench.state()
                took = f"{time.time() - t0:.1f} s"
                if "couldn't tell where everything it covers is" in t:
                    withheld.append(took)
                for image in images(bench):
                    pic = pixels(image, f"{name}-{attempt}-{len(held)}")
                    r, g, b = pic[2](at[0] + at[2] // 2, at[1] + at[3] // 2)
                    if g > 120 and r < 60 and b < 60:  # the next page's green
                        t0 = 0
                        break
                    held.append(took)
                    # (Fields of pages from before may be covered too: which old page still shows can't be told.)
                    found = greys(pic, top)
                    bare += [] if any(same_box(f, at) for f in found) else [found]
            note(f"{name}: the next page's picture after {took}; the old page's at {held}, none sent at {withheld}")
            if held or withheld and not kept:
                break
        what = f"{name}: while the next page isn't drawn, the password still on screen is covered"
        if held or withheld and not kept:
            T.check(what, not bare, str(bare))
        elif withheld:
            T.check(what, False, f"every picture was held back, in three tries, though Chrome keeps this page: {withheld}")
        else:
            T.check(what, False, "the bench failed, not the covers: no picture could be taken while the old page showed, in three tries")
        t, _ = bench.wait(lambda t: "busy status: ready" in t)
        found = boxes(f"{name}-over")
        T.check("…and once it is, nothing is", "busy status: ready" in t and not found, str(found))

    def revealed():
        t, _ = goto(bench, "index.html?places", "places: ")
        bench.click(t, r'Button "Reveal"')
        bench.last, _ = bench.wait(lambda t: "revealed" in t, 3)
        return field

    def destroyed():
        t, _ = goto(bench, "signin.html?401", "signin status: waiting")
        bench.click(t, r'Button "Next"')
        bench.last, _ = bench.wait(lambda t: "password asked" in t, 3)
        found = boxes("destroyed-start")
        T.check("a page the browser won't keep has its password field covered", is_field(found, 336, 38), str(found))
        return found[0]

    leave("a page kept for Back", revealed, True)
    leave("a page not kept", destroyed, False)

    # Two tabs of the window: the sign-in page in the one that doesn't show.
    t, _ = goto(bench, "links.html", "links status: ready")
    bench.click(t, r'Link "Open the new tab page"')
    bench.wait(lambda t: "new tab status: opened" in t)
    ask_password()
    before = boxes("tab-signin")
    t = bench.state()
    bench.click(t, r'RadioButton\(TabButton\) "Bench Links')
    t, _ = bench.wait(lambda t: 'WebArea "Bench Links"' in t)
    found = boxes("tab-other")
    T.check("a sign-in page in a tab that isn't showing has no cover", 'WebArea "Bench Links"' in t and is_field(before, 336, 38) and not found,
            f"{before} -> {found}")
    bench.click(t, r'RadioButton\(TabButton\) "Bench Sign-in')
    t, _ = bench.wait(lambda t: "password asked" in t)
    found = boxes("tab-back")
    T.check("…and has it when its tab shows again", "password asked" in t and found == before, f"{before} -> {found}")

    t, _ = goto(bench, "frames.html", "framed status: ready")
    found = boxes("frame")
    T.check("a password field inside a frame is covered, and nothing else", "framed status: ready" in t and is_field(found, 175, 25), str(found))


def requests(bench, page):
    """How often the bench's server was asked for `page` (path and query)."""
    return open(os.path.join(bench.dir, "server.log")).read().count(f'"GET /{page} ')


def served(bench):
    """The last addresses the bench's server was asked for, for a failed check."""
    return re.findall(r'"GET (\S+) \S+" (\d+)', open(os.path.join(bench.dir, "server.log")).read())[-5:]


def completed(bench):
    """Return opens the address the agent gave, not the one the address bar completed it to."""
    for _ in range(2):  # visited: the bar completes "…/do" to "…/download.html" from now on
        goto(bench, "links.html", "links status: ready")
        goto(bench, "download.html", "download status: ready")
    goto(bench, "links.html", "links status: ready")
    seen = 0
    for tool, page, args in (("set_value", "do", {"value": bench.url + "do"}),
                             ("type_text", "dow", {"text": bench.url + "dow"}),
                             ("type_text", "down", {"text": bench.url + "down\n"})):
        n, wrong = requests(bench, page), requests(bench, "download.html")
        t = bench.state()
        r, err = bench.call(tool, element_index=row(t, OMNI), **args)
        seen += "/download.html" in r
        r2, err2 = ("(sent with the text)", False) if "\n" in args.get("text", "") else bench.call("press_key", key="Return")
        time.sleep(0.6)
        T.check(f"{tool} of …/{page} in the address bar + Return opens that address, not a completed one",
                not (err or err2) and requests(bench, page) == n + 1 and requests(bench, "download.html") == wrong,
                f"{served(bench)} / {r[:250]} / {r2[:250]}")
        goto(bench, "links.html", "links status: ready")
    T.check("…and the bar did complete at least one of them (else this tests nothing)", seen > 0)


@contextlib.contextmanager
def slow_server(seconds):
    """The address of a page that is answered after `seconds`."""
    class Slow(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            time.sleep(seconds)
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<title>Slow page</title><p>slow status: ready</p>")

        def log_message(self, *args):
            pass
    class Server(http.server.ThreadingHTTPServer):
        # No lookup of a name for the address, as in scripts/chrome-fixture.sh (macOS's local-network alert).
        def server_bind(self):
            socketserver.TCPServer.server_bind(self)
            self.server_name, self.server_port = self.server_address[:2]
    server = Server(("127.0.0.1", 0), Slow)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{server.server_port}/"
    finally:
        server.shutdown()


def two_windows(bench):
    """The browser's focused window is
    another one than the agent's. Every call goes to the agent's, and the other window is untouched."""
    goto(bench, "big.html", "big status: ready")
    user = bench.mcp.meta()["window"]["id"]
    before = bench.call("find", text="Paragraph 1.")[0].split("\n")[1:]
    r, err = bench.call("open_window", url=bench.url + "big.html?agent", additional=True)
    mine = int(re.search(r"window id (\d+)", r).group(1))
    loads = requests(bench, "big.html"), requests(bench, "big.html?agent")
    where = lambda: bench.mcp.meta().get("window", {}).get("id")
    front = subprocess.run([os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "wins", bench.app],
                           capture_output=True, text=True).stdout
    T.check("another window of the browser is its focused one, not the agent's",
            not err and mine != user and f"focused window Some({user})" in front, front[:300])
    t = bench.state()
    T.check("get_app_state with no window gives the agent's window, and its page",
            where() == mine and f"(window id {mine})" in t and "big status: ready" in t, t[:300])
    field = row(t, r'TextField.*"Search the page"')
    calls = [("wait_for", {"text": "big status: ready", "timeout": 3}),
             ("type_text", {"element_index": field, "text": "ada"}),
             ("press_key", {"key": "Return"}),
             ("find", {"text": "Paragraph", "limit": 3}),
             ("scroll", {"direction": "down", "x": 300, "y": 500}),
             ("click", {"element_index": row(t, r'Button "Reload"')})]
    for tool, args in calls:
        r, err = bench.call(tool, **args)
        T.check(f"{tool} (no window given) goes to the agent's window and names it", not err and where() == mine,
                f"{bench.mcp.meta()} / {r[:300]}")
    bench.wait(lambda t: "big status: ready" in t)
    T.check("…Reload reloaded the agent's page only",
            (requests(bench, "big.html"), requests(bench, "big.html?agent")) == (loads[0], loads[1] + 1), str(loads))
    # A server that takes its time: the tab shows the browser's own page until it answers.
    with slow_server(2) as url:
        r, err = bench.call("open_window", url=url)
    T.check("open_window waits for a slow page: its result shows that page, not the new tab's",
            not err and where() == mine and 'WebArea "Slow page"' in r, r[:600])
    # Opened from the agent's window: into a new tab there, with a completed address to resist.
    n = requests(bench, "do")
    r, err = bench.call("open_window", url=bench.url + "do")
    T.check("open_window into a new tab opens the address given, not a completed one",
            not err and where() == mine and requests(bench, "do") == n + 1, r[:400])
    # A page with no content for Accessibility: its renderer is gone (ended, not crashed: no crash report).
    # (Only once the page shows: before that chrome://kill ends the new-tab page's process, and the page still loads.)
    t, _ = bench.wait(lambda t: 'WebArea "Error response"' in t)
    filled, _ = bench.call("set_value", element_index=row(t, OMNI), value="chrome://kill")
    sent, _ = bench.call("press_key", key="Return")
    time.sleep(1)
    t = bench.state()
    r, err = bench.call("find", text="Provider")
    r2, err2 = bench.call("wait_for", text="Provider", timeout=1)
    T.check("a page that can't be read: get_app_state, find and wait_for say so, never an empty page",
            "WebArea" not in t and all("can't be read right now" in x for x in (t, r, r2)) and err2,
            f"set_value: {filled[:400]} / Return: {sent[:400]} / {t[-600:]} / {r} / {r2}")
    r, err = bench.call("click", element_index=row(t, r"Button\(CloseButton\)"))
    T.check("an index of the agent's window still works after a wait_for (its close button)",
            not err and "closed" in r, r[:300])
    r, err = bench.call("get_app_state", window=str(user), full=True)
    after = bench.call("find", text="Paragraph 1.")[0].split("\n")[1:]
    T.check("the other window didn't scroll, change or reload",
            "big status: ready" in r and after == before and requests(bench, "big.html") == loads[0],
            f"{r[:300]} / {before[:2]} -> {after[:2]}")


def big(bench, log):
    """On a page of about 40,000 elements a search is no sign-in, even with a sign-in box at its very end; that box is."""
    asked = lambda: re.findall(r"^\[approval\] (.*)$", open(log).read(), re.M)
    n = len(asked())

    def searched(since):
        """(elements, ms) of each search for a password field traced after byte `since` of the log."""
        with open(log, "rb") as f:
            f.seek(since)
            new = f.read().decode(errors="replace")
        return [(int(e), float(ms)) for e, ms in
                re.findall(r"^\[trace\] password search of (\d+) elements: ([\d.]+) ms", new, re.M)]

    def settles(since):
        """ms of each wait for an action's effect traced after byte `since` of the log."""
        with open(log, "rb") as f:
            f.seek(since)
            new = f.read().decode(errors="replace")
        return [float(ms) for ms in re.findall(r"^\[trace\] settle: ([\d.]+) ms", new, re.M)]

    def search(t, page):
        bench.call("type_text", element_index=row(t, r'TextField.*"Search the page"'), text="ada")
        since, t0 = os.path.getsize(log), time.perf_counter()
        r, err = bench.call("press_key", step="(Return in the search field)", key="Return")
        ms = (time.perf_counter() - t0) * 1000
        settled = settles(since)[-1]
        note(f"Return in the search field of {page}: {ms:.0f} ms, of which waiting for its effect {settled:.0f} ms")
        # (1.5 times at most on a slow Mac: a wait that never saw the page change ends after 1,200 ms.)
        T.check("…and is over once the page's content has changed and held still", True, speed=(settled, 700, "ms", 1.5))
        T.check(f"Return in the search field of {page} asks nothing", not err and len(asked()) == n,
                f"{r[:300]} / {asked()[n:]}")
        looks = searched(since)
        T.check("…and looks for a password field in at most 3,000 elements and 300 ms",
                bool(looks) and all(e <= 3000 for e, _ in looks), str(looks),
                speed=(max((ms for _, ms in looks), default=0), 300, "ms"))
        t, _ = bench.wait(lambda t: "big status: searched ada" in t, 3)
        T.check("…and the search went out", "big status: searched ada" in t, r[:300])

    t, _ = goto(bench, "big.html", "big status: ready")
    search(t, "a large page")
    # The page says "searching" at once and goes to another page 350 ms later: the load is still waited for.
    t, _ = goto(bench, "big.html?go=1", "big status: ready")
    bench.call("type_text", element_index=row(t, r'TextField.*"Search the page"'), text="ada")
    since = os.path.getsize(log)
    r, err = bench.call("press_key", step="(Return, page changes then navigates)", key="Return")
    note(f"Return that changes the page, then navigates: waited {settles(since)[-1]:.0f} ms")
    T.check("Return that navigates a moment after the page changed: the new page is waited for",
            not err and 'title is now "Bench Page Two' in r and "page two status: loaded" in r, r[:3000])
    t, _ = goto(bench, "big.html?login=1", "big status: sign-in ready")
    search(t, "a large page with a sign-in box at its end")

    # The sign-in box is past every reading limit, so its button is clicked where the picture shows it.
    shot = [c for c in bench.mcp.last["content"] if c["type"] == "image"]
    if not shot:
        T.check("the large page comes with a picture", False, t[-300:])
        return
    with tempfile.NamedTemporaryFile(suffix=".jpg") as f:
        f.write(base64.b64decode(shot[0]["data"]))
        f.flush()
        out = subprocess.run(["sips", "-g", "pixelWidth", "-g", "pixelHeight", f.name], capture_output=True, text=True).stdout
    w, h = (int(re.search(rf"pixel{d}: (\d+)", out).group(1)) for d in ("Width", "Height"))
    n, since = len(asked()), os.path.getsize(log)
    r, err = bench.call("click", step="(Sign in, by x,y)", x=round(w * 0.75), y=round(h * 0.4))
    new = asked()[n:]
    T.check("Sign in at the end of a large page asks as a sign-in",
            not err and len(new) == 1 and "needs you to sign in |" in new[0], f"{r[:300]} / {new}")
    looks = searched(since)
    T.check("…and finds the password field among the form's own parts (under 100 elements)",
            bool(looks) and all(e < 100 for e, _ in looks), str(looks))
    t, _ = bench.wait(lambda t: "big status: sign-in submitted" in t, 3)
    T.check("…and goes ahead when let", "big status: sign-in submitted" in t, r[:300])


def dev_command(log, cmd):
    """Runs a command of the dev build's test hook (`apply_test_env`)."""
    d = os.path.dirname(log)
    with open(os.path.join(d, "dev-command.tmp"), "w") as f:
        json.dump(cmd, f)
    os.rename(os.path.join(d, "dev-command.tmp"), os.path.join(d, "dev-command.json"))
    out, end = os.path.join(d, "dev-command.out"), time.time() + 5
    while not os.path.exists(out) and time.time() < end:
        time.sleep(0.05)
    os.remove(out)


def blocked_frame(bench, log):
    """A frame of a blocked site in an allowed page is neither read nor used; the page around it is."""
    t, _ = goto(bench, "index.html?places", "places: ")
    width = pixels(images(bench)[0], "blocked-start")[0]
    top, scale = field_at(t, width, True)[0], width / 1100
    t, _ = goto(bench, "frames.html?host=blocked.localhost", "framed status: ready")
    button = row(t, r'Button "Frame button"')
    around = row(t, r'[^\n]*"other site frame"')
    T.check("a frame of another site is read while nothing is blocked", button is not None, t[-600:])
    # The covers' sizes, in points: a cover is 2 larger than what it covers on each side.
    look = lambda name: greys(pixels(images(bench)[0], name), top) if images(bench) else "no picture"
    is_one = lambda found, w, h: len(found) == 1 and same_box(found[0][2:], (w * scale, h * scale))
    boxes = look("frame-allowed")
    T.check("…and shown in the picture, with only its password field covered", is_one(boxes, 175, 25), str(boxes))
    dev_command(log, {"cmd": "block_site"})
    refused = "blocked.localhost is blocked in AnyCU"
    r, err = bench.call("click", step="(an element in the blocked frame)", element_index=button)
    T.check("an element in it known from before is refused", err and refused in r and "Nothing was done" in r, r[:300])
    t = bench.state()
    held = re.findall(r"Frame \(not read: its site is blocked in AnyCU\)", t)
    T.check("once its site is blocked, one row stands for the frame", len(held) == 1 and "Frame button" not in t and "framed status" not in t,
            t[-900:])
    T.check("…and the page around it is read as before", "frames status: ready" in t and row(t, r'Button "Page button"') is not None, t[-900:])
    # (The frame of the page's own site below it stays in view: one cover, not two.)
    boxes = look("blocked-frame")
    T.check("…and the whole frame is covered in the picture, and nothing else", is_one(boxes, 424, 204), str(boxes))
    r, err = bench.call("find", text="Frame button")
    T.check("find doesn't find what is in it", r.startswith("0 match"), r[:300])
    r, err = bench.call("click", step="(the element around the blocked frame)", element_index=around or 0)
    T.check("…and the element around it, whose middle lies in it", around is not None and err and refused in r, f"{around}: {r[:300]}")
    r, err = bench.call("click", step="(x,y in the blocked frame)", x=round(60 * scale), y=round(top + 240 * scale))
    T.check("…and so is a click by x,y in it", err and refused in r and "Nothing was done" in r, r[:300])
    r, err = bench.click(t, r'Button "Page button"')
    t, _ = bench.wait(lambda t: "frames status: page button" in t, 3)
    T.check("the page's own button works", not err and "frames status: page button" in t and "Frame button" not in r, r[:300])
    r, err = bench.click(t, r'Button "Focus the other frame"')
    T.check("an action that moves the focus into it reads nothing there", "Frame button" not in r and "framed status" not in r, r[:300])
    r, err = bench.call("press_key", step="(focus in the blocked frame)", key="a")
    T.check("a key while the focus is in it is refused", err and refused in r, r[:300])
    # Loaded again: the frame is a new one, first met while the site is blocked.
    goto(bench, "page2.html", "page two status: loaded")
    t, _ = goto(bench, "frames.html?host=blocked.localhost", "frames status: ready")
    t, _ = bench.wait(lambda t: "Frame (not read" in t, 5)
    bench.state()
    found = look("blocked-first")
    T.check("a frame blocked before it loads is covered whole too",
            "Frame (not read" in t and "framed status" not in t and is_one(found, 424, 204), f"{found} / {t[-600:]}")


def answers_in_chat(bench, log):
    """A question also goes to the agent's chat, whose answer counts; one about paying only by opt-in, a sign-in never."""
    sig = subprocess.run(["codesign", "-dv", T.BRIDGE], capture_output=True, text=True).stderr
    if "Signature=adhoc" in sig:
        skip("answers in chat", "a build signed ad hoc can't recognise its own bridge")
        return
    mcp = MCP(T.BRIDGE, client="chat-test", env={"ANYCU_SOCKET": os.path.join(os.path.dirname(log), "engine.sock")}, elicit="accept")
    chat = Bench(mcp, int(bench.app.split(":")[1]), bench.user_front)
    try:
        mcp.call("list_apps")  # (Now AnyCU knows the agent.)
        dev_command(log, {"cmd": "answers_in_chat"})
        # The card on the Mac is answered after 4 s: the chat is first.
        dev_command(log, {"cmd": "slow_answers"})
        chat.call("open_window", url=bench.url + "moves.html", additional=True)
        t, _ = chat.wait(lambda t: "moves status: ready" in t)
        mcp.asked.clear()
        r, err = chat.click(t, r'Button "Send message"')
        t, _ = chat.wait(lambda t: "moves status: sent" in t, 3)
        T.check("a question goes to the agent's chat too, and its yes lets the click go ahead",
                not err and len(mcp.asked) == 1 and "Send message" in mcp.asked[0] and "moves status: sent" in t, f"{mcp.asked} / {r[:300]}")
        rows = [json.loads(l) for f in glob.glob(os.path.join(os.path.dirname(log), "activity", "*.jsonl")) for l in open(f)]
        said = [e["decision"] for e in rows if "Send message" in e.get("summary", "") and e["decision"].startswith("approved")]
        T.check("…and Activity says where it was answered", said[-1:] == ["approved once, in the agent's chat"], str(said))
        mcp.asked.clear()
        cards = open(log).read().count("[approval] ")
        r, err = chat.click(t, r'Button "Buy now"')
        T.check("a question about paying is asked on the Mac only",
                not mcp.asked and open(log).read().count("[approval] ") == cards + 1, f"{mcp.asked} / {r[:300]}")
        dev_command(log, {"cmd": "answers_in_chat", "all": True})
        chat.call("open_window", url=bench.url + "moves.html", additional=True)
        t, _ = chat.wait(lambda t: "moves status: ready" in t)
        mcp.asked.clear()
        r, err = chat.click(t, r'Button "Buy now"')
        t, _ = chat.wait(lambda t: "moves status: bought" in t, 3)
        T.check("for an agent the user opted in, a question about paying goes to its chat too, and its yes lets the click go ahead",
                not err and len(mcp.asked) == 1 and "Buy now" in mcp.asked[0] and "moves status: bought" in t, f"{mcp.asked} / {r[:300]}")
        chat.call("open_window", url=bench.url + "signin.html", additional=True)
        t, _ = chat.wait(lambda t: "signin status: waiting" in t)
        chat.click(t, r'Button "Next"')
        t, _ = chat.wait(lambda t: "password asked" in t, 3)
        mcp.asked.clear()
        handed = open(log).read().count("needs you to sign in |")
        r, err = chat.click(t, r'Button "Sign in with Google"')
        T.check("…and a sign-in is still asked on the Mac only",
                not mcp.asked and open(log).read().count("needs you to sign in |") == handed + 1, f"{mcp.asked} / {r[:300]}")
    finally:
        dev_command(log, {"cmd": "quick_answers"})
        mcp.close()


def page_moved(bench, log):
    """A page that moves to a blocked site while the user looks at the approval card gets no input. (Last: it stays there.)"""
    dev_command(log, {"cmd": "block_site"})
    t, _ = goto(bench, "moves.html", "moves status: ready")
    asked = lambda: open(log).read().count("[approval] ")
    pressed = lambda: sum(requests(bench, f"input-{what}") for what in ("pressed", "bought", "sent"))

    gone = lambda: len(re.findall(r'"GET /moves\.html\?left=', open(os.path.join(bench.dir, "server.log")).read()))

    def moves(t, button):
        """Clicks `button`, which asks, while the page moves. Returns (whether it was refused with nothing pressed, the result, what was seen)."""
        bench.click(t, f'Button "{button}"')
        time.sleep(0.5)
        n, inputs, loads = asked(), pressed(), gone()
        T.check(f"the server hears of a press on {button} (what the next check counts)", inputs > 0, str(served(bench)))
        dev_command(log, {"cmd": "slow_answers"})
        bench.click(t, r'Button "Leave soon"')
        r, err = bench.click(t, f'Button "{button}"')
        dev_command(log, {"cmd": "quick_answers"})
        time.sleep(0.5)
        new, moved, went = asked() - n, gone() - loads, pressed() - inputs
        return err and (new, moved, went) == (1, 1, 0), r, f"{new} asked, {moved} moved, {went} inputs; {r[:400]}"

    ok, r, seen = moves(t, "Send message")
    T.check("a page that moved to a blocked site while a question about sending waited gets no input", ok, seen)
    # (This card names no website: the pages are judged again right before the input, `web::pages_still_ok`.)
    T.check("…and the refusal says the page changed, not where it went",
            "The page in this window changed since it was checked, to one you may not use as it is. Nothing was done." in r
            and "blocked" not in r.lower(), r[:400])
    bench.call("open_window", url=bench.url + "moves.html", additional=True)
    t, _ = bench.wait(lambda t: "moves status: ready" in t)
    ok, r, seen = moves(t, "Buy now")
    T.check("a page that moved to a blocked site while a question about paying waited gets no input", ok, seen)
    # (The payment card named the website, so its own check is the one that refuses.)
    T.check("…and the refusal says to look again, not where the page went",
            "The page is no longer on 127.0.0.1, which the user was asked about. Nothing was done. Look at it again first." in r
            and "blocked" not in r.lower(), r[:400])


def summary(bench):
    def stats(v):
        v = sorted(v)
        p95 = v[min(len(v) - 1, int(round(0.95 * (len(v) - 1))))]
        return f"median {statistics.median(v):.0f} ms · p95 {p95:.0f} ms · n={len(v)}"
    print("\nTiming (wall time per MCP call, bridge included)")
    if bench.cold_ms is not None:
        print(f"  get_app_state cold (first read, Chrome builds its web tree): {bench.cold_ms:.0f} ms")
    for k in ("get_app_state", "get_app_state (Open panel)"):
        if times.get(k):
            print(f"  {k} full=true: {stats(times[k])}")
    acts = [ms for tool, v in times.items() if not tool.startswith("get_app_state") for ms in v]
    if acts:
        print(f"  actions (all): {stats(acts)}")
    for tool, v in sorted(times.items()):
        if not tool.startswith("get_app_state"):
            print(f"    {tool}: {stats(v)}")


def main():
    if not os.path.exists(CHROME_EXE):
        print("SKIP: Google Chrome is not installed")
        return 0
    front = T.front_pid()
    out = subprocess.run([FIXTURE, "start"], capture_output=True, text=True)
    if out.returncode != 0:
        print("FAIL: the Chrome bench did not start: " + out.stderr)
        return 1
    env = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
    if "NOTE" in env:
        note(env["NOTE"] + " (fixture launch, not the engine)")
    pid = int(env["CHROME_PID"])
    cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    assert f"--user-data-dir={env['BENCH']}/profile" in cmd, f"pid {pid} is not the bench Chrome: {cmd}"
    if T.front_pid() != front:
        note("the front app changed while the bench started; gave it back")
        activate(front)
    proc, sock, log = T.start_headless("chrome", "allow_always", {"ANYCU_TRACE": "1"})
    mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
    runtime = runtime_pids(sock)
    bench = Bench(mcp, pid, front)
    bench.url, bench.dir, bench.log = env["URL"], env["BENCH"], log
    try:
        groups = {"run": lambda: run(bench, env, front), "signin": lambda: signin(bench, log), "paying": lambda: paying(bench, log),
                  "terminal": lambda: terminal(bench, log), "covers": lambda: covers(bench), "covers_left": lambda: covers_left(bench),
                  "big": lambda: big(bench, log), "completed": lambda: completed(bench), "two_windows": lambda: two_windows(bench),
                  "blocked_frame": lambda: blocked_frame(bench, log),
                  "answers_in_chat": lambda: answers_in_chat(bench, log), "page_moved": lambda: page_moved(bench, log)}
        # ANYCU_CHROME_GROUPS="covers page_moved": only these, in this order (while working on them; a result of the suite is all of them).
        for name in os.environ.get("ANYCU_CHROME_GROUPS", "").split() or groups:
            # One group that can't go on (a page it couldn't read) is a failed check, not the end of the others.
            try:
                groups[name]()
            except Exception:  # noqa: BLE001
                T.check(f"the group {name} runs to its end", False, traceback.format_exc())
    finally:
        mcp.close()
        proc.terminate()
        for p in runtime:
            cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
            if "AnyCU --headless" in cmd:
                os.kill(p, 15)
        stop = subprocess.run([FIXTURE, "stop"], capture_output=True, text=True)
        print(stop.stdout.strip())
        if T.front_pid() != front:
            activate(front)
        d = os.path.dirname(log)
        for f in glob.glob(os.path.join(d, "activity", "*.jsonl")):
            events = [json.loads(l) for l in open(f)]
            for i, e in enumerate(events):
                if e.get("decision", "").startswith("approved") and "use Google Chrome" not in e.get("summary", ""):
                    after = events[i + 1]["summary"] if i + 1 < len(events) else "(nothing)"
                    note(f"approval asked: {e['tool']} — {e['summary']!r}; then: {after!r}")
        time.sleep(0.5)
        if all(ok for _, ok, _ in T.results):  # (else the app's log says why; GitHub's run keeps it)
            shutil.rmtree(d, ignore_errors=True)

    summary(bench)
    for text in notes:
        print("note:", text)
    passed = sum(1 for _, ok, _ in T.results if ok)
    print(f"\n{passed}/{len(T.results)} passed, {len(skips)} skipped")
    return 0 if passed == len(T.results) else 1


if __name__ == "__main__":
    sys.exit(main())
