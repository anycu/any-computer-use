"""Microsoft Excel through the bridge: text into a cell, Return while the cell is edited, text
through the formula bar, and two agents in two workbooks, on scratch workbooks made here.

Run:  python3 tests/e2e/test_office.py
Needs a dev build in dist/ and Microsoft Excel, installed, licensed and not running. It starts Excel
in the background, scopes the runtime to that process, closes the workbooks without saving through
AnyCU (so that Excel keeps no recovered file) and then ends the process it started. It skips, and
fails nothing, when Excel isn't installed, already runs (then it is the user's), or shows another
window than the first workbook (first run, sign-in, licence). At a build's first start in a new folder
macOS can show its notice about recording the screen.

What makes Excel special (seen 2026-12-26): the formula bar has no value, only a description
("Formula Bar. D,12 =SUM(B2:B5)"), and the editor in a cell says it has no window and no parent.
There is one entry for all workbooks. With two of them open, the cell named in the formula bar can be
another window's; the name box is right, except during an entry (then it lists functions).
"""
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
import release_lib as L  # noqa: E402

NAME = "Microsoft Excel"
BENCH = os.path.join(L.DEV, "office-bench")
# The same names in every run: each new one would stay in Excel's list of recent files.
DOCS = ("anycu-office-scratch-one", "anycu-office-scratch-two")
FORMULA = "=SUM(B2:B5)"
UNFINISHED = "=2+"
BUSY = "in the middle of an entry in another of its windows"
BUSY_OPEN = "in the middle of an entry in one of its windows"
ENDED = "ended this entry when the keyboard went back"
LONG = "Checked by an agent, North 1,240 and South 910"  # longer than the first piece (20 units)


def skip(why):
    print(f"SKIP {why}")
    print("0/0 passed")
    return 0


def main():
    if not os.path.isdir(f"/Applications/{NAME}.app"):
        return skip(f"{NAME} is not installed")
    if T.pids_of(NAME):
        return skip(f"{NAME} is already running: it is the user's")
    os.makedirs(BENCH, exist_ok=True)
    paths = [os.path.join(BENCH, d + ".csv") for d in DOCS]
    for path in paths:
        with open(path, "w") as f:
            f.write("Item,Units\nNorth,1240\nSouth,910\nEast,720\nWest,530\n")
    front = T.front_pid()
    rt = pid = None
    clients, books = [], []
    try:
        subprocess.run(["open", "-g", "-a", NAME, paths[0]], check=True)
        for _ in range(60):
            if T.pids_of(NAME):
                break
            time.sleep(0.5)
        pid = next(iter(T.pids_of(NAME)), None)
        if not pid:
            return skip(f"{NAME} did not start")
        rt = L.Runtime("office", pids=[pid])
        clients.append(rt.mcp())
        one = Book(clients[0], pid, DOCS[0])
        if not one.wait():
            return skip("the scratch workbook's window didn't show (a first-run, sign-in or licence window?)")
        books.append(one)
        try:
            run(one)
            # Opened last, so it has Excel's keyboard while the first agent works.
            subprocess.run(["open", "-g", "-a", NAME, paths[1]], check=True)
            clients.append(rt.mcp(client="agent-two"))
            two = Book(clients[1], pid, DOCS[1])
            books.append(two)
            shown = two.wait()
            T.check("the second agent sees the second workbook", shown, str(two.window))
            if shown:
                run_two(one, two)
        finally:
            books = [b for b in books if b.window]
            answer_alerts(one)
            for b in books:  # (each its own entry: the other's click is refused during it)
                b.cancel()
            for b in reversed(books):
                b.close(changed=b is one)
        now = T.front_pid()
        T.check("Excel never stayed in front of the user's app", now != pid, f"{front} → {now}")
    finally:
        for m in clients:
            m.close()
        if rt:
            rt.stop()
        if pid and pid in T.pids_of(NAME):
            # Excel refuses to end while one of its alerts (no title) is up: it then starts Microsoft
            # Error Reporting in front of the user, which starts Excel again (seen 2026-12-26).
            alert = any(not title for _, title in L.windows_of(pid))
            subprocess.run(["kill", *(["-9"] if alert else []), str(pid)])
        if pid and T.front_pid() == pid:
            T.bring_back(front)
        for path in paths:
            os.remove(path)
    return L.finish("office", {"runtime_log": rt.log})


