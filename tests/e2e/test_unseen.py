"""Release test for a browser window that isn't showing: the person is in a full-screen app, and the
agent's Chrome window is on the desktop they left.

Run:  python3 tests/e2e/test_unseen.py
Needs a dev build in dist/ and Google Chrome. A throwaway Chrome (scripts/chrome-fixture.sh, its own
profile, targeted by pid) shows fixtures/web/hidden.html. Then the key holder
(tests/tools/keyholder.swift) covers the screen with a full-screen window for about half a minute and
holds the keyboard, so scripts/check.sh runs this only on an idle Mac.

Chrome counts such a page as hidden: it takes clicks and keys, but reports no change of itself to
Accessibility until it is asked to act, and draws nothing. What is asserted: reads show the page as
it is now, actions are confirmed, the asking changes nothing on the page, a scroll is refused (Chrome
would apply it only later), what is scrolled out of view is brought into view and clicked, nothing is
done in a frame (which can't be asked without scrolling the page), the person is back in their
full-screen window after open_window, and all is as before once the window shows again. Then the
window is minimized, and after that its app hidden: reads stay current, a click and a key are refused
before anything is sent (none would arrive), set_value works, and input works again once it is back.
Last, the person's own Chrome window is the full-screen one and the agent's window is on the desktop:
a key for the agent's window is refused (it would take them to the desktop, and they would stay there),
text still goes into a named field, a button and a link are pressed through Accessibility instead of
with a click, and a window opened from there leaves them in their window.

Ground truth is the page's own reports to the bench server (GET /log?…, in server.log): every event
it gets, and once a second its scroll position, whether it counts as visible, its tick and whether
anything counted as a click or key of the user's there. The key holder writes down its keys and
whether it is active, on the desktop that shows and key.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.parse

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
import release_lib as L  # noqa: E402
import test_chrome as C  # noqa: E402
import test_keyroute as K  # noqa: E402

BENCH = os.path.join(L.DEV, "chrome-bench-unseen")
UNSEEN = "This window isn't showing right now"
THERE = "active=true onActiveSpace=true key=true"  # the person, in their full-screen window


class Page:
    def __init__(self, m, pid, bench, front):
        self.m, self.pid, self.bench, self.front = m, pid, bench, front
        self.fronts = []  # [(tool, pid in front right after the call)]

    def call(self, tool, hands_off=False, **args):
        """(text, images, error). Notes which app is in front afterwards, then puts `front` back there;
        with hands_off it does neither."""
        r = self.m.call(tool, app=f"pid:{self.pid}", **args)
        if not hands_off:
            now = T.front_pid()
            self.fronts.append((tool, now))
            if now != self.front:
                C.activate(self.front)
        return r

    def read(self, **args):
        text, images, _ = self.call("get_app_state", full=True, screenshot=True, **args)
        return text, images

    def reports(self):
        """[(what, value)] in the order the page and its frames sent them."""
        out = []
        with open(os.path.join(self.bench, "server.log")) as f:
            for line in f:
                m = re.search(r'"GET /log\?(\S+) HTTP', line)
                if m:
                    q = urllib.parse.parse_qs(m.group(1))
                    out.append((q.get("what", [""])[0], q.get("value", [""])[0]))
        return out

    def events(self, since=0):
        """What the page and its frames noticed, from the report number `since` on."""
        return [r for r in self.reports()[since:] if r[0].startswith("ev.")]

    def beats(self, since=0):
        """The page's own state, once a second: "<x>,<y> <visible|hidden> tick <n> <active>"."""
        return [v for what, v in self.reports()[since:] if what == "beat"]

    def fresh_beat(self):
        """A state the page reports after this moment (None: it stopped reporting)."""
        n = len(self.beats())
        for _ in range(40):
            now = self.beats()
            if len(now) > n:
                return now[-1]
            time.sleep(0.1)
        return None

    def until(self, state, timeout=8.0):
        end = time.time() + timeout
        while time.time() < end:
            now = self.beats()
            if now and f" {state} " in now[-1]:
                return True
            time.sleep(0.1)
        return False


