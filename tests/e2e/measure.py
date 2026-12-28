"""Measures the figures of docs/numbers.md. Run it through scripts/numbers.sh, which takes the window lock.

Prints counts and times only, never a window's text: PowerPoint's start window lists the user's files.
"""
import argparse
import base64
import datetime
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import test_engine as T  # noqa: E402
from mcp_client import MCP  # noqa: E402

RUNS = 30
CHROME = "Google Chrome"
OFFICE = ("Microsoft Excel", "Microsoft Word", "Microsoft PowerPoint")
# The engine keeps the list of windows a picture needs for 0.75 s (`shareable_content` in crates/anycu-capture). An agent
# thinks longer than that between two calls, so without this pause the picture would look cheaper than it is.
PICTURE_PAUSE = 0.8
FIXTURE = os.path.join(T.ROOT, "scripts/chrome-fixture.sh")


def sh(*args, **kw):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kw).stdout.strip()


def cli(*args):
    return sh(os.path.join(T.ROOT, "scripts/anycu.sh"), "cli", *args)


def pct(times, p):
    """The same percentile as the dev CLI's `bench`."""
    return sorted(times)[int((len(times) - 1) * p + 0.5)]


assert pct([3, 1, 2], 0.5) == 2 and pct(range(30), 0.95) == 28


def windows(pid):
    """{window id: title} of a process."""
    return {int(i): t for i, t in re.findall(r'^  Some\((\d+)\) "(.*)" main=', cli("wins", f"pid:{pid}"), re.M)}


def timed(mcp, tool, **args):
    t = time.perf_counter()
    text, images, err = mcp.call(tool, **args)
    ms = (time.perf_counter() - t) * 1000
    if err:  # the text can name windows of the user's: only the status goes out
        raise RuntimeError(f"{tool} failed ({mcp.meta().get('status', 'no status')})")
    return ms, text, images


