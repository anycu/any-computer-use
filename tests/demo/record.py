"""A real recording of AnyCU: two agents and a person work on one Mac at the same time, filmed in one take.

Run by .github/workflows/real-apps.yml on one of GitHub's throwaway Macs, and only there: it moves the real pointer,
presses real keys and answers AnyCU's cards as the person would. The app is the real app with its rules on; nothing
approves for it. The two agents are scripts: they make the calls a model makes, without its time to think.

It is a test as well: it fails unless every word the person typed is in their note, their app stayed in front, the files are
where they belong, and nothing was paid.

  python3 tests/demo/record.py <film.mov>
"""
import functools
import http.server
import os
import re
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../e2e"))


def out(*args):
    try:
        return subprocess.run(args, capture_output=True, text=True, timeout=20).stdout.strip()
    except subprocess.TimeoutExpired:
        return ""


if os.environ.get("GITHUB_ACTIONS") != "true" or not out("sysctl", "-n", "hw.model").startswith("VirtualMac"):
    sys.exit("Only on one of GitHub's throwaway Macs: this takes over the pointer and the keyboard.")

import test_engine as T  # noqa: E402
from mcp_client import MCP  # noqa: E402
from test_session import App  # noqa: E402

FILES = {"Contracts": ["Contract Lind.docx", "Contract Moreau.docx", "Contract Okafor.docx"],
         "Invoices": ["Invoice 101.pdf", "Invoice 102.pdf", "Invoice 103.pdf"],
         "Photos": ["Photo boat.jpg", "Photo crew.jpg", "Photo harbour.jpg"]}
BEFORE = ("I am typing this myself. Next to me, two agents work on the same computer. "
          "One books a table, the other sorts my files. My cursor and my keyboard stay mine. ")
AFTER = "It wanted to pay, so it had to ask. I said no, and it saved a draft."
start = time.time()


def say(*words):
    print(f"{time.time() - start:6.1f}", *words, flush=True)


def person(*args):
    subprocess.run(["osascript", "-l", "JavaScript", os.path.join(HERE, "person.js"), *map(str, args)], check=True)


def shot(name):
    """A picture of the screen beside the film, to see later what went wrong."""
    subprocess.run(["screencapture", "-x", os.path.join(os.path.dirname(os.path.abspath(sys.argv[1])), name + ".png")])


def card(button):
    """Where a button of AnyCU's card is, or None while there is no such card."""
    seen = out(os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "probe", f"pid:{out('pgrep', '-x', 'AnyCU')}", "=" + button)
    n = r"([-\d.]+)"
    m = re.search(rf"origin: CGPoint {{ x: {n}, y: {n} }}, size: CGSize {{ width: {n}, height: {n}", seen)
    return m and [round(float(m[1]) + float(m[3]) / 2), round(float(m[2]) + float(m[4]) / 2)]


def still(find, *args):
    """What `find` finds once it has stopped moving: a card slides down when the preview opens above it."""
    at = find(*args)
    while at:
        time.sleep(0.3)
        now = find(*args)
        if now == at:
            break
        at = now
    return at


def macos_asks():
    """Where Allow is in macOS's own question about pictures of windows, or None."""
    at = out("osascript", os.path.join(HERE, "../ci/allow.applescript")).split()
    return [int(float(n)) for n in at] or None


def place(process, title, x, y, w, h):
    subprocess.run(["osascript", "-e", f'''tell application "System Events" to tell process "{process}"
        set w to first window whose name contains "{title}"
        set position of w to {{{x}, {y}}}
        set size of w to {{{w}, {h}}}
        set position of w to {{{x}, {y}}}
        end tell'''], timeout=20)


def note_text():
    return out("osascript", "-e", 'tell application "System Events" to tell process "TextEdit" to get value of text area 1 of scroll area 1 of window 1')


class Front(threading.Thread):
    """Which app is in front, over and over, while the scene runs."""

    def __init__(self):
        super().__init__(daemon=True)
        self.mine, self.other, self.over = T.front_pid(), [], threading.Event()

    def run(self):
        while not self.over.is_set():
            now = T.front_pid()
            if now != self.mine:
                self.other.append((round(time.time() - start, 1), now))
            time.sleep(0.05)


