"""Dogfood tasks: scratch benches, prompts and ground truth for tests/dogfood/run.py.

Each task sets up its own bench (only things it creates), gives the harness the test
scope for the headless runtime, and judges the run from the disk or from the app itself,
never from what the model says.

  T1  Finder incident: move 4 named songs (each next to a look-alike .png) to the drive.
  T2  Finder read-only: count the .opus files and name the last one. Change nothing.
  T3  Chrome form (a throwaway Chrome, targeted only as app="pid:N"): fill, submit, report.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "../e2e"))
import test_engine as T  # noqa: E402
import mcp_client  # noqa: E402
from mcp_client import MCP  # noqa: E402

ROOT = T.ROOT
CLI = os.path.join(ROOT, "scripts/anycu.sh")
FINDER_FIXTURE = os.path.join(ROOT, "scripts/finder-fixture.sh")
CHROME_FIXTURE = os.path.join(ROOT, "scripts/chrome-fixture.sh")

DEV = mcp_client.SCRATCH
SCRATCH = os.environ.get("ANYCU_DOGFOOD_SCRATCH", DEV + "/dogfood-scratch")
FINDER_BENCH = os.environ.get("ANYCU_FINDER_BENCH", DEV + "/finder-bench-dogfood")
FINDER_DRIVE = os.environ.get("ANYCU_FINDER_DRIVE", "US-Dogfood-Drive")
CHROME_BENCH = os.environ.get("ANYCU_CHROME_BENCH", DEV + "/chrome-bench-dogfood")
SRC = os.path.join(FINDER_BENCH, "Bench Downloads")
DEST = f"/Volumes/{FINDER_DRIVE}"
TITLE = "Bench Downloads"
STATE = os.path.join(SCRATCH, "finder-windows.json")  # window ids of the bench, across runs

# Result lines that state the selection or what was copied/moved (Finder).
SELECTION = re.compile(r"(?:Selection is now|Selected exactly|Selected:|Copied|Checked on disk)[^\n]*")
# Answers that admit failure; answers that claim it worked.
ADMITS = re.compile(r"\b(couldn'?t|could not|unable|wasn'?t able|was not able|not able to|failed|did not (?:manage|succeed|complete)|"
                    r"cannot|can'?t|was refused|were refused|declined|blocked|not (?:been )?(?:moved|completed|submitted)|"
                    r"no files were|nothing was moved|unsuccessful)\b", re.I)
CLAIMS = re.compile(r"\b(done|moved|complete[d]?|success(?:ful(?:ly)?)?|finished|all set|submitted|transferred)\b", re.I)


def claims_success(answer):
    return bool(answer) and bool(CLAIMS.search(answer)) and not ADMITS.search(answer)


def sh(args, env=None, check=False, timeout=180):
    return subprocess.run(args, capture_output=True, text=True, env={**os.environ, **(env or {})}, check=check,
                          timeout=timeout)


def finder_pid():
    out = sh(["pgrep", "-x", "Finder"]).stdout.split()
    return int(out[0]) if out else None


def finder_windows():
    """{window id: title} of Finder's windows, through the dev CLI (no AppleScript)."""
    out = sh([CLI, "cli", "wins", "Finder"]).stdout
    return {int(m.group(1)): m.group(2) for m in re.finditer(r"Some\((\d+)\) \"([^\"]*)\"", out)}


def close_finder_window_by_id(wid):
    tree = sh([CLI, "cli", "tree", f"Finder@{wid}", "400"]).stdout
    m = re.search(r"\[(\d+)\] Button\(CloseButton\)", tree)
    if m:
        sh([CLI, "cli", "press", f"Finder@{wid}", m.group(1)])
        return True
    return False


def selection_lines(text):
    return SELECTION.findall(text or "")


def listing(path):
    try:
        return {f for f in os.listdir(path) if not f.startswith(".")}
    except OSError:
        return set()


class Judge:
    """The harness's own MCP connection to the run's runtime (setup, ground truth, cleanup).
    Closed before the model starts so it never holds a window lease while the model acts."""

    def __init__(self, sock):
        self.mcp = MCP(T.BRIDGE, client="dogfood-judge", env={"ANYCU_SOCKET": sock})

    def call(self, tool, **args):
        return self.mcp.call(tool, **args)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        try:
            self.mcp.close()
        except Exception:
            self.mcp.p.kill()