def on_screen(wid):
    """Whether the window server has this window on the screen now (None: it knows no such window)."""
    js = ('ObjC.import("CoreGraphics"); const w = ObjC.deepUnwrap(ObjC.castRefToObject('
          f'$.CGWindowListCopyWindowInfo(0, 0))).find(w => w.kCGWindowNumber === {int(wid)}); '
          'w ? String(w.kCGWindowIsOnscreen === true || w.kCGWindowIsOnscreen === 1) : "none"')
    out = subprocess.run(["osascript", "-l", "JavaScript", "-e", js], capture_output=True, text=True).stdout.strip()
    return {"true": True, "false": False}.get(out)


def position(beat):
    return beat.split(" ", 1)[0] if beat else None


def ticker(text):
    m = re.search(r'"Ticker"[^\n]*?\btick (\d+)', text)
    return int(m.group(1)) if m else None


def tick(beat):
    return int(re.search(r"tick (\d+)", beat).group(1))


def states(log):
    """[(ms, "active=… onActiveSpace=… key=…")]: what the key holder wrote about itself, oldest first."""
    try:
        with open(log + ".state") as f:
            lines = f.read().split("\n")[:-1]  # what follows the last newline is empty or half written
    except OSError:
        return []
    return [(int(ms), state) for ms, _, state in (line.partition(" ") for line in lines)]


def clicks_since(p, since):
    """The targets of the page's own clicks from the report number `since` on."""
    time.sleep(0.4)
    return [v for what, v in p.events(since) if what == "ev.click"]


def height(beat):
    return int(position(beat).split(",")[1]) if beat else None


def main():
    if not os.path.exists(C.CHROME_EXE):
        print("FAIL Google Chrome is not installed (a mandatory suite can't be skipped)")
        return 1
    why = K.build_holder()
    if why:
        print("FAIL the key holder did not build: " + why)
        return 1
    front = T.front_pid()
    env = {**os.environ, "ANYCU_CHROME_BENCH": BENCH}
    rt = m = None
    holders = []
    try:
        out = subprocess.run([C.FIXTURE, "start", "hidden.html"], capture_output=True, text=True, env=env)
        if out.returncode != 0:
            print("FAIL the Chrome bench did not start: " + out.stderr)
            return 1
        info = dict(line.split("=", 1) for line in out.stdout.splitlines() if "=" in line)
        pid = int(info["CHROME_PID"])
        if T.front_pid() != front:
            C.activate(front)
        rt = L.Runtime("unseen", pids=[pid], approve="allow_always")
        m = rt.mcp(client="plain-mcp")
        run(Page(m, pid, info["BENCH"], front), info["URL"], front, holders)
    except Exception:  # noqa: BLE001
        T.check("the suite runs to its end", False, traceback.format_exc())
    finally:
        for h in holders:
            h.terminate()
        if m:
            try:
                m.close()
            except Exception:  # noqa: BLE001
                pass
        if rt:
            rt.stop()
        print(subprocess.run([C.FIXTURE, "stop"], capture_output=True, text=True, env=env).stdout.strip())
        if front and T.front_pid() != front:
            C.activate(front)
    return L.finish("unseen", {"runtime_log": rt.log if rt else None})


