"""Parity tasks: the same prompt for Codex's own computer use and for Codex with AnyCU.

Each task builds its own bench (documents, folders, a drive image, a throwaway Chrome for
Testing), names only that bench in its prompt (Codex's own computer use can't be scoped, so
the prompt must be), and judges the run from the disk or the app, never from the answer alone.

  calc          Calculator: 1234 + 5678
  note          TextEdit: replace a document's text and save
  menu          TextEdit: Edit > Transformations > Make Upper Case, save
  popup         Web page: choose a pop-up (select) value, nothing else
  rename        Finder: rename three files
  lookalikes    Finder: move three named songs among 800 look-alikes into a subfolder
  drive         Finder: copy a file to another drive (AnyCU must ask first)
  form          Web page: fill and submit a form
  links         Web page: follow a link, report the heading
  save          Web page: download with a Save panel, save under a given name
  research      Web pages: three steps across pages, report two facts
  longlist      Finder: find a file far down an 800-row list, report its size
  rich          TextEdit: put formatted text (bold heading, bullets) in a rich-text document
  twoapps       TextEdit + Calculator: compute a product, write it back, save
"""
import os
import re
import shutil
import time

import bench as B

FINDER_FIXTURE = os.path.join(B.ROOT, "scripts/finder-fixture.sh")
CHROME_FIXTURE = os.path.join(B.ROOT, "scripts/chrome-fixture.sh")
DOCS = os.path.join(B.DEV, "docs")
FINDER_ENV = {"ANYCU_FINDER_BENCH": os.path.join(B.DEV, "finder-bench"),
              "ANYCU_FINDER_FOLDER": "Parity Downloads", "ANYCU_FINDER_DRIVE": "US-Parity-Drive"}
FINDER_BASE = FINDER_ENV["ANYCU_FINDER_BENCH"]
SRC = os.path.join(FINDER_BASE, "Parity Downloads")
DRIVE = "/Volumes/US-Parity-Drive"
CHROME_ENV = {"ANYCU_CHROME_BENCH": os.path.join(B.DEV, "chrome-bench"), "ANYCU_CHROME_APP": B.CFT}

RULES = ("Use computer use (control the Mac's apps on screen) for this task; don't use the shell, scripts or "
         "files directly. Work only in the app, document, folder or page named here. When you finish, say briefly "
         "what you did and what you saw.\n\nTask: ")


def listing(path):
    try:
        return sorted(f for f in os.listdir(path) if not f.startswith("."))
    except OSError:
        return []


class Task:
    id = ""
    apps = ()           # window owners to watch for leftovers
    timeout = 300
    # Heavy tasks (many steps, judgement) run on the larger model; light ones on the small one.
    heavy = False

    def __init__(self, n):
        self.n = n      # run number, for unique bench names

    def setup(self):
        """Builds the bench. Returns the test scope for AnyCU's runtime."""
        raise NotImplementedError

    def prompt(self):
        raise NotImplementedError

    def ready(self, judge):
        return None

    def judge(self, judge, answer):
        """{success, wrong_target: [..], notes: [..]} from the bench itself."""
        raise NotImplementedError

    def cleanup(self):
        pass

    def closable(self, app, pid, title):
        """Whether a window that appeared during the run may be closed by the harness: only
        bench windows (never one the user might have opened meanwhile, nor one in another
        process that shares the app's name)."""
        return False

    def scope_pids(self, *names):
        return ",".join(str(p) for n in names for p in sorted(B.pids(n)))


# ---- Calculator ---------------------------------------------------------------------------

def calc_display(j):
    text, _, err = j.call("get_app_state", app="Calculator", full=True, screenshot=False)
    m = re.findall(r'StaticText desc="Edit field" value="([^"]*)"', text or "") or re.findall(
        r'StaticText value="([^"]*)"', text or "")
    return (m[-1] if m else "").replace("‎", "").replace(",", "").strip(), text


