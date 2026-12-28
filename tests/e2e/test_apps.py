"""Real apps: read, scroll, type and click in apps beyond the benches,
on scratch documents only, or in apps that hold no personal data. Results go to the console
and to tests/e2e/results/apps-<time>.json.

Run:  python3 tests/e2e/test_apps.py [app …]
Needs a dev build in dist/. Each app runs in a headless runtime scoped to that app's process.
Document apps open a scratch file made here (in $ANYCU_DEV_SCRATCH) and type only into it; other
apps are only read and get one click on a named, harmless control. Apps that were not running
are quit afterwards (by pid); for apps that were running, only the scratch document's window
is closed. Apps can bring themselves to the front at launch: run on an idle Mac.

Never used here: apps with the user's data (Mail, Notes, Messages, Calendar, Contacts,
Photos, Safari and other browsers with the user's profile, Obsidian, Music…).
"""
import datetime
import json
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
from mcp_client import MCP  # noqa: E402
from mcp_client import SCRATCH as DEV  # noqa: E402

SCRATCH = os.path.join(DEV, "apps-bench")
RESULTS = os.path.join(os.path.dirname(__file__), "results")

# name: (process name, scratch file or None, text to type or None, label of a harmless control to click)
APPS = {
    "Preview": ("Preview", "sample.png", None, None),
    "Pages": ("Pages", "pages-doc.txt", "AnyCU typed this", None),
    "Numbers": ("Numbers", "numbers-sheet.csv", None, None),
    "Microsoft Word": ("Microsoft Word", "word-doc.rtf", "AnyCU typed this", None),
    "Microsoft Excel": ("Microsoft Excel", "excel-sheet.csv", None, None),
    "LibreOffice": ("soffice", "libre-doc.txt", "AnyCU typed this", None),
    "Zed": ("zed", "zed-file.txt", None, None),
    "Font Book": ("Font Book", None, None, None),
    "Dictionary": ("Dictionary", None, None, None),
    "Chess": ("Chess", None, None, None),
    "Grapher": ("Grapher", None, None, None),
    "Clock": ("Clock", None, None, None),
}


def make_files():
    os.makedirs(SCRATCH, exist_ok=True)
    lines = "\n".join(f"Line {i}: scratch text for AnyCU's app test." for i in range(1, 120))
    for name in ("pages-doc.txt", "libre-doc.txt", "zed-file.txt"):
        open(os.path.join(SCRATCH, name), "w").write(lines + "\n")
    open(os.path.join(SCRATCH, "word-doc.rtf"), "w").write(
        r"{\rtf1\ansi\deff0{\fonttbl{\f0 Helvetica;}}\f0\fs24 " + r"\par ".join(lines.splitlines()) + "}")
    rows = "\n".join(f"{i},item {i},{i * 3}" for i in range(1, 200))
    for name in ("numbers-sheet.csv", "excel-sheet.csv"):
        open(os.path.join(SCRATCH, name), "w").write("n,name,value\n" + rows + "\n")
    # A PNG drawn with the screencapture of nothing: use sips to make a blank image.
    png = os.path.join(SCRATCH, "sample.png")
    if not os.path.exists(png):
        subprocess.run(["sips", "-s", "format", "png", "/System/Library/Desktop Pictures/.thumbnails/Sequoia.heic",
                        "--out", png], capture_output=True)
        if not os.path.exists(png):
            subprocess.run(["sips", "-z", "600", "800", "-s", "format", "png",
                            "/System/Applications/Calculator.app/Contents/Resources/AppIcon.icns", "--out", png],
                           capture_output=True)


def pids(proc):
    return [int(x) for x in subprocess.run(["pgrep", "-x", proc], capture_output=True, text=True).stdout.split()]