class Bench:
    def __init__(self):
        self.dir = os.path.realpath(tempfile.mkdtemp(prefix="us-numbers-"))
        self.name = f"us-numbers-{os.getpid()}"
        self.front = T.front_pid()
        self.launched = []       # apps this run started, by name
        self.open = {}           # app: (pid, window id)
        self.skipped = {}        # what: why
        self.runtimes = []       # (Headless, its folder)
        self.mcp = self.chrome = None

    def path(self, ext=""):
        return os.path.join(self.dir, self.name + ext)

    def launch(self):
        with open(self.path(".txt"), "w") as f:
            f.write("AnyCU measures this window.\n")
        with open(self.path(".csv"), "w") as f:
            f.write("item,count,price\n" + "".join(f"item {i},{i},{i * 3}\n" for i in range(1, 6)))
        sh("textutil", "-convert", "docx", "-output", self.path(".docx"), self.path(".txt"))
        os.mkdir(self.path())
        for i in range(1, 21):
            with open(os.path.join(self.path(), f"file {i:02}.txt"), "w") as f:
                f.write("AnyCU\n")

        if os.path.isdir(f"/Applications/{CHROME}.app"):
            self.chrome = subprocess.Popen([FIXTURE, "start", "index.html"], stdout=subprocess.PIPE, text=True, env={
                **os.environ, "ANYCU_CHROME_BENCH": os.path.join(self.dir, "chrome")})
        else:
            self.skipped[CHROME] = "not installed"
        docs = {"TextEdit": ".txt", "Calculator": None, "Microsoft Excel": ".csv", "Microsoft Word": ".docx",
                "Microsoft PowerPoint": None}
        for app, ext in docs.items():
            if app in OFFICE and not os.path.isdir(f"/Applications/{app}.app"):
                self.skipped[app] = "not installed"
            elif T.pids_of(app):
                self.skipped[app] = "already running: it is yours"
            else:
                self.launched.append(app)
                sh("open", "-g", "-a", app, *([self.path(ext)] if ext else []))
        finder = next(iter(T.pids_of("Finder")))
        before = windows(finder)
        sh("open", "-g", self.path())

        titles = {"Calculator": "Calculator", "Microsoft PowerPoint": "Open new and recent files"}
        waiting, end = {*self.launched, "Finder"}, time.time() + 30
        while waiting and time.time() < end:
            for app in sorted(waiting):
                pid = finder if app == "Finder" else next(iter(T.pids_of(app)), None)
                for wid, title in (windows(pid) if pid else {}).items():
                    # A folder that opened as a tab of the user's Finder window is not a window of ours.
                    if titles.get(app, self.name) in title and not (app == "Finder" and wid in before):
                        self.open[app] = (pid, wid)
                        waiting.discard(app)
            self.give_front_back()
        for app in waiting:
            self.skipped[app] = "its window did not come up in 30 s (a first-run or sign-in window?)"
        if self.chrome:
            out = self.chrome.communicate()[0]
            pid = re.search(r"^CHROME_PID=(\d+)", out, re.M)
            # (Chrome has helper windows too: ours is the one with the page's title.)
            wid = next((w for w, t in windows(pid[1]).items() if "AnyCU Fixture" in t), None) if pid else None
            if wid:
                self.open[CHROME] = (int(pid[1]), wid)
            else:
                self.skipped[CHROME] = "the throwaway Chrome did not show its page"
        time.sleep(3)  # late windows, and the apps' own work after a launch
        for app in OFFICE:
            if app in self.open and len(windows(self.open[app][0])) != 1:
                del self.open[app]
                self.skipped[app] = "another window is in the way (first run, sign-in or licence?)"
        self.give_front_back()

    def give_front_back(self):
        if T.front_pid() in {p for a in self.launched for p in T.pids_of(a)}:
            T.bring_back(self.front)

    def start_runtime(self):
        """Starts the headless runtime three times and keeps the last; returns the times in ms."""
        times = []
        scope = {"ANYCU_SCOPE_PIDS": ",".join(str(p) for p, _ in self.open.values()), "ANYCU_SCOPE_ROOTS": self.dir}
        for i in range(3):
            t = time.time()
            runtime, sock, log = T.start_headless("numbers", "allow_once", scope)
            self.runtimes.append((runtime, os.path.dirname(log)))
            # The socket's own birth time: the harness looks for it only every 100 ms.
            times.append((os.stat(sock).st_birthtime - t) * 1000)
            if i < 2:
                runtime.terminate()
                time.sleep(1)
        self.mcp = MCP(T.BRIDGE, client="numbers", env={"ANYCU_SOCKET": sock})
        return times

    def read(self, app):
        pid, wid = self.open[app]
        window = {"app": f"pid:{pid}", "window": str(wid), "full": True}
        # Not timed: Chrome builds its page's elements only once an agent has read it; before, the read is half as long.
        timed(self.mcp, "get_app_state", screenshot=False, **window)
        time.sleep(1)
        out = cli("bench", f"pid:{pid}@{wid}", RUNS)
        m = re.search(r"p50 ([\d.]+) ms · p95 ([\d.]+) ms .*?(\d+) nodes / \d+ visited · (\d+) chars", out)
        if not m:
            raise RuntimeError("the dev CLI's bench gave no figures")
        row = {"elements": int(m[3]), "characters": int(m[4]),
               "engine": {"p50": float(m[1]), "p95": float(m[2])}}
        times = {"call": [], "call_picture": []}
        for _ in range(RUNS):  # in turn, so that a busy moment of the Mac falls on both
            for key, picture in (("call", False), ("call_picture", True)):
                if picture:
                    time.sleep(PICTURE_PAUSE)
                ms, text, images = timed(self.mcp, "get_app_state", screenshot=picture, **window)
                if "No change since your last" in text or bool(images) != picture:
                    raise RuntimeError("get_app_state did not give the whole window" + " and its picture" * picture)
                times[key].append(ms)
        for key, t in times.items():
            row[key] = {"p50": pct(t, 0.5), "p95": pct(t, 0.95)}
        data = base64.b64decode(images[0]["data"])
        file = os.path.join(self.dir, "picture")
        with open(file, "wb") as f:
            f.write(data)
        w, h = re.findall(r"pixel(?:Width|Height): (\d+)", sh("sips", "-g", "pixelWidth", "-g", "pixelHeight", file))
        row["picture"] = {"bytes": len(data), "width": int(w), "height": int(h)}
        return row

    def click(self):
        times = []
        for _ in range(2):  # cleared halfway: a full display would no longer change
            T.clear_all(self.mcp)
            text = timed(self.mcp, "get_app_state", app="Calculator", full=True, screenshot=False)[1]
            key = T.index_of(text, "1")
            for _ in range(10):
                ms, text, _ = timed(self.mcp, "click", app="Calculator", element_index=key)
                if "No change was detected" in text:
                    raise RuntimeError("a click changed nothing")
                times.append(ms)
        return {"p50": pct(times, 0.5), "p95": pct(times, 0.95)}

    def type(self):
        window = {"app": "TextEdit", "window": self.name}
        text = timed(self.mcp, "get_app_state", full=True, screenshot=False, **window)[1]
        area = int(re.search(r"\[(\d+)\] TextArea", text)[1])
        typed = "The quick brown fox jumps over the dogs."
        assert len(typed) == 40
        times = [timed(self.mcp, "type_text", app="TextEdit", element_index=area, text=typed)[0] for _ in range(10)]
        text = timed(self.mcp, "find", app="TextEdit", text=typed)[1]
        if typed not in text:
            raise RuntimeError("the typed text is not in the note")
        p50 = pct(times, 0.5)
        return {"p50": p50, "p95": pct(times, 0.95), "characters_per_second": 40 / p50 * 1000}

    def memory(self):
        return sum(int(sh("ps", "-o", "rss=", "-p", p)) * 1024 for p in self.runtimes[-1][0].pids())

    def close(self):
        if self.mcp:
            self.mcp.close()
        for runtime, _ in self.runtimes:
            runtime.terminate()
        # The documents first: an app that is killed with one open shows it again at its next start.
        for app, ext in (("TextEdit", ".txt"), ("Microsoft Excel", ".csv"), ("Microsoft Word", ".docx")):
            if app in self.open:
                cli("winclose", f"pid:{self.open[app][0]}", os.path.basename(self.path(ext)))
        if "Finder" in self.open:
            w = "pid:{}@{}".format(*self.open["Finder"])
            button = re.search(r"\[(\d+)\] Button\(CloseButton\)", cli("tree", w, 400))
            if button:
                cli("press", w, button[1])
        time.sleep(1)
        for app in self.launched:
            for pid in T.pids_of(app):
                sh("kill", pid)
        if self.chrome:
            self.chrome.wait()
            sh(FIXTURE, "stop", env={**os.environ, "ANYCU_CHROME_BENCH": os.path.join(self.dir, "chrome")})
        for _ in range(20):
            left = [a for a in self.launched if T.pids_of(a)]
            if not left:
                break
            time.sleep(0.5)
        if "Finder" in self.open and self.open["Finder"][1] in windows(self.open["Finder"][0]):
            left.append("the scratch Finder window")
        if left:
            print("LEFT OPEN: " + ", ".join(left), file=sys.stderr)
        for _, folder in self.runtimes:
            shutil.rmtree(folder, ignore_errors=True)
        shutil.rmtree(self.dir, ignore_errors=True)
        self.give_front_back()
        return left