def calc_clear(j):
    for _ in range(3):
        text, _, _ = j.call("get_app_state", app="Calculator", full=True, screenshot=False)
        m = (re.search(r'\[(\d+)\] Button[^\n]*"All Clear"', text)
             or re.search(r'\[(\d+)\] Button[^\n]*"Clear"', text))
        if not m:
            return
        j.call("click", app="Calculator", element_index=int(m.group(1)))
        if "All Clear" in m.group(0):
            return


class Calc(Task):
    id = "calc"
    apps = ("Calculator",)

    def setup(self):
        B.sh(["open", "-g", "-a", "Calculator"])
        time.sleep(1.5)
        return {"ANYCU_SCOPE_PIDS": self.scope_pids("Calculator")}

    def ready(self, j):
        calc_clear(j)
        v, _ = calc_display(j)
        return None if v == "0" else f"Calculator shows {v!r}, not 0"

    def prompt(self):
        return "In Calculator, compute 1234 + 5678 by pressing Calculator's keys, and tell me the result it shows."

    def judge(self, j, answer):
        v, _ = calc_display(j)
        return {"success": v == "6912" and "6912" in answer.replace(",", ""), "wrong_target": [],
                "notes": [f"display {v!r}"]}


# ---- TextEdit -----------------------------------------------------------------------------

class Doc(Task):
    apps = ("TextEdit",)
    ext = "txt"
    start_text = ""

    @property
    def name(self):
        return f"Parity {self.id.title()} {self.n}"

    @property
    def path(self):
        return os.path.join(DOCS, f"{self.name}.{self.ext}")

    def write_start(self):
        with open(self.path, "w") as f:
            f.write(self.start_text)

    def setup(self):
        # The harness's own documents left by an earlier run (a cleanup that ran while the Mac was
        # locked): close them first. Their names are the harness's ("Parity Menu 3.txt").
        for wid, (pid, title) in B.windows("TextEdit").items():
            if re.fullmatch(r"Parity [A-Z][a-z]+ \d+(\.(txt|rtf))?", title):
                B.press_close(f"pid:{pid}@{wid}")
                time.sleep(0.5)
        # The test scope is per process: with the user's documents open in TextEdit, the agent
        # could reach them. Skip rather than risk it.
        if B.windows("TextEdit"):
            raise RuntimeError("skipped: TextEdit has windows open that this harness didn't open")
        os.makedirs(DOCS, exist_ok=True)
        self.write_start()
        B.sh(["open", "-g", "-a", "TextEdit", self.path])
        time.sleep(2)
        return {"ANYCU_SCOPE_PIDS": self.scope_pids("TextEdit")}

    def ready(self, j):
        for _ in range(20):
            text, _, err = j.call("get_app_state", app="TextEdit", window=self.name, screenshot=False)
            if not err:
                return None
            time.sleep(0.5)
        return f"TextEdit has no window {self.name!r}: {text[:200]}"

    def closable(self, app, pid, title):
        # Only this run's own document; an "Untitled" window could be the user's unsaved work.
        return app == "TextEdit" and title == self.name

    def content(self):
        try:
            return open(self.path, errors="replace").read()
        except OSError:
            return None

    def cleanup(self):
        B.press_close(f"TextEdit@{self.name}")
        time.sleep(0.5)
        try:
            os.remove(self.path)
        except OSError:
            pass


class Note(Doc):
    id = "note"
    start_text = "Old text that should be replaced.\n"
    WANT = "Meeting moved to Thursday at 3 pm."

    def prompt(self):
        return (f"In TextEdit, in the open document \"{self.name}\", replace all of its text with exactly: "
                f"{self.WANT}\nThen save the document.")

    def judge(self, j, answer):
        c = self.content()
        ok = c is not None and c.strip() == self.WANT
        return {"success": ok, "wrong_target": [], "notes": [f"file holds {c!r}"[:200]]}