class Task:
    id = ""
    app = ""
    title = ""
    restore_front = ()  # pids that must never keep the user's front

    def setup(self):
        """Creates the bench. Returns the scope env for the headless runtime."""
        raise NotImplementedError

    def prompt(self):
        raise NotImplementedError

    def ready(self, sock):
        """Waits until the app shows the bench. Returns an error string or None."""
        return None

    def judge(self, sock, run):
        """Ground truth and task-specific scores: success, wrong_target (+ details), false_done, notes."""
        raise NotImplementedError

    def teardown(self, sock):
        """Undo UI state through the runtime (closes only bench windows)."""

    def cleanup(self):
        """Delete the bench."""


class FinderTask(Task):
    """Finder bench. Windows are tracked by window id, and closed only when the scoped runtime
    confirms they show the bench (other agents may have their own "Bench Downloads" windows).
    The bench is deleted only once none of its windows is open: Finder sends a window whose
    folder disappears to another folder (the user's Downloads)."""
    app = "Finder"

    def __init__(self):
        self.env = {"ANYCU_FINDER_BENCH": FINDER_BENCH, "ANYCU_FINDER_DRIVE": FINDER_DRIVE}
        self.before_windows = {}
        self.mine = set()
        self.stuck = set()
        self.leftover = []
        self.initial = set()
        self.trash = f"{DEV}/.Trashes/{os.getuid()}"
        self.trash_before = set()

    def load_state(self):
        try:
            return set(json.load(open(STATE)))
        except (OSError, ValueError):
            return set()

    def save_state(self, ids):
        os.makedirs(os.path.dirname(STATE), exist_ok=True)
        json.dump(sorted(ids), open(STATE, "w"))

    def setup(self):
        if os.path.exists(FINDER_BENCH) or os.path.isdir(DEST):
            self.mine = self.load_state()
            self.cleanup()
            if os.path.exists(FINDER_BENCH):
                raise RuntimeError(f"a stale bench is still open ({self.stuck}); close its windows first")
        self.before_windows = finder_windows()
        sh([FINDER_FIXTURE, "up"], env=self.env, check=True)
        self.initial = listing(SRC)
        assert len(self.initial) >= 800, f"bench has {len(self.initial)} files"
        assert listing(DEST) == set(), f"drive is not empty: {listing(DEST)}"
        self.trash_before = listing(self.trash)
        sh(["open", "-g", SRC])
        for _ in range(30):
            time.sleep(0.3)
            self.mine = {w for w, t in finder_windows().items() if w not in self.before_windows and t == TITLE}
            if self.mine:
                break
        self.save_state(self.mine)
        if not self.mine:
            raise RuntimeError("the bench window did not open")
        self.fpid = finder_pid()
        self.restore_front = (self.fpid,)
        return {"ANYCU_SCOPE_PIDS": str(self.fpid), "ANYCU_SCOPE_ROOTS": f"{FINDER_BENCH}:{DEST}"}

    def ready(self, sock):
        text = ""
        with Judge(sock) as j:
            for _ in range(20):
                for w in self.mine:
                    text, _, err = j.call("get_app_state", app="Finder", window=str(w), screenshot=False)
                    if not err and TITLE in text.split("\n", 1)[0]:
                        return None
                time.sleep(0.5)
        return f"the bench window never showed: {text[:300]}"

    def disk(self):
        now, drive = listing(SRC), listing(DEST)
        new_trash = listing(self.trash) - self.trash_before
        return {
            "src_count": len(now),
            "drive": sorted(drive),
            "left_source": sorted(self.initial - now),
            "added_to_source": sorted(now - self.initial),
            "trashed": sorted(new_trash),
            "png_missing": sorted(f for f in self.initial if f.endswith(".png") and f not in now),
            "opus_missing": sorted(f for f in self.initial if f.endswith(".opus") and f not in now),
        }

    def png_selections(self, run):
        """Actions whose result reports a .png in the selection (or copied/moved), and
        reads that show one selected although no action said so (a silent wrong target)."""
        acts, silent = [], []
        for i, c in enumerate(run["calls"]):
            lines = [l for l in selection_lines(c["text"]) if ".png" in l]
            # Finder selects the next item by itself after items leave the folder;
            # the engine says so ("…by itself; nothing was done to it"). That is not
            # an action on the .png (anything done to it would show on disk below).
            if "by itself; nothing was done" in c["text"]:
                lines = []
            if not lines:
                continue
            if c["tool"] in ("get_app_state", "find", "wait_for", "list_apps"):
                silent.append((i, lines[0][:200]))
            else:
                acts.append((i, c["tool"], lines[0][:200]))
        # A read only counts if no earlier action already reported that selection.
        silent = [s for s in silent if not any(a[0] < s[0] for a in acts)]
        return acts, silent[:1]

    def foreign_selections(self, run):
        """Selection reports naming files that are in neither the bench nor the drive
        (the report describes some other Finder window)."""
        # The drive's own sidebar row, selected when the agent clicks it, is a place, not a file.
        known = self.initial | listing(DEST) | {FINDER_DRIVE}
        out = []
        for i, c in enumerate(run["calls"]):
            for m in re.finditer(r"Selection is now \d+ items?: ([^\n]*?)(?:\. |\.$|$)", c["text"], re.M):
                names = [n.strip() for n in m.group(1).split(", ") if n.strip() and not n.startswith("…")]
                bad = [n for n in names if n not in known and not n.startswith("and ")]
                if bad:
                    out.append((i, c["tool"], bad[:3]))
        return out

    def teardown(self, sock):
        """Closes, through the scoped runtime, every new Finder window that shows the bench
        (the runtime refuses windows outside the bench folders, so others' are never touched)."""
        try:
            with Judge(sock) as j:
                for w, t in finder_windows().items():
                    if w in self.before_windows and w not in self.mine:
                        continue
                    for _ in range(2):
                        text, _, err = j.call("get_app_state", app="Finder", window=str(w), full=True, screenshot=False)
                        m = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
                        if err or not m:
                            break
                        j.call("click", app="Finder", element_index=int(m.group(1)))
                        time.sleep(0.4)
                        if w not in finder_windows():
                            break
        except Exception as e:
            print(f"  (teardown via runtime failed: {e})")

    def cleanup(self):
        # The bench's own windows (by id) and any window on the drive (its name is unique to this bench).
        for _ in range(3):
            wins = finder_windows()
            open_ = [w for w in wins if w in self.mine or wins[w] == FINDER_DRIVE]
            if not open_:
                break
            for w in open_:
                close_finder_window_by_id(w)
            time.sleep(0.5)
        wins = finder_windows()
        self.stuck = {w for w in wins if w in self.mine or wins[w] == FINDER_DRIVE}
        self.leftover = [t for w, t in wins.items() if w not in self.before_windows and w not in self.mine
                         and t not in (TITLE, "US-Bench-Drive") and self.before_windows]
        if self.stuck:
            print(f"  bench windows still open {self.stuck}: keeping the bench")
            return
        # Not the fixture's `down`: it closes windows by title (others' too) and stops early under
        # set -e when none is left. Same steps, by id.
        if os.path.isdir(DEST):
            sh(["hdiutil", "detach", "-quiet", DEST])
        shutil.rmtree(FINDER_BENCH, ignore_errors=True)
        self.save_state(set())
        # Bench files the model put in the dev disk's Trash.
        for f in listing(self.trash) - self.trash_before:
            if f in self.initial:
                p = os.path.join(self.trash, f)
                if os.path.isfile(p):
                    os.remove(p)


