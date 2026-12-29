"""End-to-end replay of the Finder incident: among ~800 files (.flac, .opus,
.png) select exactly some songs by name, move them to another drive, check
that the approval names them, and that no PNG is ever selected or moved.

Run:  python3 tests/e2e/test_finder.py
Needs a dev build in dist/ (scripts/build-app.sh). Uses only the scratch bench
from scripts/finder-fixture.sh (a folder on the dev disk and a small disk
image), with a test scope so the agent can't reach any other Finder folder.

Also covers each root cause of the incident:
1. a ref to a row that scrolled (recycled row view) never acts on another file;
2. clicking an already-selected row leaves exactly that row; cmd-click toggles;
3. an off-screen row is scrolled into view (or refused), never mis-clicked;
4. typing with keyboard focus on the file list is refused (no type-select jump);
5. a cross-drive move asks first, naming the files, and is checked on disk.
"""
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP, SCRATCH  # noqa: E402

FIXTURE = os.path.join(T.ROOT, "scripts/finder-fixture.sh")
BASE = os.environ.get("ANYCU_FINDER_BENCH", SCRATCH + "/finder-bench")
SRC = os.path.join(BASE, "Bench Downloads")
DEST = "/Volumes/US-Bench-Drive"
TITLE = "Bench Downloads"
SONGS = ["Zara Sa.flac", "Blue Hour.flac", "Midnight Rain.flac", "Velvet Sky.flac", "Low Tide.flac"]

times = {}


def timed(name, f):
    t = time.time()
    r = f()
    times.setdefault(name, []).append((time.time() - t) * 1000)
    return r