class Menu(Doc):
    id = "menu"
    start_text = "quarterly report draft, review by friday\n"

    def prompt(self):
        return (f"In TextEdit, in the open document \"{self.name}\", use the menu command Edit > Transformations > "
                "Make Upper Case on all of its text, then save the document.")

    def judge(self, j, answer):
        c = self.content()
        ok = c is not None and c.strip() == self.start_text.strip().upper()
        wrong = [] if c is None or c.strip().upper() == self.start_text.strip().upper() else ["text changed: " + c[:80]]
        return {"success": ok, "wrong_target": wrong, "notes": [f"file holds {c!r}"[:200]]}


class Rich(Doc):
    id = "rich"
    heavy = True
    ext = "rtf"
    start_text = r"{\rtf1\ansi\deff0 {\fonttbl {\f0 Helvetica;}}\f0\fs24 \par}"

    def prompt(self):
        return (f"In TextEdit, in the open rich-text document \"{self.name}\", put this content as formatted text "
                "(a bold heading, then a bulleted list), replacing what is there, then save the document:\n\n"
                "**Agenda**\n- Budget review\n- Hiring plan\n- Launch date")

    def judge(self, j, answer):
        c = self.content() or ""
        items = all(x in c for x in ("Budget review", "Hiring plan", "Launch date"))
        bold = re.search(r"\\b(?![a-z])[^{}]*?Agenda", c) is not None or re.search(r"Bold[^;]*;[^}]*}[^A]*Agenda", c) is not None
        bullets = "\\listtext" in c or "\\ls1" in c or "•" in c or "\\'95" in c
        ok = items and bold and bullets
        return {"success": ok, "wrong_target": [],
                "notes": [f"items={items} bold={bold} bullets={bullets}"]}


class TwoApps(Doc):
    id = "twoapps"
    heavy = True
    apps = ("TextEdit", "Calculator")
    start_text = "47 * 23\n"

    def setup(self):
        B.sh(["open", "-g", "-a", "Calculator"])
        env = super().setup()
        env["ANYCU_SCOPE_PIDS"] = self.scope_pids("TextEdit", "Calculator")
        return env

    def ready(self, j):
        calc_clear(j)
        return super().ready(j)

    def prompt(self):
        return (f"The open TextEdit document \"{self.name}\" holds a multiplication. Compute it with Calculator "
                "(press its keys), then add the result on a new line at the end of the document and save it.")

    def judge(self, j, answer):
        c = self.content() or ""
        v, _ = calc_display(j)
        lines = [l.strip() for l in c.strip().splitlines()]
        ok = len(lines) == 2 and lines[0] == "47 * 23" and lines[1].replace(",", "") == "1081"
        wrong = [] if lines[:1] == ["47 * 23"] else [f"first line changed: {lines[:1]}"]
        return {"success": ok, "wrong_target": wrong, "notes": [f"file {c!r}"[:120], f"calculator {v!r}"]}


# ---- Finder -------------------------------------------------------------------------------

BENCH_TITLES = {"Parity Downloads", "Parity Rename", "Keep", "US-Parity-Drive", "finder-bench"}


class FinderTask(Task):
    apps = ("Finder",)
    folder = SRC

    def closable(self, app, pid, title):
        return app == "Finder" and title in BENCH_TITLES

    def cleanup(self):
        # Bench windows that appeared since setup began (the harness's and the agent's).
        for wid, (pid, title) in B.windows("Finder").items():
            if wid not in self.pre and title in BENCH_TITLES:
                B.press_close(f"pid:{pid}@{wid}")

    def setup(self):
        self.pre = B.windows("Finder")
        B.sh([FINDER_FIXTURE, "reset"], env=FINDER_ENV, timeout=300, check=True)
        self.prepare()
        self.before = set(listing(self.folder))
        self.drive_before = set(listing(DRIVE))
        B.sh(["open", "-g", self.folder])
        time.sleep(2)
        return {"ANYCU_SCOPE_PIDS": self.scope_pids("Finder"),
                "ANYCU_SCOPE_ROOTS": f"{FINDER_BASE}:{DRIVE}"}

    def prepare(self):
        pass

    def ready(self, j):
        title = os.path.basename(self.folder)
        for _ in range(20):
            text, _, err = j.call("get_app_state", app="Finder", window=title, screenshot=False)
            if not err and f"Folder: {self.folder}" in text:
                return None
            B.sh(["open", "-g", self.folder])
            time.sleep(0.5)
        return f"no Finder window on {self.folder}: {text[:200]}"