def run(p, url, front, holders):
    # ---- 1. before anything covers it ---------------------------------------------------------
    t, images = p.read()
    for _ in range(20):
        if ticker(t) is not None and L.ref(t, r'TextArea[^\n]*"Same ticker"') is not None:
            break
        time.sleep(0.3)
        t, images = p.read()
    T.check("with the window showing, the page counts as visible and a read has a picture",
            p.until("visible") and images and UNSEEN not in t, str(p.beats()[-1:]) + t[:300])
    page_window = L.header(t)[1]

    # ---- 2. the person goes to a full-screen app ----------------------------------------------
    log = os.path.join(tempfile.mkdtemp(prefix="us-unseen-"), "holder.log")
    holder = subprocess.Popen([K.HOLDER, log, "fullscreen"])
    holders.append(holder)
    end = time.time() + 10
    while time.time() < end and not (os.path.exists(log) and "fullscreen" in open(log).read()):
        time.sleep(0.1)
    p.front = holder.pid
    p.fronts.clear()
    if not p.until("hidden"):
        print("SKIP the rest  — the page never counted as hidden behind a full-screen window: "
              f"{p.beats()[-1:]}, the key holder wrote {open(log).read() if os.path.exists(log) else 'nothing'!r}")
        return
    T.check("behind a full-screen app the page counts as hidden", True)
    reports = p.reports()
    hidden = next(i for i, (what, v) in enumerate(reports)
                  if (what, v) == ("ev.visibility", "hidden") or what == "beat" and " hidden " in v)

    # ---- 3.–5. reads ----------------------------------------------------------------------------
    first = ticker(p.read()[0])
    time.sleep(1.5)
    t, images = p.read()
    second = ticker(t)
    p.fresh_beat()  # (the reports before and after the read)
    T.check("a read shows the page as it is now: its ticker goes on, as the page itself counts",
            first is not None and second is not None and second > first
            and min(abs(second - tick(b)) for b in p.beats()[-2:]) <= 3,
            f"read {first} then {second}, the page says {p.beats()[-2:]}")
    T.check("…with no picture, and the note says why", not images and UNSEEN in t and "no screenshot" in t, t[-900:])
    beat = p.fresh_beat() or ""
    noticed = [e for e in p.events(hidden) if e[0] != "ev.visibility"]
    T.check("the page noticed nothing of being read: no event, not scrolled, no click or key of the user's",
            noticed == [] and beat.startswith("0,1250 ") and beat.endswith("never active"), f"{noticed} {beat}")

    # ---- 6.–8. actions --------------------------------------------------------------------------
    text = "typed while hidden"
    r, _, err = p.call("type_text", element_index=L.ref(t, r'TextArea[^\n]*"Notes"'), text=text)
    time.sleep(0.4)
    notes = [v for what, v in p.reports() if what == "notes.value"]
    T.check("typing is confirmed, and the page has the text", not err and "Verified" in r and notes[-1:] == [text],
            r[:400] + str(notes[-1:]))
    r, _, err = p.call("click", element_index=L.ref(t, r'Button "Count"'), expect_after="count 1")
    time.sleep(0.4)
    clicks = [v for what, v in p.events(hidden) if what == "ev.click" and v == "go"]
    T.check("a click is confirmed in the same call, and the page got it once",
            not err and "Expected result seen" in r and len(clicks) == 1, r[:400] + str(clicks))
    before = position(p.fresh_beat())
    since = len(p.reports())
    r, _, err = p.call("scroll", direction="down", pages=0.5)
    after = position(p.fresh_beat())
    scrolled = [e for e in p.events(since) if e[0] == "ev.scroll"]
    T.check("a scroll is refused with the reason, and the page stays where it is",
            err and "keeps a scroll for later" in r and "Nothing was done" in r
            and before is not None and before == after and scrolled == [],
            f"{before} → {after} {scrolled} " + r[:300])

    # ---- out of view ------------------------------------------------------------------------------
    t, _ = p.read()
    top = L.ref(t, r'TextField[^\n]*"Top field"')
    before = height(p.fresh_beat())
    since = len(p.reports())
    r, _, err = p.call("click", element_index=top)
    clicks = clicks_since(p, since)
    after = height(p.fresh_beat())
    T.check("what is scrolled out of view is brought into view and clicked: the page got the click on it",
            not err and clicks == ["top"] and None not in (before, after) and after < before,
            f"{r[:400]} {clicks} {before} → {after}" + (t[:600] if top is None else ""))
    since = len(p.reports())
    r, _, err = p.call("click", element_index=L.ref(t, r'Button "Count"'), expect_after="count 2")
    clicks = clicks_since(p, since)
    T.check("…and so is one further down the page",
            not err and "Expected result seen" in r and clicks == ["go"], f"{r[:400]} {clicks}")

    # ---- 9.–10. frames --------------------------------------------------------------------------
    t, _ = p.read()
    later = position(p.fresh_beat())
    since = len(p.reports())
    r, _, err = p.call("click", element_index=L.ref(t, r'TextArea[^\n]*"Same ticker"'))
    now = position(p.fresh_beat())
    T.check("nothing is done in a frame, and the refusal says why",
            err and "frame" in r and "Nothing was done" in r and p.events(since) == [] and now == later,
            f"{r[:400]} {p.events(since)} {later} → {now}")
    T.check("a read says that frames are not current", "Frames inside the page are listed as they were" in t, t[-900:])

    # ---- 11. a new window meanwhile ---------------------------------------------------------------
    # (Chrome lists two more windows with no title for each of its browser windows.)
    windows = len([w for w in L.windows_of(p.pid) if w[1]])
    start = time.time()
    r, _, err = p.call("open_window", hands_off=True, url=url + "links.html", screenshot=False)
    returned = time.time()
    # Nothing here brings the person back: that is the engine's job, and what is checked. Chrome can
    # come forward up to a second after its window is there, so nothing is judged before that.
    time.sleep(1.5)
    while True:
        back = [s for _, s in states(log)[-1:]] == [THERE]
        if back or time.time() >= returned + 4:
            break
        time.sleep(0.05)
    seen = [(ms - int(start * 1000), s) for ms, s in states(log) if ms >= int(start * 1000)]
    if T.front_pid() != holder.pid:
        C.activate(holder.pid)  # so that the rest of the test can go on
    count = len([w for w in L.windows_of(p.pid) if w[1]])
    t, _ = p.read()
    T.check("open_window meanwhile: one new window, and a read of it lists its page",
            not err and count == windows + 1 and L.header(t)[1] not in (None, page_window) and "Go to page two" in t,
            f"{windows} → {count} windows. {r[:300]} {t[:300]}")
    left = any("onActiveSpace=false" in s for _, s in seen)
    T.check("…and the person is back in their full-screen window, and the result says what happened",
            back and (not left or "brought them back to their own window" in r and "kept the keyboard" not in r),
            f"{seen} {r[:300]}")

    # ---- 12. the person's app -----------------------------------------------------------------------
    moved = [f for f in p.fronts if f[1] != holder.pid]
    T.check("in every other call the app in front stayed in front", moved == [], f"holder {holder.pid}: {moved}")
    T.check("not one key of the agent's reached the app in front", K.keys(log) == [], str(K.keys(log)))

    # ---- 13.–14. the window shows again --------------------------------------------------------------
    left_at = position(p.fresh_beat())
    holder.terminate()
    holder.wait(timeout=5)
    C.activate(front)
    p.front = front
    visible = p.until("visible")
    t, images = p.read(window=str(page_window))
    T.check("once the window shows again: visible for the page, a picture, and no note",
            visible and images and UNSEEN not in t and "Frames inside the page are listed" not in t,
            str(p.beats()[-1:]) + t[-600:])
    p.fresh_beat()
    now = position(p.fresh_beat())
    T.check("…and no scroll arrives late: the page is where the last click left it",
            left_at is not None and now == left_at, f"{left_at} → {now}")
    since = len(p.reports())
    r, _, err = p.call("click", element_index=L.ref(t, r'TextArea[^\n]*"Same ticker"'))
    time.sleep(0.4)
    T.check("…and the frame takes a click again",
            not err and [w for w, _ in p.events(since)].count("ev.Same.click") == 1, r[:300] + str(p.events(since)))
    t, _ = p.read()
    since = len(p.reports())
    r, _, err = p.call("click", element_index=L.ref(t, r'TextField[^\n]*"Top field"'))
    clicks = clicks_since(p, since)
    T.check("with the window showing, what is above the visible part is brought into view and clicked too",
            not err and clicks == ["top"], f"{r[:400]} {clicks}")

    # ---- 15.–16. put away: the window minimized, then its app hidden --------------------------------
    def app(what):
        subprocess.run(["osascript", "-l", "JavaScript", "-e", 'ObjC.import("AppKit"); '
                        f"$.NSRunningApplication.runningApplicationWithProcessIdentifier({p.pid}).{what}"],
                       capture_output=True)

    def minimized(value):
        L.cli("winflag", f"pid:{p.pid}", str(page_window), "AXMinimized", value)

    for name, away, back in (("minimized", lambda: minimized("true"), lambda: minimized("false")),
                             ("its app hidden", lambda: app("hide"), lambda: app("unhide"))):
        away()
        hidden = p.until("hidden")
        time.sleep(1.0)  # (the window server counts a window as gone only once its way to the Dock is over)
        t1, images = p.read(window=str(page_window))
        time.sleep(1.2)
        t, _ = p.read()
        T.check(f"{name}: a read is current, with no picture, and says that nothing can be clicked there",
                hidden and not images and UNSEEN in t and "no click, scroll or key reaches it" in t
                and (ticker(t) or 0) > (ticker(t1) or 0), f"{ticker(t1)} → {ticker(t)} " + t[-700:])
        since = len(p.reports())
        r, _, err = p.call("click", element_index=L.ref(t, r'Button "Count"'))
        k, _, key_err = p.call("press_key", key="Tab")
        time.sleep(0.4)
        T.check("…a click and a key are refused with the reason, and the page got nothing",
                err and key_err and all("Nothing was done" in x and "no click, scroll or key reaches it" in x
                                        for x in (r, k)) and p.events(since) == [],
                f"{r[:260]} | {k[:120]} {p.events(since)}")
        text = f"set while {name}"
        r, _, err = p.call("set_value", element_index=L.ref(t, r'TextArea[^\n]*"Notes"'), value=text)
        time.sleep(0.4)
        notes = [v for what, v in p.reports()[since:] if what == "notes.value"]
        T.check("…and set_value still works: the page has the text",
                not err and "Verified" in r and notes[-1:] == [text], r[:300] + str(notes[-1:]))
        back()
        time.sleep(1.5)
        if T.front_pid() != front:
            C.activate(front)
        visible = p.until("visible")
        t, images = p.read(window=str(page_window))
        since = len(p.reports())
        r, _, err = p.call("click", element_index=L.ref(t, r'Button "Count"'))
        clicks = clicks_since(p, since)
        T.check("…and back on the screen it has a picture and takes a click again",
                visible and images and UNSEEN not in t and not err and clicks == ["go"], f"{r[:300]} {clicks}")

    # ---- 17. the person's own Chrome window is the full-screen one ---------------------------------
    # The agent gets a window of its own first; then the person goes into the first window, full screen.
    app_q = f"pid:{p.pid}"
    r, _, err = p.call("open_window", url=url + "form.html", screenshot=False, additional=True)
    mine = None if err else L.header(r)[1]
    time.sleep(1.0)
    C.activate(p.pid)
    time.sleep(0.6)
    L.cli("wins", app_q, str(page_window))  # (their window is the main one, as after a click in it)
    L.cli("winflag", app_q, str(page_window), "AXFullScreen", "true")
    for _ in range(40):
        time.sleep(0.25)
        if on_screen(page_window) and mine and on_screen(mine) is False:
            break
    time.sleep(1.0)
    there = lambda: on_screen(page_window) is True and T.front_pid() == p.pid  # noqa: E731
    ready = there() and bool(mine) and on_screen(mine) is False
    try:
        t, _, _ = p.call("get_app_state", hands_off=True, full=True, screenshot=False)
        k, _, key_err = p.call("press_key", hands_off=True, key="Tab")
        time.sleep(1.2)
        T.check("the person in their own full-screen Chrome window: a key for the agent's window is refused, and they stay in theirs",
                ready and key_err and "would take them" in k and "Nothing was done" in k and there(),
                f"ready={ready} mine={mine} there={there()} {k[:300]}")
        r, _, err = p.call("type_text", hands_off=True, element_index=L.ref(t, r'TextField[^\n]*"Full name"'), text="Ada")
        time.sleep(0.8)
        T.check("…text still goes into a field of the agent's window, and they stay in theirs",
                not err and 'reads "Ada"' in r and there(), f"there={there()} {r[:300]}")
        r, _, err = p.call("click", hands_off=True, element_index=L.ref(t, r'Button[^\n]*"Submit form"'))
        time.sleep(0.8)
        t2, _, _ = p.call("get_app_state", hands_off=True, full=True, screenshot=False)
        T.check("…a button of the agent's page is pressed through Accessibility: the page got it, and they stay in theirs",
                not err and "through Accessibility" in r and "submitted name=Ada" in t2 and there(),
                f"there={there()} {r[:300]} | {[x for x in t2.splitlines() if 'form status' in x]}")
        watch = subprocess.Popen(["osascript", "-l", "JavaScript", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                  "winlist.js"), "sample", "10", "30"], stdout=subprocess.PIPE, text=True)
        time.sleep(0.7)
        start = time.time()
        r, _, err = p.call("open_window", hands_off=True, url=url + "page2.html", screenshot=False, additional=True)
        took = time.time() - start
        back_at_once = there()
        time.sleep(1.5)
        later, end = there(), time.time()
        looks = [json.loads(line) for line in watch.communicate()[0].splitlines()]
        looks = [look for look in looks if start <= look["t"] <= end]
        shown = [any(w["id"] == page_window for w in look["w"]) for look in looks]
        gone = [f"{look['t'] - start:.2f}" for look, there_ in zip(looks, shown) if not there_]
        # macOS doesn't take them out of their window on every Mac (GitHub's, 26.7.3 and 27.0.1: they were in it at both
        # looks). So the result is held to what the window server showed: "stays on top" only if their window never left,
        # or left for a moment the product can't see yet (under 0.2 s; a known limit, README, 2026-12-28).
        brought, kept = "brought them back" in r, "stays on top" in r
        brief = len(gone) <= 6  # looks are about 30 ms apart
        T.check("…and after a window opened from there they are in their full-screen window, and the result says what happened",
                not err and back_at_once and later and bool(shown) and brought != kept and (brought or brief),
                f"at the return={back_at_once} later={later} their window gone in {len(gone)} of {len(shown)} looks (at {gone} s; the call took {took:.2f} s) {r[:420]}")
        t3, _, _ = p.call("get_app_state", hands_off=True, full=True, screenshot=False)
        link = L.ref(t3, r'Link[^\n]*"Back to links"')
        r, _, err = p.call("click", hands_off=True, element_index=link)
        time.sleep(1.0)
        t2, _, _ = p.call("get_app_state", hands_off=True, full=True, screenshot=False)
        T.check("…and a link of that window is followed through Accessibility, and they stay in theirs",
                not err and "through Accessibility" in r and "Bench Links" in t2 and there(),
                f"there={there()} link={link} {r[:300]} | {t2[:160]}")
    finally:
        L.cli("winflag", app_q, str(page_window), "AXFullScreen", "false")
        time.sleep(2.0)
        if T.front_pid() != front:
            C.activate(front)


if __name__ == "__main__":
    sys.exit(main())