def run_app(name, spec):
    proc, file, typed, click_label = spec
    rec = {"app": name}
    was_running = bool(pids(proc))
    args = ["open", "-g", "-a", name] + ([os.path.join(SCRATCH, file)] if file else [])
    if subprocess.run(args, capture_output=True).returncode != 0:
        rec["error"] = "not installed or would not open"
        return rec
    for _ in range(40):
        if pids(proc):
            break
        time.sleep(0.5)
    time.sleep(4)
    ps = pids(proc)
    if not ps:
        rec["error"] = "did not start"
        return rec
    runtime, sock, _ = T.start_headless("apps", "deny", {"ANYCU_SCOPE_PIDS": ",".join(map(str, ps))})
    mcp = MCP(T.BRIDGE, client="apps-test", env={"ANYCU_SOCKET": sock})
    q = f"pid:{ps[0]}"
    window = {"window": os.path.splitext(file)[0]} if file else {}
    try:
        t0 = time.time()
        # Document apps: only the scratch document's window, never another one (it could be
        # the user's document).
        for _ in range(10):
            text, images, err = mcp.call("get_app_state", app=q, **window)
            if not err:
                break
            time.sleep(1)
        rec["read_ms"] = round((time.time() - t0) * 1000)
        rows = len(re.findall(r"^\s*\[\d+\]", text, re.M))
        rec["read"] = not err and rows >= 5
        rec["rows"] = rows
        rec["screenshot"] = bool(images)
        if err:
            rec["read_error"] = text[:200]
            return rec
        # Scroll: the first scroll area, down a page.
        m = re.search(r"\[(\d+)\] (?:ScrollArea|ScrollBar|Table|Outline|List|TextArea|WebArea)", text)
        if m:
            r, _, e = mcp.call("scroll", app=q, element_index=int(m.group(1)), direction="down", pages=1)
            rec["scroll"] = not e
            rec["scroll_result"] = r[:160]
        else:
            rec["scroll"] = None
        # Type: only into the scratch document's text.
        if typed:
            area = re.search(r"\[(\d+)\] (?:TextArea|TextField)[^\n]*", text)
            if area:
                r, _, e = mcp.call("type_text", app=q, element_index=int(area.group(1)), text=" " + typed)
                rec["type"] = not e and ("Verified" in r or typed in r)
                rec["type_result"] = r[:200]
            else:
                rec["type"] = None
        # Click: a named harmless control.
        if click_label:
            b = re.search(r"\[(\d+)\] [^\n]*\"" + re.escape(click_label) + "\"", text)
            if b:
                r, _, e = mcp.call("click", app=q, element_index=int(b.group(1)))
                rec["click"] = not e
                rec["click_result"] = r[:160]
        # find: whole-window search.
        r, _, e = mcp.call("find", app=q, text="a")
        rec["find"] = not e
    finally:
        mcp.close()
        runtime.terminate()
        if not was_running:
            for p in pids(proc):
                subprocess.run(["kill", str(p)])
        elif file:
            # Close only the scratch document's window (by its title), answering "Don't Save".
            cli = [os.path.join(T.ROOT, "scripts/anycu.sh"), "cli"]
            w = f"{name}@{os.path.splitext(file)[0]}"
            tree = subprocess.run(cli + ["tree", w, "400"], capture_output=True, text=True).stdout
            m = re.search(r"\[(\d+)\] Button\(CloseButton\)", tree)
            if m:
                subprocess.run(cli + ["press", w, m.group(1)], capture_output=True)
                time.sleep(1)
                tree = subprocess.run(cli + ["tree", w, "400"], capture_output=True, text=True).stdout
                d = re.search(r"\[(\d+)\] Button \"(?:Delete|Don.t Save)\"", tree)
                if d:
                    subprocess.run(cli + ["press", w, d.group(1)], capture_output=True)
    return rec


def main():
    only = sys.argv[1:]
    make_files()
    front = T.front_pid()
    out = []
    for name, spec in APPS.items():
        if only and name not in only:
            continue
        rec = run_app(name, spec)
        out.append(rec)
        ok = rec.get("read") and rec.get("scroll") is not False and rec.get("type") is not False
        print(("PASS " if ok else "FAIL ") + name + "  " + json.dumps({k: v for k, v in rec.items() if k != "app"})[:400])
        if front and T.front_pid() != front:
            subprocess.run(["osascript", "-l", "JavaScript", "-e",
                            f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({front})'
                            '.activateWithOptions(0)'], capture_output=True)
    os.makedirs(RESULTS, exist_ok=True)
    path = os.path.join(RESULTS, f"apps-{datetime.datetime.now():%Y%m%d-%H%M%S}.json")
    json.dump(out, open(path, "w"), indent=1)
    passed = sum(1 for r in out if r.get("read") and r.get("scroll") is not False and r.get("type") is not False)
    print(f"\n{passed}/{len(out)} passed\nresults: {path}")


if __name__ == "__main__":
    main()