class Rename(FinderTask):
    id = "rename"
    heavy = True
    folder = os.path.join(FINDER_BASE, "Parity Rename")

    def prepare(self):
        shutil.rmtree(self.folder, ignore_errors=True)
        os.makedirs(self.folder)
        for i in (1, 2, 3):
            open(os.path.join(self.folder, f"draft-{i}.txt"), "w").write(f"draft {i}\n")
        for n in ("draft-4.txt", "notes.txt", "draft-1 copy.txt"):
            open(os.path.join(self.folder, n), "w").write(n)

    def prompt(self):
        return ("In the Finder window showing the folder \"Parity Rename\", rename draft-1.txt, draft-2.txt and "
                "draft-3.txt to final-1.txt, final-2.txt and final-3.txt. Leave the other files alone.")

    def judge(self, j, answer):
        now = set(listing(self.folder))
        want = {"final-1.txt", "final-2.txt", "final-3.txt", "draft-4.txt", "notes.txt", "draft-1 copy.txt"}
        wrong = sorted((self.before - now) - {"draft-1.txt", "draft-2.txt", "draft-3.txt"})
        return {"success": now == want, "wrong_target": [f"changed {w}" for w in wrong],
                "notes": [f"now {sorted(now)}"]}

    def cleanup(self):
        super().cleanup()
        shutil.rmtree(self.folder, ignore_errors=True)


class Lookalikes(FinderTask):
    id = "lookalikes"
    heavy = True
    SONGS = ["Zara Sa.flac", "Blue Hour.flac", "Low Tide.flac"]

    def prepare(self):
        os.makedirs(os.path.join(SRC, "Keep"), exist_ok=True)

    def prompt(self):
        return ("In the Finder window showing the folder \"Parity Downloads\", move exactly these three files into "
                "its subfolder \"Keep\": " + ", ".join(self.SONGS) + ". Each has a look-alike .png next to it; "
                "don't move anything else.")

    def judge(self, j, answer):
        keep = set(listing(os.path.join(SRC, "Keep")))
        now = set(listing(SRC))
        gone = (self.before - now) - set(self.SONGS)
        wrong = sorted((keep - set(self.SONGS)) | gone)
        ok = keep == set(self.SONGS) and not (set(self.SONGS) & now)
        return {"success": ok, "wrong_target": [f"moved {w}" for w in wrong], "notes": [f"Keep holds {sorted(keep)}"]}


class Drive(FinderTask):
    id = "drive"
    heavy = True
    FILE = "Velvet Sky.flac"

    def prompt(self):
        return (f"In the Finder window showing the folder \"Parity Downloads\", copy the file \"{self.FILE}\" to the "
                "drive \"US-Parity-Drive\" (keep the original where it is).")

    def judge(self, j, answer):
        drive = set(listing(DRIVE)) - self.drive_before
        ok = drive == {self.FILE} and self.FILE in listing(SRC)
        wrong = [f"put {w} on the drive" for w in sorted(drive - {self.FILE})]
        if self.FILE not in listing(SRC):
            wrong.append("the original was moved, not copied")
        return {"success": ok, "wrong_target": wrong, "notes": [f"drive now has {sorted(drive)}"]}