class Book:
    """One client and its workbook. The window goes by its id, found by the exact title."""

    def __init__(self, m, pid, doc):
        self.m, self.pid, self.app, self.doc, self.window = m, pid, f"pid:{pid}", doc, None

    def wait(self):
        """Waits about 20 s for the workbook's window to show."""
        for _ in range(20):
            ids = [i for i, title in L.windows_of(self.pid) if title in (self.doc, self.doc + ".csv")]
            if len(ids) == 1:
                self.window = str(ids[0])
                if self.shown():
                    return True
            time.sleep(1)
        return False

    def call(self, tool, **args):
        text, _, err = self.m.call(tool, app=self.app, **args)
        return text, err

    def state(self):
        return self.call("get_app_state", full=True, window=self.window)[0]

    def shown(self):
        text, err = self.call("get_app_state", full=True, window=self.window)
        return not err and "Formula Bar" in text and "name box" in text

    def select(self, x, y):
        """Clicks a cell and returns what the formula bar shows of it, e.g. "D,12"."""
        self.state()  # (x,y are pixels of the last screenshot)
        r, err = self.call("click", x=x, y=y)
        time.sleep(0.3)
        return bar(self.state()), r, err

    def at(self):
        """The selected cell by the name box, e.g. ("D", 12); None during an entry."""
        m = re.search(r'ComboBox desc="name box" value="([A-Z]+)(\d+)"', self.state())
        return (m.group(1), int(m.group(2))) if m else None

    def cancel(self):
        """Drops an entry that is still open (File > Close is off meanwhile)."""
        cancel = re.search(r'\[(\d+)\] Button desc="cancel formula"(?! disabled)', self.state())
        if cancel:
            self.call("click", element_index=int(cancel.group(1)))

    def close(self, changed):
        self.state()  # (the last look may have been at an alert)
        r, _ = self.call("click", menu="File > Close", **({"expect_after": "Don't Save"} if changed else {}))
        if changed:
            T.check("File > Close asks, and expect_after finds \"Don't Save\" whatever its apostrophe",
                    "Expected result seen" in r, r[:400])
        else:  # every entry in it was dropped, so Excel has nothing to ask
            T.check(f"{self.doc} closes without asking: nothing was put into it", "The window closed" in r, r[:400])
        i = L.ref(r, r'Button "Don.t Save"') or L.ref(self.state(), r'Button "Don.t Save"')
        if i:
            r, err = self.call("click", element_index=i, expect="Don't Save")
            T.check("click with expect=\"Don't Save\"", not err or "doesn't match" not in r, r[:300])
        time.sleep(1)
        left = [w for w in L.windows_of(self.pid) if str(w[0]) == self.window]
        T.check(f"{self.doc} is closed without saving (else Excel may keep a recovered file)", not left, str(left))


def answer_alerts(b):
    """Answers Excel's alerts, one after another, without accepting anything."""
    for _ in range(5):
        for wid in [i for i, title in L.windows_of(b.pid) if not title]:
            t = b.call("get_app_state", full=True, window=str(wid))[0]
            i = 'desc="alert"' in t and L.ref(t, r'Button "(?:No|OK|Cancel)"(?! disabled)')
            if i:
                b.call("click", element_index=i)
                time.sleep(0.5)
                break
        else:
            return


def bar(tree):
    m = re.search(r'TextArea desc="Formula Bar\. ([^"]*)"', tree)
    return m.group(1) if m else ""


def run(b):
    # ---- 1. a formula into a selected cell -------------------------------------------------
    cell, r, err = b.select(275, 430)
    T.check("a click selects an empty cell", not err and re.fullmatch(r"[A-Z]+,\d+", cell) is not None, f"{cell!r} {r[:200]}")
    r, err = b.call("type_text", text=FORMULA)
    T.check("text into a cell is reported as typed, and where it shows",
            not err and "Typed" in r and "Your window shows the text now" in r, r[:500])
    t = b.state()
    T.check("…and the cell holds it once", bar(t) == f"{cell} {FORMULA}" and 'StaticText "Enter"' in t, bar(t))

    # ---- 2. Return while the cell is edited ------------------------------------------------
    r, err = b.call("press_key", key="Return")
    T.check("Return goes to the cell that is being edited", not err, r[:400])
    time.sleep(0.3)
    t = b.state()
    T.check("…and commits it", 'StaticText "Ready"' in t, re.findall(r'StaticText "\w+"', t)[:3])
    again, r, err = b.select(275, 430)
    T.check("…the cell keeps the formula", not err and again == f"{cell} {FORMULA}", again)

    # ---- 3. more than one piece of text ----------------------------------------------------
    cell, r, err = b.select(275, 520)
    r, err = b.call("type_text", text=LONG)
    T.check("a text longer than the first piece arrives whole and once",
            not err and bar(b.state()) == f"{cell} {LONG}", f"{bar(b.state())!r} {r[:300]}")
    b.call("press_key", key="Return")

    # ---- 4. through the formula bar --------------------------------------------------------
    cell, r, err = b.select(275, 610)
    i = L.ref(b.state(), r'TextArea desc="Formula Bar')
    r, err = b.call("type_text", element_index=i, text="Checked by an agent")
    t = b.state()
    T.check("text into the formula bar is reported as typed, and is there once",
            not err and "Your window shows the text now" in r and bar(t) == f"{cell} Checked by an agent",
            f"{bar(t)!r} {r[:400]}")
    r, err = b.call("click", element_index=L.ref(t, r'Button desc="enter formula"'))
    time.sleep(0.3)
    T.check("…and \"enter formula\" commits it", not err and 'StaticText "Ready"' in b.state(), r[:300])


