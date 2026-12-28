"""Release tests on a busy web app's interaction patterns (fixtures/web/studio.html), in a
throwaway Chrome (scripts/chrome-fixture.sh, its own profile, targeted by pid).

Run:  python3 tests/e2e/test_studio.py
Needs a dev build in dist/ and Google Chrome. A Chrome window opens on screen, so
scripts/check.sh runs this only on an idle Mac.

The page reproduces what made a real session (2026-11-24: 64 tool entries, 20 searches, 10
state reads, 6 failures) slow and brittle, with no real content: menus the page appends at the
end of a long document (past the tree's size limit) and builds again on every open, items that
close their menu, a field covered by a chip, controls the page re-creates, look-alike buttons,
a menu that goes away by itself, a dialog that shows up late.

Ground truth is the page's own event log: every state change is reported to the bench server
(GET /log?…, which lands in server.log) with a per-event counter, so "it happened once" is read
from there, never from the tool's own reply.

At the end the suite writes the call trace of the menu flow (how many calls, which tools, how
long) to tests/e2e/results/, for the before/after comparison with that session's pattern.
"""
import json
import os
import re
import subprocess
import sys
import time
import urllib.parse

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
import release_lib as L  # noqa: E402
import test_chrome as C  # noqa: E402

BENCH = os.path.join(L.DEV, "chrome-bench-studio")
trace = []  # (tool, ms, ok) for the menu flow


class Page:
    def __init__(self, rt, m, pid, bench, front):
        self.rt, self.m, self.app, self.bench, self.front = rt, m, f"pid:{pid}", bench, front
        self.pid = pid
        self.front_changes = []

    def call(self, tool, record=False, **args):
        t0 = time.perf_counter()
        text, images, err = self.m.call(tool, app=self.app, **args)
        ms = (time.perf_counter() - t0) * 1000
        if record:
            trace.append({"tool": tool, "ms": round(ms), "error": bool(err), "status": self.m.meta().get("status"),
                          "bytes": len(text)})
        f = T.front_pid()
        if f != self.front:
            self.front_changes.append((tool, f))
            C.activate(self.front)
        return text, err

    def truth(self):
        """{event: [values in order]} from the page's reports to the bench server."""
        out = {}
        try:
            with open(os.path.join(self.bench, "server.log")) as f:
                for line in f:
                    m = re.search(r'"GET /log\?(\S+) HTTP', line)
                    if not m:
                        continue
                    q = urllib.parse.parse_qs(m.group(1))
                    out.setdefault(q.get("what", [""])[0], []).append(q.get("value", [""])[0])
        except OSError:
            pass
        return out

    def count(self, what, wait=0.35):
        time.sleep(wait)  # the page's report takes a moment to reach the server's log
        return len(self.truth().get(what, []))

    def last(self, what, wait=0.35):
        time.sleep(wait)
        v = self.truth().get(what, [])
        return v[-1] if v else None


def main():
    if not os.path.exists(C.CHROME_EXE):
        print("FAIL Google Chrome is not installed (a mandatory suite can't be skipped)")
        return 1
    front = T.front_pid()
    env = {**os.environ, "ANYCU_CHROME_BENCH": BENCH}
    out = subprocess.run([C.FIXTURE, "start", "studio.html"], capture_output=True, text=True, env=env)
    if out.returncode != 0:
        print("FAIL the Chrome bench did not start: " + out.stderr)
        return 1
    info = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
    pid = int(info["CHROME_PID"])
    if T.front_pid() != front:
        C.activate(front)
    rt = L.Runtime("studio", pids=[pid], approve="allow_always")
    m = rt.mcp(client="plain-mcp")
    page = Page(rt, m, pid, info["BENCH"], front)
    page.url = info["URL"]
    try:
        run(page)
        T.check("the bench never stayed in front of the user's app", len(page.front_changes) <= 2,
                str(page.front_changes))
    finally:
        try:
            m.close()
        except Exception:  # noqa: BLE001
            pass
        rt.stop()
        print(subprocess.run([C.FIXTURE, "stop"], capture_output=True, text=True, env=env).stdout.strip())
        if T.front_pid() != front:
            C.activate(front)
    finds = sum(1 for t in trace if t["tool"] == "find")
    reads = sum(1 for t in trace if t["tool"] == "get_app_state")
    print(f"menu flow: {len(trace)} calls, {finds} searches, {reads} state reads, "
          f"{sum(1 for t in trace if t['error'])} failures, {sum(t['ms'] for t in trace)} ms in tools")
    return L.finish("studio", {"menu_flow_trace": trace, "runtime_log": rt.log})