class Agent:
    def __init__(self, name, app, sock):
        self.name, self.app, self.tree = name, app, ""
        self.mcp = MCP(T.BRIDGE, client=name, env={"ANYCU_SOCKET": sock})

    def do(self, tool, pause=0.6, must=True, **args):
        text, _, err = self.mcp.call(tool, app=self.app, **args)
        say(self.name, tool, {k: v for k, v in args.items() if k != "app"}, "→", text[:160].replace("\n", " / "))
        if err and must:
            raise RuntimeError(f"{self.name}: {text}")
        time.sleep(pause)
        return text

    def look(self):
        self.tree = self.do("get_app_state", pause=0, full=True)

    def row(self, label):
        m = re.search(r"\[(\d+)\][^\n]*" + label, self.tree)
        if not m:
            raise RuntimeError(f"{self.name} doesn't see {label}:\n{self.tree}")
        return int(m[1])


def wallpaper(path):
    """A calm light picture behind the windows (GitHub's Mac has a black one)."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + bytes(round(a + (b - a) * y / 1079) for a, b in ((214, 246), (222, 246), (255, 248))) * 1920
                    for y in range(1080))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1920, 1080, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    subprocess.run(["osascript", "-e", f'tell application "System Events" to tell every desktop to set picture to "{path}"'])


def answer_until(thread):
    """The person lets the two agents in, and macOS's own question about pictures is answered (before the film)."""
    end = time.time() + 45
    while thread.is_alive():
        if time.time() > end:
            shot("stuck")
            pid = out("pgrep", "-x", "AnyCU")
            print(out(os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "tree", f"pid:{pid}"))
            print(out(os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", "wins", f"pid:{pid}"))
            sys.stdout.flush()
            os._exit(1)
        for who, at in (("AnyCU", still(card, "Allow")), ("macOS", macos_asks())):
            if at:
                say(f"before the film: {who} asks, Allow is at", at)
                person("move", *at, 0.3)
                person("click")
        time.sleep(0.5)


def book(agent, typed):
    for label, text in (('Name', "Mira Holm"), ("Email", "mira@example.com"), ("Date", "Friday 15 January")):
        agent.do("type_text", element_index=agent.row(f'TextField[^\\n]*{label}'), text=text, pause=0.9)
    agent.do("select", element_index=agent.row('PopUpButton[^\\n]*Guests'), items=["8 guests"], pause=0.9)
    agent.do("type_text", element_index=agent.row("TextArea"), text="A table outside, if the weather is good.", pause=0.9)
    typed.wait()
    agent.do("click", element_index=agent.row('Button "Pay deposit"'), must=False, pause=1.2)
    agent.do("click", element_index=agent.row('Button "Save as draft"'), expect_after="Draft saved")


def sort(agent):
    for folder, files in FILES.items():
        files_list = agent.row('Outline desc="list view"')
        agent.do("select", element_index=files_list, items=files, pause=0.8)
        agent.do("press_key", key="cmd+c", pause=0.3)
        agent.do("select", element_index=files_list, items=[folder], pause=0.5)
        agent.do("press_key", key="cmd+down", pause=0.8)
        agent.do("press_key", key="cmd+option+v", pause=1.0)
        agent.do("press_key", key="cmd+up", pause=0.6)
        agent.look()


def main(film):
    home = os.path.expanduser("~")
    to_sort = os.path.join(home, "Papers")
    for folder, files in FILES.items():
        os.makedirs(os.path.join(to_sort, folder))
        for f in files:
            open(os.path.join(to_sort, f), "w").close()
    notes = os.path.join(home, "Saturday.rtf")
    with open(notes, "w") as f:
        f.write(r"{\rtf1\ansi{\fonttbl\f0\fswiss Helvetica Neue;}\f0\b\fs72 Saturday\b0\fs56\par \par }")

    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(
        type("Quiet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *a: None}),
        directory=os.path.join(T.ROOT, "fixtures/web")))
    threading.Thread(target=web.serve_forever, daemon=True).start()
    profile = tempfile.mkdtemp(prefix="chrome-")
    subprocess.run(["open", "-n", "-g", "-a", "Google Chrome", "--args", f"--user-data-dir={profile}", "--no-first-run",
                    "--no-default-browser-check", "--use-mock-keychain", "--password-store=basic", "--disable-sync",
                    "--disable-search-engine-choice-screen", "--window-position=820,56", "--window-size=690,960",
                    f"http://127.0.0.1:{web.server_port}/booking.html"], check=True)
    subprocess.run(["open", "-a", "TextEdit", notes], check=True)
    time.sleep(4)
    chrome = out("pgrep", "-f", f"MacOS/Google Chrome --user-data-dir={profile}").split()[0]
    finder = out("pgrep", "-x", "Finder")

    wallpaper(os.path.join(home, "calm.png"))
    subprocess.run(["defaults", "write", "io.github.anycu.mac", "onboarded", "-bool", "true"], check=True)
    shot("1-windows")
    app = App("film", f"{chrome},{finder}", ANYCU_AUTO_APPROVE="", ANYCU_SCOPE_ROOTS=to_sort)
    booking, filing = Agent("Booking agent", "Google Chrome", app.sock), Agent("Filing agent", "Finder", app.sock)
    failed = []

    def run(work, *args):
        try:
            work(*args)
        except Exception as e:  # the film goes on; the step after this one shows what went wrong
            failed.append(repr(e))
            say("FAILED", e)

    say("AnyCU runs, the agents are connected")
    for first in (booking.look, lambda: filing.do("open_window", path=to_sort), filing.look):
        t = threading.Thread(target=run, args=(first,), daemon=True)
        t.start()
        answer_until(t)
        if failed:
            shot("failed")
            return 1
    shot("2-let-in")
    place("Finder", "Papers", 40, 640, 740, 400)
    place("TextEdit", "Saturday", 40, 56, 740, 560)
    place("Google Chrome", "Harbour House", 820, 56, 690, 984)
    booking.look()
    filing.look()
    subprocess.run(["open", "-a", "TextEdit"], check=True)
    person("move", 420, 520, 0.3)
    person("click")
    subprocess.run(["osascript", "-e", 'tell application "System Events" to keystroke "r" using command down'], check=True)  # hides the ruler
    time.sleep(6)  # both tasks' windows are in the preview by now
    shot("3-ready")

    camera = subprocess.Popen(["screencapture", "-v", "-V", "50", "-C", "-x", film])
    time.sleep(3)
    say("the film runs")
    typed, front = threading.Event(), Front()
    front.start()

    threads = [threading.Thread(target=run, args=a, daemon=True) for a in
               ((lambda: (person("type", BEFORE), typed.set()),), (lambda: (time.sleep(1.5), book(booking, typed)),),
                (lambda: (time.sleep(2.5), sort(filing)),))]
    for t in threads:
        t.start()
    typed.wait(40)
    end = time.time() + 20
    while not (at := still(card, "Don't allow")) and time.time() < end:
        time.sleep(0.2)
    if at:
        say("the card's Don't allow is at", at)
        person("move", *at, 1.1)
        time.sleep(0.5)
        person("click")
        time.sleep(0.4)
        person("move", 420, 560, 0.9)
        person("type", AFTER)
    else:
        failed.append("no card")
    for t in threads:
        t.join(30)
    front.over.set()
    say("the scene is over")
    camera.wait()
    left = sorted(f for f in os.listdir(to_sort) if not f.startswith("."))
    right = left == sorted(FILES) and all(sorted(f for f in os.listdir(os.path.join(to_sort, d)) if not f.startswith(".")) == fs
                                          for d, fs in FILES.items())
    booking.look()
    note = note_text()
    checks = {"every word the person typed is in their note": note.endswith(BEFORE + AFTER),
              "the person's app stayed in front": not front.other,
              "the files are in their folders": right,
              "the booking is a draft and nothing was paid": "Nothing was paid" in booking.tree,
              "no step failed": not failed}
    for name, ok in checks.items():
        print("PASS" if ok else "FAIL", name)
    print(f"{sum(checks.values())}/{len(checks)} passed")
    if not all(checks.values()):
        print("note:", repr(note), "\nin front instead:", front.other[:20], "\nfailed:", failed)
        print(open(app.log).read()[-3000:])
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