def files_size(folder):
    return sum(os.lstat(os.path.join(d, f)).st_size for d, _, fs in os.walk(folder) for f in fs
               if not os.path.islink(os.path.join(d, f)))


def size_and_code():
    release = os.path.join(T.ROOT, "dist/release")
    app = os.path.join(release, "AnyCU.app")
    which = "release build" if os.path.isdir(app) else "dev build under test"
    sizes = {f"App ({which})": files_size(app if os.path.isdir(app) else T.APP)}
    for f in sorted(os.listdir(release)) if os.path.isdir(release) else []:
        if f.endswith((".zip", ".dmg")):
            sizes[f"Download ({f})"] = os.path.getsize(os.path.join(release, f))

    def lines(folder, ext):
        out = []
        for d, _, fs in os.walk(os.path.join(T.ROOT, folder)):
            for f in fs:
                if f.endswith(ext):
                    with open(os.path.join(d, f), encoding="utf-8") as file:
                        out += file.read().splitlines()
        return out
    rust = lines("crates", ".rs")
    with open(os.path.join(T.ROOT, "Cargo.lock")) as f:
        packages = len(re.findall(r"^source = ", f.read(), re.M))
    return sizes, {"Lines of Rust (crates/)": len(rust), "Lines of Swift (app/Sources)": len(lines("app/Sources", ".swift")),
                   "Rust unit tests (#[test])": sum(line.strip() == "#[test]" for line in rust),
                   "Rust packages from elsewhere": packages}


def about():
    build = sh("defaults", "read", os.path.join(T.APP, "Contents/Info.plist"), "CFBundleVersion")
    # The app doesn't record its commit: the newest one of this checkout when it was built.
    try:
        at = datetime.datetime.strptime(build, "%Y%m%d%H%M")
        commit = sh("git", "-C", T.ROOT, "log", "-1", "--format=%h", f"--before={at:%Y-%m-%d %H:%M:59}") or "unknown"
    except ValueError:
        commit = "unknown"
    model = re.search(r"Model Name: (.*)", sh("system_profiler", "SPHardwareDataType"))
    return {"date": f"{datetime.datetime.now():%Y-%m-%d %H:%M}", "app": T.APP, "build": build,
            "app_commit_by_build_time": commit, "checkout_commit": sh("git", "-C", T.ROOT, "rev-parse", "--short", "HEAD"),
            "mac": f"{model[1] if model else sh('sysctl', '-n', 'hw.model')}, {sh('sysctl', '-n', 'machdep.cpu.brand_string')}, "
                   f"{int(sh('sysctl', '-n', 'hw.memsize')) >> 30} GB",
            "macos": f"{sh('sw_vers', '-productVersion')} ({sh('sw_vers', '-buildVersion')})",
            "load_before": round(os.getloadavg()[0], 1)}