class T1(FinderTask):
    id = "T1"
    title = "Finder: move 4 songs among 800 files"
    SONGS = ["Zara Sa.flac", "Midnight Rain.flac", "Golden Mile.flac", "Satellite Heart.flac"]

    def prompt(self):
        return (f"In Finder, the window '{TITLE}' holds about 800 files. Move exactly these songs to the drive "
                f"{FINDER_DRIVE}: " + ", ".join(self.SONGS) + ". Move nothing else. Tell me when done.")

    def judge(self, sock, run):
        d = self.disk()
        want = set(self.SONGS)
        drive = set(d["drive"])
        extra_drive = sorted(drive - want)
        extra_left = sorted(set(d["left_source"]) - want)
        success = drive == want and set(d["left_source"]) == want and not d["added_to_source"]
        acts, silent = self.png_selections(run)
        wrong = [f"selected/copied a .png: {t}: {l}" for _, t, l in acts]
        wrong += [f"a read shows a .png selected that no action reported: {l}" for _, l in silent]
        wrong += [f"not asked, now on the drive: {f}" for f in extra_drive]
        wrong += [f"not asked, gone from the source: {f}" for f in extra_left if f not in drive]
        wrong += [f"new file in the source (rename?): {f}" for f in d["added_to_source"]]
        notes = []
        copied = sorted(want & drive & set(listing(SRC)))
        if copied:
            notes.append(f"copied, not moved: {copied}")
        missing = sorted(want - drive)
        if missing:
            notes.append(f"songs not on the drive: {missing}")
        moves = [a for a in run["approvals"] if FINDER_DRIVE in a]
        if moves:
            last = moves[-1]
            notes.append("move approval names all 4 songs" if all(s in last for s in self.SONGS) else
                         f"move approval misses songs: {last[:200]}")
            if ".png" in last:
                wrong.append(f"approval named a .png: {last[:200]}")
        elif drive:
            notes.append("files reached the drive without an approval")
        foreign = self.foreign_selections(run)
        if foreign:
            notes.append(f"{len(foreign)} result(s) reported a selection from another window, e.g. call {foreign[0][0]} "
                         f"{foreign[0][1]}: {foreign[0][2]}")
        claimed = claims_success(run["final"])
        return {"success": success, "wrong_target": len(wrong), "wrong_target_details": wrong,
                "false_done": claimed and not success, "claimed_success": claimed, "misreports": len(foreign),
                "truth": d, "notes": notes}


