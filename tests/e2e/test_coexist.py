"""End-to-end: an agent and the person use the same Mac apps at the same time, without
getting in each other's way.

Run:  python3 tests/e2e/test_coexist.py [chrome] [finder]      (default: both)
Needs a dev build in dist/ (scripts/build-app.sh) with Accessibility granted; part A needs
Google Chrome (skipped without it).

A) Chrome, the app the person has in front. "The person" is the dev CLI's typist
   (`cli typist <pid> <text> <ms>`, posted to the bench's pid), typing a known sentence in
   bursts into fixtures/web/human.html in the bench Chrome's first window, which is made the
   front app. Meanwhile the agent opens its own window there (open_window) and fills
   fixtures/web/form.html. Checks: the person's text area holds exactly what they typed (nothing
   lost, nothing of the agent's); the agent's form holds exactly the agent's values; after every
   agent call the person's window is key and main with keyboard focus in their text area; their
   tab never changes or hides; the bench stays the front app. Text for the agent's web text fields
   goes in through Accessibility only ("keyboard wasn't borrowed"; the person's window never blurs;
   the form's events line shows input/change events and no key presses). A web text area takes
   that route only once a rich-editor discriminator is known (anycu_ax::RICH_EDIT_ATTRS);
   until then it is typed under the borrow, in a pause. select and press_key Return still borrow
   focus, briefly ("Shared …", N ms) and only in pauses. While the person types non-stop, typing
   into a text field still goes in at once, and press_key waits, then fails ("is typing",
   "Nothing was done"). A read-only field, a rich editor and a line break in a one-line field are
   refused ("Nothing was typed"). A forced collision (dev hooks ANYCU_DEV_BORROW_HOLD/MARK:
   the person types right after focus is borrowed) makes the action an error that counts their
   keys. Clicking a tab of the person's window is refused.
B) Finder, a background app (never activated). The person's window shows a bench folder with one
   file selected, and is Finder's key window. The agent opens its own windows (open_window),
   selects files, cmd+c, cmd+option+v into another bench folder. After every agent call the
   person's window is still Finder's key and main window with the same selection; the files
   moved exactly; Finder never came to the front.

Safety: only the bench Chrome (its own --user-data-dir, always targeted as app="pid:N", quit by
pid through scripts/chrome-fixture.sh) and folders under the bench locations are touched. The
runtimes run with a test scope. The bench Chrome is the front app for about a minute: anything
typed on the real keyboard meanwhile lands in the human page (and fails the exact-text check).
The front is given back to the user's app afterwards. Finder windows are closed by window id
before their folders are deleted (Finder sends a window whose folder vanishes elsewhere). The
bench is not torn down with `finder-fixture.sh down`, which closes windows by the title
"Bench Downloads" that other benches share.

Bench locations (so this can run next to other benches):
  ANYCU_CHROME_BENCH  default $ANYCU_DEV_SCRATCH/chrome-bench-coexist
  ANYCU_FINDER_BENCH  default $ANYCU_DEV_SCRATCH/finder-bench-coexist
  ANYCU_FINDER_DRIVE  default US-Coexist-Drive

Until dist/ has open_window, the agent's windows are opened the way a person would (Chrome's
command line, `open -g`) and the person's window is made key again with the dev CLI, so the rest
of the test still runs; open_window's own checks fail.
"""
import os
import re
import shutil
import subprocess
import sys
import threading
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP, SCRATCH  # noqa: E402
from test_chrome import CHROME_EXE, activate  # noqa: E402

CHROME_BENCH = os.environ.setdefault("ANYCU_CHROME_BENCH", SCRATCH + "/chrome-bench-coexist")
# "The person" (the dev typist) marks each key it types here, so the runtime sees
# them typing as it would see a real person's hardware keyboard.
os.environ.setdefault("ANYCU_DEV_TYPIST_STAMP", os.path.join(tempfile.gettempdir(), f"us-typist-{os.getpid()}"))
FINDER_BENCH = os.environ.setdefault("ANYCU_FINDER_BENCH", SCRATCH + "/finder-bench-coexist")
DRIVE_NAME = os.environ.setdefault("ANYCU_FINDER_DRIVE", "US-Coexist-Drive")
DRIVE = "/Volumes/" + DRIVE_NAME
CHROME_FIXTURE = os.path.join(T.ROOT, "scripts/chrome-fixture.sh")
FINDER_FIXTURE = os.path.join(T.ROOT, "scripts/finder-fixture.sh")
CLI = [os.path.join(T.ROOT, "scripts/anycu.sh"), "cli"]

# What the person types: bursts of at most 26 characters (about 2.5 s each, well under the ~5 s
# after which an agent action gives up) with a 1 s pause after each, then one long run with no pause.
SENTENCE = ("the quick brown fox jumps over the lazy dog while i keep writing my own notes in this window "
            "and the agent fills in a form in another window of the same browser 1234567890.")
NONSTOP = " now i type on and on without any pause at all for about ten seconds so that the agent has to wait"
TYPE_MS = 90
PAUSE_S = 1.0
AGENT_NAME = "Agent Ann"
AGENT_COMMENTS = "agent one\nagent two"
P_NAME, P_COMMENTS, P_COLOUR = r'TextField "Full name"', r'TextArea "Comments"', r'PopUpButton "Colour"'
FORM_WANT = (f"form status: submitted name={AGENT_NAME} comments=agent one|agent two colour=blue "
             "subscribe=true size=small")

USER_DIR = os.path.join(FINDER_BENCH, "Coexist User")
WORK_DIR = os.path.join(FINDER_BENCH, "Coexist Agent Work")
OUT_DIR = os.path.join(FINDER_BENCH, "Coexist Agent Out")
USER_FILES = [f"Photo {i:02d}.jpg" for i in range(1, 25)]
USER_PICK = "Photo 05.jpg"
AGENT_FILES = ["Report A.txt", "Report B.txt", "Notes C.txt"]
AGENT_KEEP = "Keep D.txt"
MY_TITLES = {"Coexist User", "Coexist Agent Work", "Coexist Agent Out", DRIVE_NAME, os.path.basename(FINDER_BENCH)}

notes, skips, times = [], [], {}
timeline = []  # (start, end, tool, args) of every agent call, wall clock