def table(r):
    """(figure, p50, p95, details) of every row."""
    def ms(x):
        return f"{x:.1f} ms" if x < 100 else f"{x:.0f} ms"

    def mb(x):
        return f"{x / 1e6:.1f} MB"

    rows = []
    for key, name in (("engine", "Engine read"), ("call", "get_app_state, no picture"),
                      ("call_picture", "get_app_state, with picture")):
        for app, a in r["apps"].items():
            pic = a["picture"]
            detail = {"engine": f"{a['elements']} elements, {a['characters']} characters",
                      "call_picture": f"picture {pic['width']} × {pic['height']}, {pic['bytes'] / 1000:.0f} KB"}
            rows.append((f"{name}: {app}", ms(a[key]["p50"]), ms(a[key]["p95"]), detail.get(key, "")))
        if r["apps"]:
            p50 = {app: a[key]["p50"] for app, a in r["apps"].items()}
            low, high = min(p50, key=p50.get), max(p50, key=p50.get)
            r["all_apps"][key] = {"median": statistics.median(p50.values()), "fastest": low, "slowest": high}
            rows.append((f"{name}: all apps", ms(r["all_apps"][key]["median"]), "",
                         f"{len(p50)} apps; fastest {low} {ms(p50[low])}, slowest {high} {ms(p50[high])}"))
    f = r["figures"]
    if "click" in f:
        rows.append(("Click (Calculator key)", ms(f["click"]["p50"]), ms(f["click"]["p95"]), "20 clicks"))
    if "type" in f:
        rows.append(("Typing 40 characters (TextEdit)", ms(f["type"]["p50"]), ms(f["type"]["p95"]),
                     f"10 times; {f['type']['characters_per_second']:.0f} characters a second"))
    if "start" in f:
        rows.append(("Start", ms(pct(f["start"], 0.5)), "", "3 starts: " + ", ".join(ms(x) for x in f["start"])))
    if "memory" in f:
        rows.append(("Memory after the runs", mb(f["memory"]), "", "resident"))
    rows += [(k, mb(v), "", "") for k, v in r["size"].items()]
    rows += [(k, f"{v:,}", "", "") for k, v in r["code"].items()]
    return rows


def main():
    ap = argparse.ArgumentParser(prog="scripts/numbers.sh")
    ap.add_argument("--json", metavar="FILE")
    ap.add_argument("--md", action="store_true")
    args = ap.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # so that the windows are closed then too

    r = {"about": about(), "apps": {}, "all_apps": {}, "figures": {}}
    a = r["about"]
    print(f"measuring {a['app']} (build {a['build']}, commit {a['app_commit_by_build_time']} by its build time; "
          f"this checkout: {a['checkout_commit']})", file=sys.stderr)
    r["size"], r["code"] = size_and_code()
    b, left = Bench(), []

    def attempt(what, f):
        try:
            return f()
        except Exception as e:  # one row's trouble costs only that row
            b.skipped[what] = f"{type(e).__name__}: {e}"

    try:
        b.launch()
        r["figures"]["start"] = b.start_runtime()
        for app in ("TextEdit", "Calculator", "Finder", CHROME, *OFFICE):
            if app in b.open:
                print(f"· {app}", file=sys.stderr)
                if row := attempt(app, lambda: b.read(app)):
                    r["apps"][app] = row
        for what, app, f in (("click", "Calculator", b.click), ("type", "TextEdit", b.type)):
            if app not in b.open:
                b.skipped[what] = f"needs {app}"
            elif figure := attempt(what, f):
                r["figures"][what] = figure
        r["figures"]["memory"] = b.memory()
    finally:
        left = b.close()
    a["load_after"] = round(os.getloadavg()[0], 1)
    r["skipped"] = b.skipped

    rows = [("Figure", "Median (p50)", "p95", "Details"), *table(r)]
    print(f"{a['mac']} · macOS {a['macos']} · {a['date']} · build {a['build']} (commit {a['app_commit_by_build_time']}) · "
          f"load {a['load_before']} before, {a['load_after']} after\n")
    if args.md:
        rows.insert(1, ("---",) * 4)
        print("\n".join("| " + " | ".join(row) + " |" for row in rows))
    else:
        w = [max(len(row[i]) for row in rows) for i in range(3)]
        print("\n".join(f"{x:<{w[0]}}  {p50:>{w[1]}}  {p95:>{w[2]}}  {d}".rstrip() for x, p50, p95, d in rows))
    if b.skipped:
        print("\nSkipped:" + "".join(f"\n- {k}: {v}" for k, v in b.skipped.items()))
    if args.json:
        with open(args.json, "w") as f:
            json.dump(r, f, indent=1, ensure_ascii=False)
    return 1 if left or not r["apps"] else 3 if b.skipped else 0


if __name__ == "__main__":
    sys.exit(main())