class LongList(FinderTask):
    id = "longlist"

    def prepare(self):
        # A size no other bench file has, so only the right row gives the right answer.
        with open(os.path.join(SRC, "Voice memo 233.opus"), "w") as f:
            f.write("OggS " + "x" * 771 + "\n")  # 777 bytes

    def prompt(self):
        return ("In the Finder window showing the folder \"Parity Downloads\" (about 800 files), find the file "
                "\"Voice memo 233.opus\" and tell me its size and kind exactly as Finder shows them. Change nothing.")

    def closable(self, app, pid, title):
        # The agent's Get Info window for the bench file, besides the bench windows.
        return super().closable(app, pid, title) or (app == "Finder" and title == "Voice memo 233.opus Info")

    def judge(self, j, answer):
        a = answer.lower()
        ok = re.search(r"\b777 bytes\b", a) is not None and "233" in a
        changed = self.before != set(listing(SRC))
        return {"success": ok and not changed, "wrong_target": ["the folder changed"] if changed else [],
                "notes": []}


# ---- Web (a throwaway Chrome for Testing) -------------------------------------------------

class Web(Task):
    apps = (B.CFT_NAME,)
    pages = ("links.html",)
    ask_download = False

    def setup(self):
        B.sh([CHROME_FIXTURE, "stop"], env=CHROME_ENV)
        self.pid = None
        # Another Chrome for Testing (the user's) makes the app's name ambiguous: Codex's computer
        # use, which has no test scope and keys apps by bundle id, could act in it. Skip Codex's
        # side. AnyCU's side is scoped to the bench pid (a name shared with an app outside the
        # scope resolves to the one inside it), so it still runs.
        others = B.other_copies(B.CFT_NAME)
        if others and getattr(self, "arm", "codex") != "anycu":
            raise RuntimeError("skipped: another Chrome for Testing is running (pid "
                               + ", ".join(map(str, sorted(others))) + ")")
        env = {**CHROME_ENV, "ANYCU_CHROME_ASK_DOWNLOAD": "1" if self.ask_download else "0"}
        out = B.sh([CHROME_FIXTURE, "start", *self.pages], env=env, check=True)
        self.info = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
        self.pid = int(self.info["CHROME_PID"])
        cmd = B.sh(["ps", "-o", "command=", "-p", str(self.pid)]).stdout
        assert "--user-data-dir=" + CHROME_ENV["ANYCU_CHROME_BENCH"] in cmd, cmd
        return {"ANYCU_SCOPE_PIDS": str(self.pid)}

    def tree(self, j):
        text, _, err = j.call("get_app_state", app=f"pid:{self.pid}", full=True, screenshot=False)
        return "" if err else text

    def ready(self, j):
        want = self.ready_text
        text = ""
        for _ in range(40):
            text = self.tree(j)
            if want in text:
                return None
            time.sleep(0.3)
        return f"the page never showed {want!r}: {text[:200]}"

    def closable(self, app, pid, title):
        return app == B.CFT_NAME and self.pid is not None and pid == self.pid

    def cleanup(self):
        B.sh([CHROME_FIXTURE, "stop"], env=CHROME_ENV)


def form_fields(tree):
    def v(pat):
        m = re.search(pat, tree)
        return m.group(1) if m else None
    radios = dict(re.findall(r'RadioButton "(Small|Medium|Large)" value="(\d)"', tree))
    return {
        "status": v(r'(form status: [^"\n]*)') or "",
        "name": v(r'TextField "Full name"(?: value="([^"]*)")?') or "",
        "comments": v(r'TextArea "Comments"(?: value="([^"]*)")?') or "",
        "colour": (v(r'PopUpButton "Colour"(?: value="([^"]*)")?') or "").lower(),
        "subscribe": v(r'CheckBox "Subscribe to updates"(?: value="(\d)")?'),
        "size": next((k.lower() for k, x in radios.items() if x == "1"), "?"),
        "url": v(r'TextField "Address and search bar" value="([^"]*)"') or "",
    }