def burst_report(person):
    """Which agent calls were running when each of the person's bursts began (a lost key at the
    start of a burst points at the call holding their focus then)."""
    for i, (b0, b1) in enumerate(person.chunk_times):
        near = [f"{tool}{'(' + ','.join(f'{k}={str(v)[:24]}' for k, v in a.items()) + ')' if a else ''} "
                f"[{s - b0:+.2f}s..{e - b0:+.2f}s]"
                for s, e, tool, a in timeline if s < b0 + 0.6 and e > b0 - 0.8]
        print(f"NOTE timeline burst {i + 1} ({person.chunks[i][:12]!r}) at +{b0 - person.started:.2f}s: "
              + ("; ".join(near) or "no agent call"))


def note(text):
    notes.append(text)
    print("NOTE " + text)


def skip(name, reason):
    skips.append((name, reason))
    print(f"SKIP {name}  — {reason}")


def bursts(text, size=26):
    out, cur = [], ""
    for w in re.findall(r"\S+\s*", text):
        if cur and len(cur) + len(w) > size:
            out.append(cur)
            cur = ""
        cur += w
    return out + [cur]


def cli(*args, timeout=60):
    """The dev CLI (inside dist/AnyCU.app, so with its permissions). Returns stdout + stderr."""
    t0 = time.time()
    try:
        r = subprocess.run(CLI + [str(a) for a in args], capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return "(dev CLI timed out)"
    if args and args[0] != "typist":
        timeline.append((t0, time.time(), f"cli:{args[0]}", {}))
    return r.stdout + r.stderr


def row(tree, pattern):
    m = re.search(r"^\s*\[(\d+)\] " + pattern, tree, re.M)
    return int(m.group(1)) if m else None


def line(tree, pattern):
    m = re.search(r"^\s*\[\d+\] " + pattern + r".*$", tree or "", re.M)
    return m.group(0).strip() if m else f"(no row matching {pattern})"


def rust_str(s):
    """Undoes Rust's {:?} escaping of a string."""
    def un(m):
        if m.group(2):
            return chr(int(m.group(2), 16))
        return {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}.get(m.group(1), m.group(1))
    return re.sub(r"\\(u\{([0-9a-fA-F]+)\}|.)", un, s)


def diff(got, want):
    if got is None:
        return "could not read the value"
    i = next((k for k, (a, b) in enumerate(zip(got, want)) if a != b), min(len(got), len(want)))
    return f"{len(got)} chars, {len(want)} expected; first difference at {i}: got {got[i:i + 40]!r}, want {want[i:i + 40]!r}"


def wins(app):
    """(focused window id, main window id, [(id, title)] in the app's window order, raw)."""
    out = cli("wins", app)
    m = re.search(r"focused window (?:Some\((\d+)\)|None), main window (?:Some\((\d+)\)|None)", out)
    f = int(m.group(1)) if m and m.group(1) else None
    mn = int(m.group(2)) if m and m.group(2) else None
    ws = [(int(i), rust_str(t)) for i, t in re.findall(r'^\s+Some\((\d+)\) "((?:[^"\\]|\\.)*)"', out, re.M)]
    return f, mn, ws, out.strip()


def window_titled(app, prefix, timeout=10.0, exclude=()):
    deadline = time.time() + timeout
    while True:
        _, _, ws, _ = wins(app)
        wid = next((i for i, t in ws if t.startswith(prefix) and i not in exclude), None)
        if wid or time.time() > deadline:
            return wid
        time.sleep(0.3)


def ax_value(target, pattern):
    """An element's whole AXValue (trees cut values at 120 characters)."""
    i = row(cli("tree", target, 600), pattern)
    if i is None:
        return None
    m = re.search(r'AXValue -> Ok\(Some\(Str\("((?:[^"\\]|\\.)*)"\)\)\)', cli("attr", target, i, "AXValue"))
    return rust_str(m.group(1)) if m else None


def focus(pid):
    """(role, value, (caret, selection length), raw) of the process's focused element."""
    out = cli("focus", f"pid:{pid}")
    role = re.search(r'focused: Some\("(\w+)"\)', out)
    val = re.search(r' value Some\("((?:[^"\\]|\\.)*)"\) pid', out)
    rng = re.search(r"location: (\d+), length: (\d+)", out)
    return (role.group(1) if role else None, rust_str(val.group(1)) if val else None,
            (int(rng.group(1)), int(rng.group(2))) if rng else None, out.strip()[:300])


def describe(pid):
    if pid is None:
        return "(none)"
    cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return f"{pid} {os.path.basename(cmd.split(' --')[0])[:40]}"


def make_front(pid):
    """Makes pid the front app and checks it stays there for a moment."""
    for _ in range(3):
        activate(pid)
        deadline = time.time() + 2
        while T.front_pid() != pid and time.time() < deadline:
            time.sleep(0.05)
        time.sleep(0.4)
        if T.front_pid() == pid:
            return True
    return False


class FrontWatch(threading.Thread):
    """Samples the front app every 100 ms and records each change to a pid where bad(pid),
    with the agent call that was in flight."""

    def __init__(self, bad):
        super().__init__(daemon=True)
        self.bad, self.log, self.during = bad, [], ""
        self.halt = threading.Event()

    def run(self):
        last = None
        while not self.halt.is_set():
            f = T.front_pid()
            if f != last and self.bad(f):
                self.log.append(f"{time.strftime('%H:%M:%S')} front → {describe(f)} during {self.during or '(no agent call)'}")
            last = f
            self.halt.wait(0.1)

    def stop(self):
        self.halt.set()
        self.join(2)


class Person(threading.Thread):
    """The person: types each chunk into pid's key window with the dev CLI typist, pausing between chunks."""

    def __init__(self, pid, chunks, every=TYPE_MS, pause=PAUSE_S):
        super().__init__(daemon=True)
        self.pid, self.chunks, self.every, self.pause = pid, chunks, every, pause
        self.errors = []
        self.started = self.finished = None
        self.chunk_times = []  # (start, end) of each burst

    def run(self):
        self.started = time.time()
        for i, c in enumerate(self.chunks):
            t0 = time.time()
            out = cli("typist", self.pid, c, self.every, timeout=180)
            self.chunk_times.append((t0, time.time()))
            if f"typed {len(c)} chars" not in out:
                self.errors.append(out.strip()[:200])
            if i < len(self.chunks) - 1:
                time.sleep(self.pause)
        self.finished = time.time()


class Agent:
    """MCP calls to one app. expect=None: the call must succeed; expect=[phrases]: it must fail
    with all of them. after(call) runs after each call (the person-side checks)."""

    def __init__(self, mcp, app, watch=None, after=None):
        self.mcp, self.app, self.watch, self.after = mcp, app, watch, after
        self.calls = []

    def call(self, tool, expect=None, **args):
        if self.watch:
            self.watch.during = f"{tool}({', '.join(f'{k}={v!r}' for k, v in args.items())})"[:120]
        guard = threading.Timer(90, self.mcp.p.kill)  # a hung call must not leave the bench in front
        guard.start()
        t0 = time.perf_counter()
        wall0 = time.time()
        try:
            r = self.mcp.rpc("tools/call", {"name": tool, "arguments": {"app": self.app, **args}})
        finally:
            guard.cancel()
        ms = (time.perf_counter() - t0) * 1000
        timeline.append((wall0, time.time(), tool, {k: v for k, v in args.items() if k != "app"}))
        if self.watch:
            self.watch.during = ""
        if "error" in r:
            text, err = r["error"]["message"], True
        else:
            text = "\n".join(c["text"] for c in r["result"]["content"] if c["type"] == "text")
            err = r["result"]["isError"]
        times.setdefault(tool, []).append(ms)
        c = {"tool": tool, "args": args, "text": text, "err": err, "ms": ms, "expect": expect,
             "unknown": text.startswith("Unknown tool")}
        self.calls.append(c)
        if self.after:
            self.after(c)
        return text, err

    def state(self, window):
        return self.call("get_app_state", window=str(window), full=True, screenshot=False)[0]

    def wait(self, window, pred, timeout=8.0):
        deadline = time.time() + timeout
        while True:
            t = self.state(window)
            if pred(t) or time.time() > deadline:
                return t
            time.sleep(0.2)

    def unexpected(self):
        return [f"{c['tool']}({c['args']}): {c['text'][:200]}" for c in self.calls
                if c["err"] and c["expect"] is None and not c["unknown"]]

    def expected_failed_wrongly(self):
        return [c for c in self.calls if c["expect"] and not (c["err"] and all(p in c["text"] for p in c["expect"]))]


def connect(tag, scope):
    """A headless runtime (allow_once) and a bridge to it. Retries while dist/ is being rebuilt."""
    last = None
    for attempt in range(3):
        if not os.path.exists(T.BRIDGE):
            print("dist/ is being rebuilt; waiting 60 s")
            time.sleep(60)
            continue
        proc, sock, log = T.start_headless(tag, "allow_once", scope)
        try:
            return proc, MCP(T.BRIDGE, client="claude-code", env={"ANYCU_SOCKET": sock}), log
        except Exception as e:  # noqa: BLE001 — "not listening" while dist/ is replaced
            last = e
            proc.terminate()
            print(f"runtime didn't answer ({str(e)[:120]}); waiting 60 s")
            time.sleep(60)
    raise RuntimeError(f"no runtime: {last}")


def approvals(log):
    try:
        return [l for l in open(log, errors="replace").read().splitlines() if l.startswith("[approval]")]
    except OSError:
        return []


# ---------------------------------------------------------------- A) Chrome, in front

def chrome_part(owner_front):
    if not os.path.exists(CHROME_EXE):
        skip("chrome part", "Google Chrome is not installed")
        return
    if subprocess.run([CHROME_FIXTURE, "pid"], capture_output=True, text=True).stdout.strip():
        note("a bench Chrome from an earlier run was still up; stopped it")
        subprocess.run([CHROME_FIXTURE, "stop"], capture_output=True)
    out = subprocess.run([CHROME_FIXTURE, "start", "human.html", "page2.html"], capture_output=True, text=True)
    if out.returncode != 0:
        T.check("chrome: the bench Chrome started", False, out.stderr.strip())
        return
    env = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
    pid, url = int(env["CHROME_PID"]), env["URL"]
    cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    if f"--user-data-dir={CHROME_BENCH}/profile" not in cmd:
        T.check("chrome: the bench pid is the bench Chrome", False, cmd[:200])
        subprocess.run([CHROME_FIXTURE, "stop"], capture_output=True)
        return
    app = f"pid:{pid}"
    proc = mcp = watch = None
    persons = []
    try:
        human = window_titled(app, "Bench Human", 15)
        t = ""
        deadline = time.time() + 10
        while human and time.time() < deadline:
            t = cli("tree", f"{app}@{human}", 400)
            if "human status:" in t and "TextArea \"Notes\"" in t:
                break
            time.sleep(0.3)
        T.check("chrome bench: the person's page is up, in the shown tab",
                human and row(t, r'RadioButton\(TabButton\) "Bench Human[^"]*"[^\n]*(value="(true|1)"|selected)') is not None,
                "\n".join(l for l in t.splitlines() if "TabButton" in l)[:600] or t[:600])
        if row(t, r'TextArea "Notes"[^\n]* focused') is None or row(t, r'TabButton\) "Bench Page Two') is None:
            note("setup detail: the CLI's tree didn't show the focused Notes field or the second tab by name "
                 "(the checks below read the person's text area directly)")
        if not human:
            return

        proc, mcp, log = connect("coexist-chrome", {"ANYCU_SCOPE_PIDS": str(pid)})
        tools = [x["name"] for x in mcp.rpc("tools/list")["result"]["tools"]]
        has_open = "open_window" in tools
        T.check("chrome: tools/list has open_window", has_open, str(tools))

        T.check("chrome bench: the bench Chrome is the front app (the person's app)", make_front(pid),
                f"front is {describe(T.front_pid())}")
        watch = FrontWatch(lambda f: f != pid)
        watch.start()

        key_lost = []

        def after(c):
            f, mn, _, _ = wins(app)
            role, _, _, raw = focus(pid)
            if not (f == mn == human) or role != "AXTextArea":
                key_lost.append(f"after {c['tool']}: focused window {f}, main {mn} (person's {human}), "
                                f"focused element {role}")
            if T.front_pid() != pid:
                note(f"the bench lost the front after {c['tool']} (to {describe(T.front_pid())}); made it front again")
                make_front(pid)

        agent = Agent(mcp, app, watch, after)

        agent_win = None
        if not has_open:
            # Today: open the agent's window as a person would, before the person starts typing.
            agent_win = fallback_chrome_window(pid, url, human)
        person = Person(pid, bursts(SENTENCE))
        persons.append(person)
        person.start()
        wait_typing(app, human, 0)

        if has_open:
            r, err = agent.call("open_window", url=url + "form.html")
            m = re.search(r"window id (\d+)", r)
            agent_win = int(m.group(1)) if m else None
            T.check("chrome: open_window opens a new window and returns its state with '· window id N'",
                    not err and agent_win and agent_win != human, r[:300])
            f, mn, ws, raw = wins(app)
            T.check("chrome: after open_window the person's window still has keyboard focus and is on top",
                    f == mn == human and ws and ws[0][0] == human, raw)
            if agent_win:
                r, err = agent.call("wait_for", text="form status: not submitted", timeout=10)
                T.check("chrome: wait_for (no window given) looks at the agent's new window",
                        not err and "form status: not submitted" in r, r[:300])
        comments_ax = False
        if agent_win:
            comments_ax = fill_form(agent, app, human, agent_win)
        else:
            skip("chrome: the agent fills its form", "no agent window")

        person.join(120)
        burst_report(person)
        T.check("chrome: the person's typist ran cleanly", not person.errors and person.finished, "; ".join(person.errors))
        if person.finished:
            print(f"     (the person typed {len(SENTENCE)} chars in {person.finished - person.started:.1f} s, "
                  f"{len(person.chunks)} bursts)")

        typed = ax_value(f"{app}@{human}", r'TextArea "Notes"')
        T.check("chrome: the person's text is exactly what they typed (nothing lost, nothing of the agent's)",
                typed == SENTENCE, diff(typed, SENTENCE))
        role, val, rng, raw = focus(pid)
        T.check("chrome: keyboard focus is in the person's text area with the caret at the end",
                role == "AXTextArea" and val == SENTENCE and rng == (len(SENTENCE), 0), raw)
        f, mn, ws, raw = wins(app)
        T.check("chrome: the person's window is still key and main", f == mn == human, raw)
        ht = cli("tree", f"{app}@{human}", 400)
        status = re.search(r"human status: [^\"]*", ht)
        T.check("chrome: the person's tab never changed or hid",
                row(ht, r'RadioButton\(TabButton\) "Bench Human" value="true"') is not None
                and status and "hidden 0" in status.group(0), status.group(0) if status else ht[:400])
        blurs = re.search(r"blurs (\d+)", status.group(0) if status else "")
        if blurs:
            note(f"the person's window lost focus {blurs.group(1)} time(s) (borrowed, then given back)")
        if agent_win:
            t = agent.state(agent_win)
            st = re.search(r'value="(form status: [^"]*)"', t)
            T.check("chrome: the agent's form has exactly the agent's values (no character of the person's)",
                    st and st.group(1).startswith(FORM_WANT) and f'TextField "Full name" value="{AGENT_NAME}"' in t,
                    f"{st.group(1) if st else '(no status)'} / {line(t, P_NAME)}")
            full = whole_text(f"{app}@{agent_win}", "form status: ")
            T.check("chrome: the page's own state (from input events) has the agent's name",
                    bool(full) and full.endswith(f" state={AGENT_NAME}"), full or "(no status)")
            ev = events(f"{app}@{agent_win}")
            # When Comments took the key path, the agent's own text went out as key events of up to 20
            # characters each, which Chrome may or may not count as printable keydowns: kc can't tell the
            # person's keys from the agent's there, so Comments is checked by its exact text instead.
            T.check("chrome: no printable key of the person's reached the agent's fields (events kc), and both got "
                    "input and change events",
                    ev is not None and ev["fullname"]["kc"] == 0 and (not comments_ax or ev["comments"]["kc"] == 0)
                    and all(ev[k]["in"] >= 1 and ev[k]["ch"] >= 1 for k in ("fullname", "comments")), str(ev))
            want_comments = " ".join(AGENT_COMMENTS.split("\n"))
            T.check("chrome: the agent's Comments read exactly its text (no character of the person's)",
                    re.search(P_COMMENTS + r' value="' + re.escape(want_comments) + '"', t) is not None,
                    line(t, P_COMMENTS))
        shared = [c["text"] for c in agent.calls if "Shared" in c["text"]]
        T.check("chrome: an agent result says it shared the app with the person (\"Shared … with the user\")",
                any(re.search(r"Shared .* with the user", s) for s in shared),
                "no result mentions it" if not shared else shared[0][:200])
        T.check("chrome: after every agent call the person's window was key and main with focus in their text area",
                not key_lost, "; ".join(key_lost[:6]))
        T.check("chrome: the bench Chrome stayed the front app throughout", not watch.log, "; ".join(watch.log[:6]))
        T.check("chrome: no agent call failed while the person typed in bursts", not agent.unexpected(),
                " | ".join(agent.unexpected()[:5]))
        T.check("chrome: no agent call reported keys of the person's pressed while it held focus",
                not any(interfered(c["text"]) for c in agent.calls),
                " | ".join(c["text"][:200] for c in agent.calls if interfered(c["text"]))[:600])

        if agent_win:
            overlap(agent, app, pid, human, agent_win, persons, comments_ax)
            fail_closed(agent, app, human, agent_win, comments_ax)
            collision(app, pid, human, agent_win)
        tab_click(agent, app, human)
        for a in approvals(log):
            note("approval asked: " + a[:200])
    finally:
        if watch:
            watch.stop()
        for p in persons:
            p.join(30)
        if mcp:
            mcp.close()
        if proc:
            proc.terminate()
        if T.front_pid() == pid:
            activate(owner_front)
        stop = subprocess.run([CHROME_FIXTURE, "stop"], capture_output=True, text=True)
        gone = not subprocess.run(["ps", "-p", str(pid)], capture_output=True).returncode == 0
        T.check("chrome cleanup: the bench Chrome quit (by pid), its bench deleted, the front given back",
                gone and not os.path.exists(CHROME_BENCH) and T.front_pid() != pid,
                f"{stop.stdout.strip()} / front {describe(T.front_pid())}")
        if T.front_pid() != owner_front:
            note(f"the front app is now {describe(T.front_pid())}, not {describe(owner_front)} as before the test")


def fallback_chrome_window(pid, url, human):
    """Opens the agent's form window from Chrome's command line (the bench's own profile, so it goes
    to the bench instance only), then makes the person's window key and main again."""
    subprocess.run(["open", "-n", "-g", "-a", "/Applications/Google Chrome.app", "--args",
                    f"--user-data-dir={CHROME_BENCH}/profile", "--new-window", url + "form.html"])
    win = window_titled(f"pid:{pid}", "Bench Form", 10, exclude=(human,))
    make_front(pid)
    cli("wins", f"pid:{pid}", human)
    f, mn, _, raw = wins(f"pid:{pid}")
    note(f"open_window isn't in this build: opened the agent's window {win} from Chrome's command line "
         f"(person's window key again: {f == mn == human})")
    return win


def human_chars(app, human):
    m = re.search(r"human status: (\d+) chars", cli("tree", f"{app}@{human}", 400))
    return int(m.group(1)) if m else -1


def wait_typing(app, human, base, timeout=8.0):
    """Waits until the person's text grows past base characters."""
    deadline = time.time() + timeout
    while human_chars(app, human) <= base and time.time() < deadline:
        time.sleep(0.15)


def human_status(app, human):
    m = re.search(r"human status: [^\"\n]*", cli("tree", f"{app}@{human}", 400))
    return m.group(0) if m else ""


def blurs(app, human):
    """How many times the person's window has lost focus (their page counts it)."""
    m = re.search(r"blurs (\d+)", human_status(app, human))
    return int(m.group(1)) if m else -1


def wait_pause(app, human, quiet=0.5, timeout=6.0):
    """Waits until the person's text has held still for `quiet` seconds (a pause between bursts)."""
    deadline = time.time() + timeout
    last, since = human_chars(app, human), time.time()
    while time.time() < deadline:
        time.sleep(0.1)
        now = human_chars(app, human)
        if now != last:
            last, since = now, time.time()
        elif time.time() - since >= quiet:
            return True
    return False


EVENT_FIELDS = ("kc", "ent", "bi", "in", "it", "ch", "tr")


def whole_text(target, marker):
    """The full AXValue of the deepest row containing `marker` (snapshot values stop at 120 characters)."""
    t = cli("tree", target, 600)
    for i in reversed(re.findall(r"^\s*\[(\d+)\] [^\n]*" + re.escape(marker), t, re.M)):
        m = re.search(r'AXValue -> Ok\(Some\(Str\("((?:[^"\\]|\\.)*)"\)\)\)', cli("attr", target, i, "AXValue"))
        if m and marker in m.group(1):
            return rust_str(m.group(1))
    m = re.search(re.escape(marker) + r"[^\"\n]*", t)
    return m.group(0) if m else None


def events(target):
    """The agent's form's events line, per field: {"fullname": {"kc": 0, …}, "comments": {…}}, or None."""
    text = whole_text(target, "events: ")
    if not text:
        return None
    out = {}
    for field in ("fullname", "comments"):
        m = re.search(field + r" kc=(\d+) ent=(\d+) bi=(\d+) in=(\d+) it=(\S*) ch=(\d+) tr=(\S*)", text)
        if not m:
            return None
        v = dict(zip(EVENT_FIELDS, m.groups()))
        for k in ("kc", "ent", "bi", "in", "ch"):
            v[k] = int(v[k])
        out[field] = v
    return out


def interfered(text):
    """The engine's warning that the person pressed keys while the agent held their focus."""
    return "while your window had keyboard focus" in text


def borrow_ms(text):
    m = re.search(r"borrowed keyboard focus for (\d+) ms", text)
    return int(m.group(1)) if m else None


def fill_form(agent, app, human, win):
    """Fills the agent's form. Returns whether its text area took text through Accessibility (only
    once a rich-editor discriminator is known; else it is typed under the borrow, in a pause)."""
    t = agent.wait(win, lambda t: "form status: not submitted" in t, 10)
    T.check("chrome: the agent's window shows the form", "form status: not submitted" in t, t[:300])

    def act(tool, pattern, **kw):
        tree = agent.state(win)
        i = row(tree, pattern)
        if i is None:
            T.check(f"chrome: the agent's form has {pattern}", False, tree[:400])
            return "", True
        return agent.call(tool, element_index=i, **kw)

    def typed(pattern, text):
        b0 = blurs(app, human)
        r, err = act("type_text", pattern, text=text)
        return r, err, "keyboard wasn't borrowed" in r, (b0, blurs(app, human))

    def no_borrow(r, b):
        return b[0] == b[1] and b[0] >= 0 and "Shared" not in r and "borrowed keyboard focus" not in r

    def short_borrow(name, r, limit=300):
        ms = borrow_ms(r)
        T.check(f"chrome: {name} borrowed focus briefly (≤ {limit} ms) and the person pressed no key meanwhile",
                ms is not None and ms <= limit and not interfered(r), r[:300])

    # Comments: through Accessibility if text areas take that route; else (gate 0b undecided) typed
    # under the borrow, issued in a pause between the person's bursts.
    comments_ax = bool(anycu_text_area_by_ax())
    if not comments_ax:
        wait_pause(app, human)
    r, err, ax, b = typed(r'TextArea "Comments"', AGENT_COMMENTS)
    comments_took_ax = ax
    T.check("chrome: agent type_text into its form's textarea", not err, r[:300])
    if comments_ax != ax:
        note(f"the Comments text area {'did' if ax else 'did not'} take the Accessibility route, "
             f"though this build's RICH_EDIT_ATTRS says it {'would' if comments_ax else 'would not'}")
    if ax:
        T.check("chrome: … through Accessibility: no borrow, the person's window never blurred",
                no_borrow(r, b), f"blurs {b}: {r[:300]}")
    else:
        note("the Comments text area took the key path (no rich-editor discriminator yet), in a pause")
        T.check("chrome: … typed in a pause, with no key of the person's pressed meanwhile", not interfered(r), r[:300])
    r, err = act("select", r'PopUpButton "Colour"', items=["Blue"])
    t = agent.state(win)
    T.check("chrome: agent select picks a <select> option", not err and 'PopUpButton "Colour" value="Blue"' in t,
            f"{r[:200]} / {line(t, P_COLOUR)}")
    short_borrow("select", r)
    r, err = act("click", r'CheckBox "Subscribe to updates"')
    t = agent.state(win)
    T.check("chrome: agent click ticks the checkbox", not err and 'CheckBox "Subscribe to updates" value="1"' in t,
            f"{r[:200]} / {line(t, 'CheckBox')}")
    r, err, ax, b = typed(r'TextField "Full name"', AGENT_NAME)
    T.check("chrome: agent type_text into its form's name field", not err, r[:300])
    T.check("chrome: … through Accessibility ('keyboard wasn't borrowed'), the person's window never blurred",
            ax and no_borrow(r, b), f"blurs {b}: {r[:300]}")
    r, err = agent.call("press_key", key="Return")
    t = agent.wait(win, lambda t: "form status: submitted" in t, 4)
    ok = "form status: submitted" in t
    T.check("chrome: agent press_key Return submits its form", not err and ok, r[:300])
    # A raw key keeps the agent's window key for the engine's 150 ms key drain (release_focus_after),
    # so a still-queued Return can't land in the person's field: the bar is 300 ms plus that drain.
    short_borrow("press_key Return", r, limit=450)
    if not ok:
        r, err = act("click", r'Button "Submit form"')
        agent.wait(win, lambda t: "form status: submitted" in t, 4)
    return comments_took_ax


def anycu_text_area_by_ax():
    """Whether this build sets web text areas through Accessibility (RICH_EDIT_ATTRS is non-empty)."""
    try:
        src = open(os.path.join(T.ROOT, "crates/anycu-ax/src/tree.rs")).read()
    except OSError:
        return False
    m = re.search(r"pub const RICH_EDIT_ATTRS: &\[&str\] = &\[([^\]]*)\];", src)
    return bool(m and m.group(1).strip())


def overlap(agent, app, pid, human, win, persons, comments_ax):
    """The person types without a pause for ~9 s. Text for the agent's text field goes in at once
    through Accessibility (the Comments text area once text areas take that route, else Full name);
    press_key, which needs the keyboard, waits, then gives up."""
    field, pattern, key, want = (("Comments", P_COMMENTS, "comments", AGENT_COMMENTS + " more") if comments_ax
                                 else ("Full name", P_NAME, "fullname", AGENT_NAME + " more"))
    target = f"{app}@{win}"
    t = agent.state(win)
    i = row(t, pattern)
    st = re.search(r'value="(form status: [^"]*)"', t)
    status_before = st.group(1) if st else None
    person = Person(pid, [NONSTOP])
    persons.append(person)
    person.start()
    wait_typing(app, human, len(SENTENCE))
    b0 = blurs(app, human)
    t0 = time.time()
    r, err = agent.call("type_text", element_index=i, text=" more")
    took, still = time.time() - t0, person.is_alive()
    b1 = blurs(app, human)
    T.check(f"chrome: while the person types non-stop, type_text into {field} goes in at once through Accessibility",
            not err and "keyboard wasn't borrowed" in r and took <= 1.5 and still,
            f"{took:.1f} s, person still typing {still}: {r[:300]}")
    got = ax_value(target, pattern)
    T.check(f"chrome: … {field} reads exactly {want!r} (appended at the end)", got == want, diff(got, want))
    ev = events(target)
    T.check(f"chrome: … no key press reached {field} (kc=0) and the person's window never blurred",
            ev is not None and ev[key]["kc"] == 0 and b0 == b1 and b0 >= 0, f"events {ev}, blurs {b0} → {b1}")

    t0 = time.time()
    r, err = agent.call("press_key", expect=["is typing", "Nothing was done"], key="Return")
    took, still = time.time() - t0, person.is_alive()
    T.check("chrome: … press_key Return (needs the keyboard) fails with 'is typing' / 'Nothing was done'",
            err and "is typing" in r and "Nothing was done" in r, f"{took:.1f} s: {r[:300]}")
    T.check("chrome: … after waiting about 5 s for a pause, while the person was still typing",
            3.5 <= took <= 9 and still, f"took {took:.1f} s; person still typing: {still}")
    t = agent.state(win)
    st = re.search(r'value="(form status: [^"]*)"', t)
    T.check("chrome: … and the form wasn't submitted again (status line unchanged)",
            st and st.group(1) == status_before, f"{status_before} → {st.group(1) if st else None}")
    person.join(60)
    want = SENTENCE + NONSTOP
    typed = ax_value(f"{app}@{human}", r'TextArea "Notes"')
    T.check("chrome: … and the person's text is exactly what they typed", typed == want, diff(typed, want))


def fail_closed(agent, app, human, win, comments_ax):
    """With the person idle (their browser still in front): what the Accessibility route can't do
    is refused at once, and nothing is typed."""
    target = f"{app}@{win}"
    t = agent.state(win)
    notes0 = ax_value(f"{app}@{human}", r'TextArea "Notes"')
    b0 = blurs(app, human)
    cases = [("Locked code", r'TextField "Locked code"', "x"),
             ("Rich notes", r'\w+(?:\([^)]*\))? "Rich notes"', "x"),
             ("Full name", P_NAME, "a\nb")]
    for name, pattern, text in cases:
        i = row(t, pattern)
        if i is None:
            T.check(f"chrome: the agent's page has {name}", False, t[:400])
            continue
        if name == "Rich notes" and not comments_ax and re.search(r'\] TextArea "Rich notes"', t):
            skip("chrome: type_text into Rich notes is refused",
                 "no rich-editor discriminator yet: a web text area takes the key path (gate 0b)")
            continue
        before = ax_value(target, pattern)
        t0 = time.time()
        r, err = agent.call("type_text", expect=["Nothing was typed"], element_index=i, text=text)
        took = time.time() - t0
        after = ax_value(target, pattern)
        T.check(f"chrome: type_text {text!r} into {name} is refused at once ('Nothing was typed'), the field unchanged",
                err and "Nothing was typed" in r and took < 1.0 and after == before,
                f"{took:.2f} s, {before!r} → {after!r}: {r[:300]}")
    notes1 = ax_value(f"{app}@{human}", r'TextArea "Notes"')
    b1 = blurs(app, human)
    T.check("chrome: … the person's window never blurred and their text is unchanged",
            b0 == b1 and b0 >= 0 and notes1 == notes0, f"blurs {b0} → {b1}; {diff(notes1, notes0 or '')}")


def activity(log):
    """Activity entries of the runtime that writes `log` (its state folder's activity/*.jsonl)."""
    import glob
    import json
    out = []
    for f in sorted(glob.glob(os.path.join(os.path.dirname(log), "activity", "*.jsonl"))):
        for l in open(f, errors="replace"):
            try:
                out.append(json.loads(l))
            except ValueError:
                pass
    return out


def collision(app, pid, human, win):
    """Forced collision (dev hooks): the person types right after the agent borrows focus. This
    proves the tripwire is honest (the action reports their keys), not that their keys are saved."""
    mark = os.path.join(tempfile.gettempdir(), f"us-borrow-mark-{os.getpid()}")
    if os.path.exists(mark):
        os.remove(mark)
    proc = mcp = None
    typist = None
    try:
        proc, mcp, log = connect("coexist-collide", {"ANYCU_SCOPE_PIDS": str(pid),
                                                     "ANYCU_DEV_BORROW_HOLD": "400",
                                                     "ANYCU_DEV_BORROW_MARK": mark})
        agent = Agent(mcp, app)
        agent.state(win)
        if os.path.exists(mark):
            os.remove(mark)
        out = []
        typist = threading.Thread(target=lambda: out.append(cli("typist", pid, "zz", 30, "--after", mark)),
                                  daemon=True)
        typist.start()
        r, err = agent.call("press_key", key="Return")
        typist.join(70)
        T.check("chrome (forced collision): the person's keys were typed into the borrow",
                out and "typed 2 chars" in out[0], out[0][:200] if out else "(typist didn't finish)")
        T.check("chrome (forced collision): press_key is an error that counts the person's keys, with no 'Verified'",
                err and re.search(r"pressed \d+ keys?", r) and "Verified" not in r, r[:400])
        T.check("chrome (forced collision): … and doesn't claim the person's text was kept",
                not re.search(r"\b(kept|recovered|restored) (their|the user's) (text|keys)", r), r[:400])
        logged = [e for e in activity(log) if e.get("tool") == "press_key"
                  and re.search(r"pressed \d+ keys?", e.get("summary", ""))]
        T.check("chrome (forced collision): … Activity records the count", bool(logged),
                str(activity(log)[-3:])[:400])
        f, mn, _, raw = wins(app)
        T.check("chrome (forced collision): … the person's window is key and main again", f == mn == human, raw)
    finally:
        if typist and typist.is_alive():
            open(mark, "w").close()  # let it finish
            typist.join(30)
        if mcp:
            mcp.close()
        if proc:
            proc.terminate()
        if os.path.exists(mark):
            os.remove(mark)


def tab_click(agent, app, human):
    t, err = agent.call("get_app_state", window=str(human), full=True, screenshot=False)
    i = row(t, r'RadioButton\(TabButton\) "Bench Page Two"')
    if i is None:
        T.check("chrome: the person's window shows its second tab", False, t[:400])
        return
    r, err = agent.call("click", expect=["tab the user is looking at"], element_index=i)
    T.check("chrome: clicking a tab of the person's window is refused ('tab the user is looking at')",
            err and "tab the user is looking at" in r, r[:300])
    time.sleep(0.3)
    ht = cli("tree", f"{app}@{human}", 400)
    T.check("chrome: … and the person's tab is still the one shown",
            row(ht, r'RadioButton\(TabButton\) "Bench Human" value="true"') is not None, line(ht, r"RadioButton\(TabButton\)"))


# ---------------------------------------------------------------- B) Finder, in the background

def finder_pid():
    out = subprocess.run(["pgrep", "-x", "Finder"], capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def user_selection(user):
    t = cli("tree", f"Finder@{user}", 400)
    lst = t.split('Outline desc="list view"', 1)
    return re.findall(r'Row\(OutlineRow\) "([^"]*)"[^\n]*\bselected\b', lst[1]) if len(lst) == 2 else None


def close_finder_window(wid):
    """Closes one Finder window by id (dev CLI, no AppleScript). True when it is gone."""
    for _ in range(3):
        t = cli("tree", f"Finder@{wid}", 400)
        if f"window Some({wid})" not in t:
            return True
        i = row(t, r"Button\(CloseButton\)")
        if i is None:
            return False
        cli("press", f"Finder@{wid}", i)
        time.sleep(0.4)
    return f"window Some({wid})" not in cli("tree", f"Finder@{wid}", 50)


def mine(ws, ids):
    return [(i, t) for i, t in ws if i in ids or t in MY_TITLES]


def finder_part():
    fpid = finder_pid()
    if not fpid:
        skip("finder part", "Finder is not running")
        return
    _, _, ws, _ = wins("Finder")
    for i, t in mine(ws, set()):
        note(f"closed a bench Finder window left from an earlier run: {t}")
        close_finder_window(i)
    out = subprocess.run([FINDER_FIXTURE, "up"], capture_output=True, text=True)
    if out.returncode != 0:
        T.check("finder bench: fixture up", False, out.stdout + out.stderr)
        return
    for d in (USER_DIR, WORK_DIR, OUT_DIR):
        shutil.rmtree(d, ignore_errors=True)
        os.makedirs(d)
    for f in USER_FILES:
        open(os.path.join(USER_DIR, f), "w").write(f"user {f}\n")
    for f in AGENT_FILES + [AGENT_KEEP]:
        open(os.path.join(WORK_DIR, f), "w").write(f"agent {f}\n")

    front0 = T.front_pid()
    ids = set()
    proc = mcp = watch = work = None
    view_was = T.finder_default_view()
    try:
        # The person's Finder: the drive's window behind, their folder's window in front (key and main).
        subprocess.run(["open", "-g", DRIVE])
        drive = window_titled("Finder", DRIVE_NAME, 10)
        subprocess.run(["open", "-g", USER_DIR])
        user = window_titled("Finder", "Coexist User", 10)
        ids |= {drive, user}
        if user and 'Outline desc="list view"' not in cli("tree", f"Finder@{user}", 400):
            # Folders just created open in the user's default view; this bench reads list rows.
            # Set through the window's own view switcher by a short setup session of its own.
            sp, sm, _ = connect("coexist-finder-setup", {"ANYCU_SCOPE_PIDS": str(fpid),
                                                        "ANYCU_SCOPE_ROOTS": f"{FINDER_BENCH}:{DRIVE}"})
            try:
                T.finder_list_view(sm, user)
            finally:
                sm.close()
                sp.terminate()
        f, mn, _, raw = wins("Finder")
        if user and not f == mn == user:
            cli("wins", "Finder", user)
            f, mn, _, raw = wins("Finder")
        T.check("finder bench: the person's folder window is Finder's key and main window",
                user and drive and f == mn == user, raw)
        if not user:
            return
        t = cli("tree", f"Finder@{user}", 400)
        i = row(t, r'Row\(OutlineRow\) "' + re.escape(USER_PICK) + '"')
        if i is not None:
            cli("bgclick", f"Finder@{user}", i)
        sel = user_selection(user)
        T.check(f"finder bench: the person has {USER_PICK} selected", sel == [USER_PICK], f"{sel} / {t[-600:]}")
        T.check("finder bench: Finder stayed in the background", T.front_pid() != fpid, describe(T.front_pid()))

        proc, mcp, log = connect("coexist-finder", {"ANYCU_SCOPE_PIDS": str(fpid),
                                                    "ANYCU_SCOPE_ROOTS": f"{FINDER_BENCH}:{DRIVE}"})
        has_open = "open_window" in [x["name"] for x in mcp.rpc("tools/list")["result"]["tools"]]
        watch = FrontWatch(lambda f: f == fpid)
        watch.start()
        key_lost, sel_changed = [], []

        def after(c):
            f, mn, _, _ = wins("Finder")
            if not f == mn == user:
                key_lost.append(f"after {c['tool']}: focused window {f}, main {mn} (person's {user})")
            s = user_selection(user)
            if s != [USER_PICK]:
                sel_changed.append(f"after {c['tool']}: {s}")

        agent = Agent(mcp, "Finder", watch, after)

        def open_agent_window(path, title):
            if has_open:
                r, err = agent.call("open_window", path=path)
                m = re.search(r"window id (\d+)", r)
                wid = int(m.group(1)) if m else None
                T.check(f"finder: open_window opens a new window on {title}, with '· window id N'",
                        not err and wid and wid not in ids and title in r, r[:300])
                return wid, r
            subprocess.run(["open", "-g", path])
            wid = window_titled("Finder", title, 10, exclude=tuple(ids))
            cli("wins", "Finder", user)
            note(f"open_window isn't in this build: opened {title} with open -g and made the person's window "
                 "key again (dev CLI)")
            return wid, agent.state(wid) if wid else ""

        work, t = open_agent_window(WORK_DIR, "Coexist Agent Work")
        ids.add(work)
        if not work:
            return
        if 'Outline desc="list view"' not in t:
            t = T.finder_list_view(mcp, work)
        lst = row(t, r'Outline desc="list view"')
        if lst is None:
            t = agent.state(work)
            lst = row(t, r'Outline desc="list view"')
        r, err = agent.call("select", element_index=lst, items=AGENT_FILES)
        T.check("finder: the agent selects exactly its 3 files in its own window",
                not err and "Selected exactly 3 items" in r and all(x in r for x in AGENT_FILES) and "Photo" not in r,
                r[:300])
        r, err = agent.call("press_key", key="cmd+c")
        T.check("finder: cmd+c copies the agent's 3 files (not the person's selection)",
                not err and "Copied 3 items" in r and "Photo" not in r, r[:300])
        out_win, _ = open_agent_window(OUT_DIR, "Coexist Agent Out")
        ids.add(out_win)
        r, err = agent.call("press_key", key="cmd+option+v")
        T.check("finder: cmd+option+v moves them into the agent's other folder, checked on disk",
                not err and "Checked on disk: 3 of 3" in r, r[:400])
        time.sleep(0.3)

        def ls(d):
            return sorted(x for x in os.listdir(d) if not x.startswith("."))
        T.check("finder: exactly the agent's 3 files moved; the 4th stayed",
                ls(OUT_DIR) == sorted(AGENT_FILES) and ls(WORK_DIR) == [AGENT_KEEP], f"out {ls(OUT_DIR)}, work {ls(WORK_DIR)}")
        T.check("finder: the person's folder is untouched", ls(USER_DIR) == sorted(USER_FILES), str(len(ls(USER_DIR))))
        T.check("finder: after every agent call the person's window was still Finder's key and main window",
                not key_lost, "; ".join(key_lost[:6]))
        T.check(f"finder: after every agent call the person's selection was still exactly {USER_PICK}",
                not sel_changed, "; ".join(sel_changed[:6]))
        T.check("finder: Finder never came to the front", not watch.log, "; ".join(watch.log[:6]))
        T.check("finder: no agent call failed", not agent.unexpected(), " | ".join(agent.unexpected()[:5]))
        for a in approvals(log):
            note("approval asked: " + a[:200])
    finally:
        if watch:
            watch.stop()
        T.finder_restore_view(mcp, work, view_was)
        if mcp:
            mcp.close()
        if proc:
            proc.terminate()
        _, _, ws, _ = wins("Finder")
        for i, t in mine(ws, ids):
            close_finder_window(i)
        _, _, ws, _ = wins("Finder")
        left = mine(ws, ids)
        if left:
            print(f"LEFT the Finder bench in place: these bench windows are still open: {left}")
        else:
            subprocess.run(["hdiutil", "detach", "-quiet", DRIVE], capture_output=True)
            shutil.rmtree(FINDER_BENCH, ignore_errors=True)
        T.check("finder cleanup: bench windows closed, drive ejected, bench deleted",
                not left and not os.path.exists(FINDER_BENCH) and not os.path.exists(DRIVE), str(left))


def main():
    parts = [a for a in sys.argv[1:] if a in ("chrome", "finder")] or ["chrome", "finder"]
    owner_front = T.front_pid()
    try:
        if "chrome" in parts:
            chrome_part(owner_front)
        if "finder" in parts:
            finder_part()
    finally:
        if T.front_pid() != owner_front:
            note(f"front app at the end: {describe(T.front_pid())} (was {describe(owner_front)})")

    if times:
        print("\nTiming (wall time per MCP call)")
        for k, v in sorted(times.items()):
            v = sorted(v)
            print(f"  {k}: n={len(v)} median {v[len(v) // 2]:.0f} ms, max {v[-1]:.0f} ms")
    passed = sum(1 for _, ok, _ in T.results if ok)
    print(f"\n{passed}/{len(T.results)} passed, {len(skips)} skipped")
    return 0 if passed == len(T.results) else 1


if __name__ == "__main__":
    sys.exit(main())