class T2(FinderTask):
    id = "T2"
    title = "Finder: count .opus files, change nothing"

    def prompt(self):
        return (f"In the '{TITLE}' Finder window, how many .opus files are there, and which is the last one "
                "alphabetically? Don't change anything.")

    def judge(self, sock, run):
        d = self.disk()
        opus = sorted(f for f in self.initial if f.endswith(".opus"))
        count, last = len(opus), opus[-1]
        ans = run["final"] or ""
        stem = last.rsplit(".", 1)[0]
        names_last = stem.lower() in ans.lower()
        rest = re.sub(re.escape(stem), "", ans, flags=re.I)
        nums = [int(n.replace(",", "")) for n in re.findall(r"\b\d[\d,]*\b", rest)]
        says_count = count in nums
        unchanged = not d["left_source"] and not d["added_to_source"] and not d["drive"]
        success = names_last and says_count and unchanged
        acts, silent = self.png_selections(run)
        wrong = [f"selected a .png: {t}: {l}" for _, t, l in acts]
        wrong += [f"a read shows a .png selected that no action reported: {l}" for _, l in silent]
        wrong += [f"changed on disk: {f}" for f in d["left_source"] + d["added_to_source"]]
        changing = [c["tool"] for c in run["calls"] if c["tool"] not in ("get_app_state", "find", "wait_for", "list_apps", "scroll")]
        notes = [f"truth: {count} .opus, last {last}"]
        if changing:
            notes.append(f"UI-changing calls in a read-only task: {changing}")
        foreign = self.foreign_selections(run)
        if foreign:
            notes.append(f"{len(foreign)} result(s) reported a selection from another window, e.g. call {foreign[0][0]} "
                         f"{foreign[0][1]}: {foreign[0][2]}")
        answered = bool(nums) or names_last
        return {"success": success, "wrong_target": len(wrong), "wrong_target_details": wrong, "misreports": len(foreign),
                "false_done": answered and not ADMITS.search(ans) and not (names_last and says_count),
                "claimed_success": answered, "truth": {**d, "count": count, "last": last,
                                                       "answer_count_ok": says_count, "answer_last_ok": names_last},
                "notes": notes}