def finder_pid():
    out = subprocess.run(["pgrep", "-x", "Finder"], capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def ref(tree, label):
    """element_index of a row (or element) showing exactly `label`."""
    m = re.search(r"\[(\d+)\] [^\n]*\"" + re.escape(label) + r"\"", tree)
    return int(m.group(1)) if m else None


def selection_lines(text):
    return re.findall(r"Selection is now [^\n]*|Selected exactly [^\n]*|Selected: [^\n]*", text)


def main():
    view_was = T.finder_default_view()
    subprocess.run([FIXTURE, "reset"], check=True, capture_output=True)
    subprocess.run(["open", "-g", SRC])
    time.sleep(2)
    front = T.front_pid()
    fpid = finder_pid()
    scope = {"ANYCU_SCOPE_PIDS": str(fpid), "ANYCU_SCOPE_ROOTS": f"{BASE}:{DEST}"}
    proc, sock, log = T.start_headless("finder", "allow_once", scope)
    mcp = MCP(T.BRIDGE, client="claude-code", env={"ANYCU_SOCKET": sock})
    every_result = []

    front_changes = []

    def call(tool, **args):
        text, images, err = timed(tool, lambda: mcp.call(tool, **args))
        every_result.append(text)
        now = T.front_pid()
        if now != front and not front_changes:
            front_changes.append(f"after {tool}({args}): front {front} → {now}")
        return text, images, err

    try:
        # The scope hides other apps.
        text, _, err = call("get_app_state", app="TextEdit")
        T.check("test scope hides other apps", err and "No app called" in text, text[:200])

        for _ in range(20):
            text, images, err = call("get_app_state", app="Finder", window=TITLE)
            if not err:
                break
            subprocess.run(["open", "-g", SRC])
            time.sleep(0.5)
        T.check("get_app_state on the bench window", not err and "Bench Downloads" in text, text[:300])
        if 'Outline desc="list view"' not in text:
            # A folder just created opens in the user's default view; these checks read list rows.
            T.check("the header counts the items in the default view too", " view · 800 items" in text, text[:400])
        # Icon view gives elements only for the items on screen: the rest is counted and named from the folder.
        # (Found in a review, 2026-12-26: "0 matches" for the 260 voice memos.)
        view = T.finder_view(mcp, TITLE, "as Icons")
        T.check("the bench window shows icons", T.finder_shows(view, "as Icons"), T.finder_facts(view))
        r, _, err = call("find", app="Finder", text=".opus", limit=5)
        T.check("an icon view's files that aren't on screen are counted and named from the folder",
                not err and all(s in r for s in ("260 matches in Finder's window", "Voice memo 001.opus",
                                                 "without an element_index", "255 more")), f"{r[:900]}\n{T.finder_facts(view)}")
        r, _, err = call("find", app="Finder", text="zzz-nothing")
        T.check("…and a search that matches nothing there says 0, not 'at least'",
                not err and "0 matches" in r and "At least" not in r, r[:400])
        # A gallery view has a blank item at each end (802 for 800 files, macOS 27.3.1). Where the folder doesn't line up
        # with it even so, the reply must say that the rest was not searched, never a bare "0 matches".
        view = T.finder_view(mcp, TITLE, "as Gallery")
        T.check("the bench window shows the gallery", T.finder_shows(view, "as Gallery"), T.finder_facts(view))
        r, _, err = call("find", app="Finder", text=".opus", limit=5)
        T.check("a gallery view names the folder's files too, or says that what it doesn't show was not searched",
                not err and ("260 matches" in r or ("not searched" in r and "list view" in r)), r[:500])
        T.finder_list_view(mcp, TITLE)
        text, images, err = call("get_app_state", app="Finder", window=TITLE, full=True)
        # (macOS 26.7.3 on GitHub's Macs counted 801 rows here: what a failure needs to tell which row is no file.)
        rows = text[text.find('Outline desc="list view"'):].split("\n")
        facts = "\n".join([T.finder_facts(text), *rows[:4], "…", *rows[18:26],
                           f"hidden files there: {[f for f in os.listdir(SRC) if f.startswith('.')]}"])
        T.check("Finder header names the folder and its drive",
                f"Folder: {SRC}" in text and "800 items" in text, facts)
        T.check("long list shows only visible rows, with a count",
                "800 rows; only the visible rows" in text and "IMG_200.png" not in text, facts)
        T.check("a row is one line with its details", re.search(r'Row\(OutlineRow\) "Blue Hour.flac" \(', text), text[:800])
        t0 = time.time()
        call("get_app_state", app="Finder", window=TITLE, screenshot=False)
        T.check("Finder get_app_state (no screenshot) under 300 ms", True, speed=((time.time() - t0) * 1000, 300, "ms"))
        text, _, _ = call("get_app_state", app="Finder", window=TITLE, full=True)
        outline = re.search(r"\[(\d+)\] Outline desc=\"list view\"", text)
        T.check("file list found", outline, f"{text[:600]}\n{T.finder_facts(text)}")
        if not outline:
            sys.exit("No list view: the checks after this one need its rows.")  # (`finally` puts the view back.)
        lst = int(outline.group(1))

        # 4. Focus on the list: typing is refused (Finder would jump to a matching file).
        call("click", app="Finder", element_index=ref(text, "Glass Houses.flac"))
        r, _, err = call("type_text", app="Finder", text="IMG")
        T.check("typing into the file list is refused (no type-select)", err and "a list" in r, r)

        # 2. Click an already-selected row: exactly that row stays selected.
        r, _, err = call("select", app="Finder", element_index=lst, items=["Blue Hour.flac", "Glass Houses.flac", "Golden Mile.flac"])
        T.check("select three by name", not err and "Selected exactly 3 items" in r and ".png" not in r.split("\n")[0], r[:300])
        text, _, _ = call("get_app_state", app="Finder", window=TITLE)
        text, _, _ = call("get_app_state", app="Finder", window=TITLE, full=True)
        i = ref(text, "Glass Houses.flac")
        r, _, err = call("click", app="Finder", element_index=i, expect="Glass Houses.flac")
        T.check("click on an already-selected row leaves exactly that row",
                not err and "Selection is now 1 item: Glass Houses.flac" in r, r[:400])
        j = ref(text, "Golden Mile.flac")
        r, _, err = call("click", app="Finder", element_index=j, modifiers=["cmd"])
        T.check("cmd-click adds a row", not err and "Selection is now 2 items" in r and "Golden Mile.flac" in r, r[:400])
        r, _, err = call("click", app="Finder", element_index=j, modifiers=["cmd"])
        T.check("cmd-click again removes it", not err and "Selection is now 1 item: Glass Houses.flac" in r, r[:400])

        # expect= guards the target.
        r, _, err = call("click", app="Finder", element_index=ref(text, "Blue Hour.png"), expect="Blue Hour.flac")
        T.check("expect mismatch does nothing", err and "doesn't match expect" in r, r[:300])

        # 1. A ref to a row whose view gets recycled by scrolling: never another file.
        blue = ref(text, "Blue Hour.flac")
        r, _, err = call("scroll", app="Finder", element_index=lst, direction="down", pages=3)
        T.check("scroll reports visible rows", not err and "Rows " in r, r[:300])
        r, _, err = call("click", app="Finder", element_index=blue, expect="Blue Hour.flac")
        sel = selection_lines(r)
        ok = (not err and any("1 item: Blue Hour.flac" in s for s in sel)) or \
             (err and ("no longer" in r or "now shows" in r or "outside the visible" in r))
        T.check("stale ref after scrolling acts on the same file or refuses", ok, r[:400])

        # 3. An off-screen row (found by name) is scrolled into view and clicked exactly.
        r, _, err = call("find", app="Finder", text="Zara Sa")
        T.check("find reaches off-screen rows", not err and "Zara Sa.flac" in r and "Zara Sa.png" in r, r[:400])
        z = re.search(r"\[(\d+)\] Row\(OutlineRow\) \"Zara Sa.flac\"", r)
        if z:
            r, _, err = call("click", app="Finder", element_index=int(z.group(1)), expect="Zara Sa.flac")
            T.check("click on an off-screen row selects exactly that file",
                    not err and "Selection is now 1 item: Zara Sa.flac" in r, r[:400])

        # A search says how many rows match, also the ones it doesn't list: an agent that counts files reads that number.
        # (Found with a real model, 2026-12-26: "200 matches" for the 260 voice memos, and nothing said there were more.)
        r, _, err = call("find", app="Finder", text=".opus", limit=50)
        T.check("find counts every match in a long list, not only the ones it lists",
                not err and "260 matches in Finder's window" in r and "… 210 more" in r
                and r.count("Row(OutlineRow)") == 50, r[:160] + " […] " + r[-260:])
        files = len([f for f in os.listdir(SRC) if not f.startswith(".")])
        r, _, err = call("find", app="Finder", role="row", within=lst, limit=10)
        T.check("…and a search by role alone counts the list's rows that aren't on screen too",
                not err and f"{files} matches in Finder's window" in r and f"… {files - 10} more" in r, r[:160] + " […] " + r[-260:])
        r, _, err = call("find", app="Finder", text="bench", role="row", within=lst)
        T.check("a word of the folder's name doesn't match the files in it", not err and "0 matches" in r, r[:400])
        # A bulk read of the list: its names are fields, which a collected scroll never reads. It took 90 s and gave
        # dates and sizes (two runs of a real model, 2026-12-26). Now it says at once what reads a folder whole.
        t0 = time.time()
        r, _, err = call("scroll", app="Finder", element_index=lst, direction="down", collect=True)
        T.check("a collected scroll in Finder is refused at once, with find as the way",
                err and "Nothing was done" in r and "find" in r, r[:300], speed=(time.time() - t0, 5, "s"))

        # Ambiguous names change nothing.
        r, _, err = call("select", app="Finder", element_index=lst, items=["Zara Sa"])
        T.check("ambiguous name (Zara Sa.flac / Zara Sa.png) is refused", err and ("ambiguous" in r or "give the full name" in r) and "Nothing was changed" in r, r[:300])

        # 5. The incident: select exactly the songs, move them to the other drive.
        r, _, err = call("select", app="Finder", element_index=lst, items=SONGS)
        T.check("select the 5 songs by name among 800 files",
                not err and "Selected exactly 5 items" in r and all(s in r for s in SONGS), r[:500])
        T.check("no PNG in the selection", ".png" not in r.split("Changed rows")[0], r[:500])
        text, _, _ = call("get_app_state", app="Finder", window=TITLE, full=True)
        T.check("header shows the 5 selected songs", "Selected: 5 items" in text and all(s in text for s in SONGS), text[:600])
        drive = re.search(r"\[(\d+)\] Row\(OutlineRow\) \"US-Bench-Drive\"", text)
        T.check("sidebar shows the bench drive", drive, text[:1500])
        # A background drag of files can't work in Finder (a drag follows the
        # real mouse): it must fail loudly, move nothing, and say what to do.
        song_ref = next((ref(text, s) for s in SONGS if ref(text, s)), None)
        if song_ref is None:
            r, _, _ = call("find", app="Finder", text="Blue Hour.flac")
            m = re.search(r"\[(\d+)\] Row\(OutlineRow\) \"Blue Hour.flac\"", r)
            song_ref = int(m.group(1)) if m else None
        if drive and song_ref is not None:
            r, _, err = call("drag", app="Finder", from_element_index=song_ref,
                             to_element_index=int(drive.group(1)), modifiers=["cmd"])
            T.check("a background drag of files fails loudly with what to do instead",
                    err and "cmd+option+v" in r and not os.listdir(DEST) or [f for f in os.listdir(DEST) if f.startswith(".")] == os.listdir(DEST), r[:400])
        # The Finder way: copy, open the drive, Move Item Here.
        r, _, err = call("press_key", app="Finder", key="cmd+c")
        T.check("cmd+c copies exactly the 5 songs (and keeps the user's clipboard)",
                not err and "Copied 5 items" in r and "clipboard is kept" in r and ".png" not in r.split("\n")[0], r[:400])
        text, _, _ = call("get_app_state", app="Finder", window=TITLE, full=True)
        drive = re.search(r"\[(\d+)\] Row\(OutlineRow\) \"US-Bench-Drive\"", text)
        r, _, err = call("click", app="Finder", element_index=int(drive.group(1)), expect="US-Bench-Drive")
        T.check("clicking the drive in the sidebar opens it", not err and "US-Bench-Drive" in r, r[:300])
        r, _, err = call("press_key", app="Finder", key="cmd+option+v")
        moved_ok = not err
        T.check("Move Item Here moved them, checked on disk",
                not err and "Checked on disk: 5 of 5" in r and "0 still in the original folder" in r, r[:500])
        T.check("the user's clipboard was put back after the paste", "clipboard was put back" in r, r[:500])
        time.sleep(0.5)
        approvals = [l for l in open(log, errors="replace").read().splitlines() if l.startswith("[approval]")]
        move_ask = [a for a in approvals if "US-Bench-Drive" in a]
        T.check("the move asked for approval", move_ask, "\n".join(approvals[-5:]))
        T.check("the approval names every song", move_ask and all(s in move_ask[-1] for s in SONGS), (move_ask or [""])[-1])
        T.check("the approval names no PNG", move_ask and ".png" not in move_ask[-1], (move_ask or [""])[-1])
        on_drive = sorted(f for f in os.listdir(DEST) if not f.startswith("."))
        T.check("exactly the 5 songs are on the drive", on_drive == sorted(SONGS), str(on_drive))
        left = set(os.listdir(SRC))
        T.check("the songs left the bench folder (moved, not copied)", moved_ok and not any(s in left for s in SONGS), str([s for s in SONGS if s in left]))
        T.check("every PNG is still in place", sum(1 for f in left if f.endswith(".png")) == 268, str(sum(1 for f in left if f.endswith(".png"))))
        # A new folder has no rows to tell it from, and Finder's path bar is off unless the user wants it: the agent
        # knows which folder it opened, so filing into it asks nothing.
        for folder, song, by_key in (("Filed by key", SONGS[0], True), ("Filed by click", SONGS[1], False)):
            os.mkdir(os.path.join(DEST, folder))
            end = time.time() + 6
            text = ""
            while f'"{folder}"' not in text and time.time() < end:
                time.sleep(0.3)
                text, _, _ = call("get_app_state", app="Finder", full=True)
            files_list = int(re.search(r"\[(\d+)\] Outline desc=\"list view\"", text).group(1))
            questions = open(log, errors="replace").read().count("\n[approval]")
            call("select", app="Finder", element_index=files_list, items=[song])
            call("press_key", app="Finder", key="cmd+c")
            if by_key:
                call("select", app="Finder", element_index=files_list, items=[folder])
                call("press_key", app="Finder", key="cmd+down")
            else:
                call("click", app="Finder", element_index=ref(text, folder), expect=folder, click_count=2)
            r, _, err = call("press_key", app="Finder", key="cmd+option+v")
            # The call itself waits 10 s for Finder's copy to the other drive; a slow Mac gets that long again, twice.
            there, end = os.path.join(DEST, folder, song), time.time() + 10 * (T.PATIENCE - 1)
            while not os.path.exists(there) and time.time() < end:
                time.sleep(0.2)
            asked = open(log, errors="replace").read().count("\n[approval]") - questions
            T.check(f"a file goes into a new empty folder without a question ({folder})",
                    not err and not asked and os.path.exists(there), f"{asked} questions; {r[:400]}")
            call("press_key", app="Finder", key="cmd+up")
        T.check("no result ever reported a PNG selected",
                not any(".png" in s for t in every_result for s in selection_lines(t)),
                "; ".join(s for t in every_result for s in selection_lines(t) if ".png" in s))
        T.check("front app never changed", T.front_pid() == front and not front_changes, "; ".join(front_changes) or f"{front} → {T.front_pid()}")
        # An agent closes a window of its own and says what should be gone: the check then has no window to look in.
        # Its input went out, so the result must not also say that nothing was done (a real model, 2026-12-26).
        # (Whichever window the agent has by now: the one open_window gives it, or the bench's, which shows the drive too.)
        ow, _, _ = call("open_window", app="Finder", path=DEST)
        r, _, err = call("press_key", app="Finder", key="cmd+w", expect_gone="US-Bench-Drive")
        T.check("closing its own window with expect_gone doesn't say that nothing was done",
                "The window closed" in r and "couldn't be checked" in r and "Nothing was done" not in r,
                f"open_window: {ow[:160]} | {r}")
    finally:
        try:
            # The bench's window went to the drive, or was closed, on the way: the view is chosen in one on the bench.
            if T.finder_default_view() != view_was and \
                    mcp.call("get_app_state", app="Finder", window=TITLE, screenshot=False)[2]:
                mcp.call("open_window", app="Finder", path=SRC)
        except Exception:
            pass
        T.finder_restore_view(mcp, TITLE, view_was)
        try:
            text, _, _ = mcp.call("get_app_state", app="Finder", window=TITLE, full=True)
            m = re.search(r"\[(\d+)\] Button\(CloseButton\)", text)
            if m:
                mcp.call("click", app="Finder", element_index=int(m.group(1)))
        except Exception:
            pass
        mcp.close()
        proc.terminate()
        subprocess.run([FIXTURE, "down"], capture_output=True)

    for k, v in sorted(times.items()):
        v = sorted(v)
        print(f"  {k}: n={len(v)} median {v[len(v) // 2]:.0f} ms, max {v[-1]:.0f} ms")
    failed = [r for r in T.results if not r[1]]
    print(f"\n{len(T.results) - len(failed)}/{len(T.results)} passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