def text_of(tree):
    """What the formula bar shows, without the cell it names (see the top)."""
    return bar(tree).partition(" ")[2]


def during_entry(one, two, mode, by_bar=False):
    """Agent two holds an unfinished entry, typed into the cell or through the formula bar."""
    how = "through the formula bar" if by_bar else "in a cell"
    two.select(275, 430)
    field = {"element_index": L.ref(two.state(), r'TextArea desc="Formula Bar')} if by_bar else {}
    r, err = two.call("type_text", text=UNFINISHED, **field)

    def entry():
        t = two.state()
        return text_of(t), f'StaticText "{mode}"' in t

    held = entry()
    T.check(f"agent two holds an unfinished entry {how}", not err and held == (UNFINISHED, True), f"{held} {r[:300]}")
    T.check("…and isn't told that it ended", ENDED not in r, r[:600])
    enter = L.ref(one.state(), r'Button desc="enter formula"')
    for what, tool, args in (("a click on a cell", "click", {"x": 420, "y": 520}),
                             ("text", "type_text", {"text": "x"}),
                             ("Return", "press_key", {"key": "Return"}),
                             ('"enter formula"', "click", {"element_index": enter})):
        r, err = one.call(tool, **args)
        T.check(f"agent one: {what} is refused during an entry {how}", err and BUSY in r, r[:400])
        now = entry()
        T.check(f"…and the entry is as it was ({what})", now == (UNFINISHED, True), str(now))
    if not by_bar:
        before = {i for i, _ in L.windows_of(one.pid)}
        r, err = one.call("open_window")
        new = {i for i, _ in L.windows_of(one.pid)} - before
        T.check("agent one: open_window is refused, and Excel has no new window", err and BUSY_OPEN in r and not new, f"{new} {r[:400]}")
        one.state()
    r, err = one.call("scroll", direction="down")
    T.check(f"agent one can scroll during an entry {how}", not err, r[:300])
    now = entry()
    T.check("…and the entry is as it was (scroll)", now == (UNFINISHED, True), str(now))
    r, err = two.call("press_key", key="Escape")
    time.sleep(0.3)
    T.check(f"agent two's Escape ends its own entry {how}", not err and 'StaticText "Ready"' in two.state(), r[:300])


def run_two(one, two):
    # ---- 5. a second workbook is merely open -----------------------------------------------
    # (Its grid has the keyboard with a cell selected: that is no entry and holds nobody back.)
    two.select(275, 430)
    _, r, err = one.select(420, 430)
    start = one.at()
    T.check("two workbooks: a click selects a cell in the agent's own", not err and start is not None, f"{start} {r[:200]}")
    for tool, args in (("type_text", {"text": "def"}), ("press_key", {"key": "Return"}),
                       ("type_text", {"text": "next"}), ("press_key", {"key": "Return"})):
        r, err = one.call(tool, **args)
        T.check(f"two workbooks: {tool} {list(args.values())[0]} goes through", not err, r[:300])
        if args.get("text") == "def":
            T.check("…and the result says that Excel ended the entry", ENDED in r, r[:600])
    time.sleep(0.3)
    one.select(420, 430)
    first = (one.at(), text_of(one.state()))
    one.call("press_key", key="Down")
    time.sleep(0.3)
    second = (one.at(), text_of(one.state()))
    T.check("two workbooks: the two texts are in that cell and the one below",
            bool(start) and first == (start, "def") and second == ((start[0], start[1] + 1), "next"), f"{first} {second}")

    # ---- 6. the second agent is in the middle of an entry ----------------------------------
    during_entry(one, two, "Enter")
    during_entry(one, two, "Edit", by_bar=True)

    # ---- 7. the entries are over -----------------------------------------------------------
    one.call("scroll", direction="up")
    _, r, err = one.select(420, 610)
    T.check("agent one can click again", not err, r[:300])
    r, err = one.call("type_text", text="after")
    T.check("…and type", not err, r[:300])
    r, err = one.call("press_key", key="Return")
    T.check("…and press Return", not err, r[:300])


if __name__ == "__main__":
    sys.exit(main())