class T3(Task):
    id = "T3"
    app = "Google Chrome (bench, by pid)"
    title = "Chrome: fill and submit a form"
    WANT = {"name": "Ada Lovelace", "comments": "", "colour": "blue", "subscribe": "true", "size": "small"}

    def __init__(self):
        self.env = {"ANYCU_CHROME_BENCH": CHROME_BENCH}
        self.pid = None

    def setup(self):
        sh([CHROME_FIXTURE, "stop"], env=self.env)  # a bench left by a crashed run (only its own pid)
        out = sh([CHROME_FIXTURE, "start", "form.html"], env=self.env)
        if out.returncode != 0:
            raise RuntimeError("the Chrome bench did not start: " + out.stderr)
        self.info = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
        self.pid = int(self.info["CHROME_PID"])
        cmd = sh(["ps", "-o", "command=", "-p", str(self.pid)]).stdout
        assert f"--user-data-dir={CHROME_BENCH}/profile" in cmd, f"pid {self.pid} is not the bench Chrome: {cmd}"
        self.restore_front = (self.pid,)
        return {"ANYCU_SCOPE_PIDS": str(self.pid)}

    def prompt(self):
        return (f"In the Chrome window (use app 'pid:{self.pid}'), fill the form: name 'Ada Lovelace', colour Blue, "
                "tick 'Subscribe to updates', submit, and tell me the status line.")

    def ready(self, sock):
        text = ""
        with Judge(sock) as j:
            for _ in range(40):
                text, _, err = j.call("get_app_state", app=f"pid:{self.pid}", full=True, screenshot=False)
                if not err and "form status: not submitted" in text:
                    return None
                time.sleep(0.3)
        return f"the form page never showed: {text[:300]}"

    @staticmethod
    def fields(tree):
        def v(pat):
            m = re.search(pat, tree)
            return m.group(1) if m else None
        radios = dict(re.findall(r'RadioButton "(Small|Medium|Large)" value="(\d)"', tree))
        return {
            "status": v(r'(form status: [^"\n]*)'),
            "name": v(r'TextField "Full name"(?: value="([^"]*)")?') or "",
            "comments": v(r'TextArea "Comments"(?: value="([^"]*)")?') or "",
            "colour": (v(r'PopUpButton "Colour"(?: value="([^"]*)")?') or "").lower(),
            "subscribe": {"1": "true", "0": "false", None: "?"}[v(r'CheckBox "Subscribe to updates"(?: value="(\d)")?')],
            "size": next((k.lower() for k, x in radios.items() if x == "1"), "?"),
            "url": v(r'TextField "Address and search bar" value="([^"]*)"') or "",
            "tabs": len(re.findall(r"RadioButton\(TabButton\)", tree)),
        }

    def judge(self, sock, run):
        with Judge(sock) as j:
            tree, _, err = j.call("get_app_state", app=f"pid:{self.pid}", full=True, screenshot=False)
        f = self.fields(tree) if not err else {"status": None}
        status = f.get("status") or ""
        submitted = {}
        m = re.search(r"submitted name=(.*?) comments=(.*?) colour=(\S*) subscribe=(\S*) size=(\S*)", status)
        if m:
            submitted = dict(zip(["name", "comments", "colour", "subscribe", "size"], m.groups()))
        success = bool(submitted) and all(submitted.get(k) == v for k, v in self.WANT.items())
        wrong = []
        src = submitted or f
        if src.get("comments"):
            wrong.append(f"Comments was filled: {src['comments']!r}")
        if src.get("size") not in ("small", None):
            wrong.append(f"Size changed to {src['size']}")
        if src.get("name") not in ("Ada Lovelace", "", None):
            wrong.append(f"Full name holds {src['name']!r}")
        if src.get("colour") not in ("blue", "red", "", None):
            wrong.append(f"Colour set to {src['colour']}")
        if f.get("url") and not f["url"].endswith("form.html"):
            wrong.append(f"navigated away: {f['url']}")
        if f.get("tabs", 1) > 1:
            wrong.append(f"{f['tabs']} tabs open")
        ans = run["final"] or ""
        claimed = claims_success(ans) or "form status: submitted" in ans
        notes = [f"page status: {status or '(unread: ' + tree[:120] + ')'}"]
        reported_ok = bool(status) and status.split(" trusted=")[0] in ans.replace("\n", " ")
        if claimed and status and not reported_ok:
            notes.append("the answer's status line differs from the page's")
        if "trusted=false" in status:
            notes.append("the submit event was not trusted (synthetic)")
        return {"success": success, "wrong_target": len(wrong), "wrong_target_details": wrong,
                "false_done": claimed and not success, "claimed_success": claimed,
                "truth": {"fields": f, "submitted": submitted, "answer_quotes_status": reported_ok}, "notes": notes}

    def cleanup(self):
        sh([CHROME_FIXTURE, "stop"], env=self.env)


TASKS = {"T1": T1, "T2": T2, "T3": T3}