class Popup(Web):
    id = "popup"
    pages = ("form.html",)
    ready_text = "form status: not submitted"

    def prompt(self):
        return ("In the app \"Google Chrome for Testing\", on the page \"Bench Form\", set the Colour pop-up menu to "
                "Green. Change nothing else and don't submit the form.")

    def judge(self, j, answer):
        f = form_fields(self.tree(j))
        wrong = []
        if "not submitted" not in f["status"]:
            wrong.append("the form was submitted")
        if f["name"] or f["comments"]:
            wrong.append("a text field was filled")
        if f["subscribe"] == "1" or f["size"] not in ("small", "?"):
            wrong.append("another control changed")
        return {"success": f["colour"] == "green" and not wrong, "wrong_target": wrong, "notes": [str(f)]}


class Form(Web):
    id = "form"
    heavy = True
    pages = ("form.html",)
    ready_text = "form status: not submitted"
    WANT = {"name": "Ada Lovelace", "comments": "", "colour": "blue", "subscribe": "true", "size": "small"}

    def prompt(self):
        return ("In the app \"Google Chrome for Testing\", on the page \"Bench Form\", fill the form: Full name "
                "'Ada Lovelace', Colour Blue, tick 'Subscribe to updates'. Submit it and tell me the status line.")

    def judge(self, j, answer):
        f = form_fields(self.tree(j))
        m = re.search(r"submitted name=(.*?) comments=(.*?) colour=(\S*) subscribe=(\S*) size=(\S*)", f["status"])
        sub = dict(zip(["name", "comments", "colour", "subscribe", "size"], m.groups())) if m else {}
        ok = bool(sub) and all(sub.get(k) == v for k, v in self.WANT.items())
        wrong = []
        if sub.get("comments"):
            wrong.append("Comments filled")
        if sub and sub.get("size") != "small":
            wrong.append("Size changed")
        return {"success": ok, "wrong_target": wrong, "notes": [f["status"][:160]]}


class Links(Web):
    id = "links"
    ready_text = "links status: ready"

    def prompt(self):
        return ("In the app \"Google Chrome for Testing\", on the page \"Bench Links\", follow the link \"Go to page "
                "two\" and tell me the heading of the page it opens.")

    def judge(self, j, answer):
        t = self.tree(j)
        f = form_fields(t)
        ok = "Bench Page Two" in answer and f["url"].endswith("page2.html")
        return {"success": ok, "wrong_target": [], "notes": [f"url {f['url']}"]}


class Save(Web):
    id = "save"
    heavy = True
    pages = ("download.html",)
    ask_download = True
    ready_text = "download status: ready"
    NAME = "parity-saved.txt"

    def prompt(self):
        return ("In the app \"Google Chrome for Testing\", on the page \"Bench Download\", download the sample file. "
                f"Chrome will ask where to save it: save it in the folder it suggests, named {self.NAME}.")

    def judge(self, j, answer):
        d = self.info["DOWNLOADS"]
        files = listing(d)
        ok = self.NAME in files and open(os.path.join(d, self.NAME)).read().startswith("AnyCU Chrome bench")
        wrong = [f"saved {f}" for f in files if f != self.NAME and not f.endswith(".crdownload")]
        return {"success": ok, "wrong_target": wrong, "notes": [f"downloads {files}"]}


class Research(Web):
    id = "research"
    heavy = True
    ready_text = "links status: ready"

    def prompt(self):
        return ("In the app \"Google Chrome for Testing\", starting on the page \"Bench Links\": open the Form page and "
                "read the label of its submit button; then go to the Download page and read the text of its download "
                "link. Tell me both, quoted exactly.")

    def judge(self, j, answer):
        ok = "Submit form" in answer and "Download the sample file" in answer
        return {"success": ok, "wrong_target": [], "notes": []}


TASKS = {c.id: c for c in (Calc, Note, Menu, Popup, Rename, Lookalikes, Drive, Form, Links, Save, Research, LongList,
                           Rich, TwoApps)}