def run(p):
    t, err = p.call("get_app_state", record=True, full=True)
    for _ in range(20):
        if "More options" in t:
            break
        time.sleep(0.3)
        t, err = p.call("get_app_state", full=True)
    more = L.ref(t, r'PopUpButton "More options"')
    # (A long list now shows only its visible rows, so this page no longer passes the tree's limit.)
    T.check("the page is read (the controls are in the tree)", more is not None, t[:300])

    # ---- 1. a control that opens a menu returns the menu's items in the same result ------
    r, err = p.call("click", record=True, element_index=more)
    inst = L.ref(r, r'MenuItem "Instrumental"')
    start_over = L.ref(r, r'MenuItem "Start over"')
    T.check("click on \"More options\" returns the open menu and its items (no search, no second read)",
            not err and "is open" in r and inst is not None and start_over is not None
            and L.ref(r, r'MenuItem "Enable all controls"') is not None, r[:500])
    T.check("…as a verified result (the menu it opened was read from the page)",
            p.m.meta().get("status") == "verified", str(p.m.meta()))
    T.check("…and the page agrees: the menu opened once", p.count("menu.opened") == 1, str(p.truth()))

    # ---- 2. choosing an item: acted once, and the result says the menu closed ---------------
    r, err = p.call("click", record=True, element_index=inst)
    T.check("click on the item: the page got it once", not err and p.truth().get("instrumental") == ["1"],
            r[:300] + str(p.truth().get("instrumental")))
    T.check("…and the result says the menu closed and which control opens it again",
            "menu closed" in r and "More options" in r, r[:300])

    # ---- 3. an item of the closed menu: refused, with the way back ---------------------------
    r, err = p.call("click", element_index=start_over)
    T.check("an item of a menu that has closed is refused: nothing is clicked, the reopening action is named",
            err and "closed now" in r and "Nothing was done" in r and "More options" in r
            and p.count("startover") == 0, r[:400])

    # ---- 4. reopened: the page built new elements; the old index of a unique item resolves ---
    r, err = p.call("click", record=True, element_index=more)
    T.check("reopening returns the items again", not err and 'MenuItem "Start over"' in r, r[:300])
    T.check("…with the item's current state (Instrumental is checked now)",
            re.search(r'MenuItem "Instrumental" value="(1|true)"', r) is not None, r[:400])
    r, err = p.call("click", record=True, element_index=start_over)
    T.check("the index from the first opening still means \"Start over\" (re-created, exactly one): it acts once",
            not err and p.count("startover") == 1, r[:300] + str(p.truth().get("startover")))

    # ---- 5. a menu that goes away by itself ---------------------------------------------------
    flaky = L.ref(t, r'PopUpButton "Fleeting menu"')
    r, err = p.call("click", element_index=flaky)
    vanishing = L.ref(r, r'MenuItem "Vanishing item"')
    T.check("the fleeting menu's item is returned while it is open", not err and vanishing is not None, r[:300])
    time.sleep(1.2)
    r, err = p.call("click", element_index=vanishing)
    T.check("…and once the menu is gone its item is refused with the menu's real state (nothing clicked)",
            err and "closed now" in r and "Fleeting menu" in r and p.count("vanishing") == 0, r[:300])

    # ---- 6. controls the page re-creates: one unique, two look-alikes -------------------------
    t2, _ = p.call("get_app_state", full=True)
    archive = L.ref(t2, r'Button "Archive draft"')
    remove = L.ref(t2, r'Button "Remove"')
    rerender = L.ref(t2, r'Button "Render again"')
    r, err = p.call("click", element_index=rerender)
    T.check("the page rebuilt its cards", not err and p.count("rerender") == 1, r[:200])
    r, err = p.call("click", element_index=remove)
    T.check("a re-created control with a look-alike: both are listed with what tells them apart, none is clicked",
            err and "look like it" in r and "Take one" in r and "Take two" in r and p.count("remove") == 0, r[:500])
    r, err = p.call("click", element_index=archive)
    T.check("a re-created control that is the only one of its kind is found again and clicked once",
            not err and p.count("archive") == 1, r[:300])
    which = re.search(r'\[(\d+)\] Button "Remove" · in \[\d+\] Group "Take two"', r + "\n" + p.call("click", element_index=remove)[0])
    if which:
        r, err = p.call("click", element_index=int(which.group(1)))
        T.check("…and the look-alike the agent then names is the one that is clicked",
                not err and p.truth().get("remove") == ["Take two"], r[:200] + str(p.truth().get("remove")))
    else:
        T.check("…and the look-alike the agent then names is the one that is clicked", False, "no choice was listed")

    # ---- 7. a field covered by another element -------------------------------------------------
    styles = L.ref(t2, r'TextField[^\n]*"Search for styles"')
    r, err = p.call("type_text", element_index=styles, text="lofi")
    T.check("typing into a covered field: the text arrives in that field (the page's own input events)",
            not err and p.last("styles.input") == "lofi", r[:400] + str(p.truth().get("styles.input")))
    T.check("…through a focus the field took itself, said in the result",
            "focused through Accessibility" in r, r[:400])
    tr = p.truth()
    T.check("…and nothing was clicked through the cover (no mouse event reached the chip or the field)",
            not tr.get("chip.mousedown") and not tr.get("chip.click") and not tr.get("styles.mousedown"), str(tr.keys()))
    r, err = p.call("click", element_index=styles)
    T.check("a click on the covered field is refused and names what covers it",
            err and "on top" in r and "afrobeats" in r and not p.truth().get("chip.mousedown"), r[:300])

    # ---- 8. a dialog that shows up late ---------------------------------------------------------
    save = L.ref(t2, r'Button "Save…"')
    t0 = time.time()
    r, err = p.call("click", element_index=save)
    name = L.ref(r, r'TextField[^\n]*"File name"')
    T.check("\"Save…\" waits for its dialog inside the call: the dialog's controls come back with the click",
            not err and name is not None and L.ref(r, r'Button "Save"') is not None, f"{time.time() - t0:.1f}s " + r[:500])
    r, err = p.call("set_value", element_index=name, value="winter-song")
    r2, err2 = p.call("click", element_index=L.ref(r + "\n" + p.call("get_app_state", full=True)[0], r'Button "Save"'),
                      expect_gone="File name")
    T.check("the dialog is filled and saved once, and the result confirms it went away",
            not err and not err2 and p.truth().get("saved") == ["winter-song"] and "Expected result seen" in r2,
            r2[:300] + str(p.truth().get("saved")))

    # ---- 9. keys right after a menu choice (the focus is still moving) --------------------------
    r, err = p.call("click", element_index=more)
    item = L.ref(r, r'MenuItem "Enable all controls"')
    p.call("click", element_index=item)
    r, err = p.call("press_key", key="Escape")
    T.check("a key sent right after a menu choice isn't refused for a focus that was still settling",
            not err or "changed since it was checked" not in r, r[:300])

    # ---- 10. waits read past the tree's size limit ----------------------------------------------
    r, err = p.call("wait_for", text="Library row 880", timeout=4)
    T.check("wait_for finds content past the tree's size limit", not err and "Found" in r, r[:200])
    r, err = p.call("wait_for", text="Library row 880", gone=True, timeout=1.2)
    T.check("…and never reports it gone because the first 1500 elements don't list it", err and "still there" in r, r[:200])
    r, err = p.call("wait_for", text="No such thing anywhere", gone=True, timeout=3)
    T.check("something that is really absent is reported gone", not err and "gone" in r, r[:200])

    # ---- 11. the whole flow, with the result the agent asked for --------------------------------
    desc = L.ref(t2, r'TextArea[^\n]*"Song description"')
    r, err = p.call("type_text", record=True, element_index=desc, text="A slow winter tune")
    T.check("the description is typed and read back", not err and "Verified" in r
            and p.last("desc.input") == "A slow winter tune", r[:300])
    gen = L.ref(t2, r'Button "Generate"')
    r, err = p.call("click", record=True, element_index=gen, expect_after="Generated: A slow winter tune", timeout=5)
    T.check("Generate with expect_after: the result is waited for and confirmed in the same call",
            not err and "Expected result seen" in r and p.count("generate") == 1, r[:300])

    # ---- 12. a window of its own is opened once -------------------------------------------------
    url = p.url + "links.html"
    before = len(L.windows_of(p.pid))
    r, err = p.call("open_window", url=url, screenshot=False)
    wid = L.header(r)[1]
    r2, err2 = p.call("open_window", url=url, screenshot=False)
    T.check("open_window twice for the same address: one new window, the second call returns it",
            not err and not err2 and wid is not None and L.header(r2)[1] == wid
            and "nothing new was opened" in r2 and len(L.windows_of(p.pid)) == before + 1,
            r2[:200] + str(L.windows_of(p.pid)))
    r3, err3 = p.call("open_window", url=url, screenshot=False, additional=True)
    T.check("additional=true opens another one on purpose", not err3 and L.header(r3)[1] not in (None, wid)
            and len(L.windows_of(p.pid)) == before + 2, r3[:200])
    rt = p.rt
    rt.fault("drop_reply", "open_window")
    url2 = p.url + "form.html"
    r, err = p.call("open_window", url=url2, screenshot=False)
    T.check("lost reply after open_window in a browser: still one window for that address",
            # (Another address opens as a tab of the window the agent already has.)
            not err and len(L.windows_of(p.pid)) == before + 2 and p.m.meta().get("replayed") is True,
            r[:200] + str(L.windows_of(p.pid)))


if __name__ == "__main__":
    sys.exit(main())
