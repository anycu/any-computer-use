"""Release tests: one effect per call, one window per workspace, honest results.

Run:  python3 tests/e2e/test_faults.py
Needs a dev build in dist/ (scripts/build-app.sh). Everything happens in a TextEdit instance
this test starts for itself (its own process, targeted by pid, quit by pid) and in the
background: text goes in through Accessibility, so no key is posted and nothing comes to the
front. Safe to run while the Mac is in use.

What is injected (dev builds only, Runtime::take_fault): the reply to a call is dropped after
the call ran, the connection drops while a call or a batch is running, the runtime exits right
after a call's input went out (before, and after, it recorded that the call ended).

What is asserted, from outside the call under test (a second session's read, the activity
log, the saved file): the text arrived exactly once, the result says what really happened
(replayed / already finished / outcome unknown, never a second run), a session keeps its
own window across a reconnect and next to another session, window selectors never guess,
and a closed window stops the action or the wait.
"""
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
import release_lib as L  # noqa: E402

TAG = f"{os.getpid()}"
DIR = tempfile.mkdtemp(prefix="us-faults-docs-")


def doc(name, text=""):
    path = os.path.join(DIR, name)
    with open(path, "w") as f:
        f.write(text)
    return path


def text_of(obs, app, title):
    """The text area's value of the window titled `title`, read by the observer session."""
    t, _, err = obs.call("get_app_state", app=app, window=title, full=True, screenshot=False)
    m = re.search(r'TextArea(?: value="(.*?)")?(?: focused| selected| disabled)*$', t, re.M)
    return None if err or m is None else (m.group(1) or "")


def area(tree):
    return L.ref(tree, r"TextArea")


def main():
    before = T.pids_of("TextEdit")
    names = {k: f"{k}-{TAG}.txt" for k in ["alpha", "beta", "gamma"]}
    names["n1"] = f"Notes one {TAG}.txt"
    names["n2"] = f"Notes two {TAG}.txt"
    # (A spare document: renamed later, since `open` can't send a file to one TextEdit of two.)
    names["spare"] = f"spare-{TAG}.txt"
    paths = [doc(n) for n in names.values()]
    # A TextEdit of the test's own (a second process if the user has one open).
    subprocess.run(["open", "-n", "-g", "-a", "TextEdit", *paths])
    pid = None
    for _ in range(80):
        new = T.pids_of("TextEdit") - before
        if new:
            pid = next(iter(new))
            break
        time.sleep(0.1)
    if pid is None:
        print("FAIL could not start a TextEdit of the test's own")
        return 1
    time.sleep(2.0)
    app = f"pid:{pid}"
    rt = L.Runtime("faults", pids=[pid])
    m = rt.mcp(client="plain-mcp")
    obs = rt.mcp(client="observer")
    try:
        run(rt, m, obs, app, pid, names)
    finally:
        for s in (m, obs):
            try:
                s.close()
            except Exception:  # noqa: BLE001
                pass
        rt.stop()
        subprocess.run(["kill", str(pid)])
    return L.finish("faults", {"runtime_log": rt.log})


def run(rt, m, obs, app, pid, names):
    A, B, G, N1, N2 = (names[k] for k in ["alpha", "beta", "gamma", "n1", "n2"])

    # ---- the plain MCP contract -------------------------------------------------------
    t, images, err = m.call("get_app_state", app=app, window=A)
    title, wid_a = L.header(t)
    T.check("a read names its window (title and id) and returns a screenshot by default",
            not err and title == A and wid_a and len(images) == 1, t[:200])
    meta = m.meta()
    T.check("results carry machine-readable facts in _meta (status, window), never as the only content",
            meta.get("status") == "observed" and meta.get("window", {}).get("id") == wid_a
            and "structuredContent" not in m.last, str(m.last.get("_meta"))[:300])
    t2, images, _ = m.call("get_app_state", app=app, screenshot=False)
    T.check("an explicit screenshot=false is honoured (no image)", len(images) == 0)
    s = rt.mcp(client="structured", env={"ANYCU_STRUCTURED": "1"})
    s.call("list_apps")
    T.check("structuredContent only on request (ANYCU_STRUCTURED / --structured)",
            isinstance(s.last.get("structuredContent"), dict) and s.last["structuredContent"].get("status"),
            str(s.last)[:200])
    s.close()
    ia = area(t)

    # ---- a lost reply after a write ---------------------------------------------------
    rt.fault("drop_reply", "type_text")
    r, _, err = m.call("type_text", app=app, text="One ", element_index=ia)
    T.check("lost reply after a write: the bridge gets the result of the call that ran",
            not err and "Typed" in r and m.meta().get("replayed") is True, r[:200] + str(m.meta()))
    v = text_of(obs, app, A)
    T.check("…and the text arrived exactly once", v is not None and v.count("One") == 1, repr(v))

    rt.fault("drop_during", "type_text")
    r, _, err = m.call("type_text", app=app, text="Two ", element_index=ia)
    T.check("connection dropped while the call ran: its result still comes back",
            not err and "Typed" in r, r[:200])
    v = text_of(obs, app, A)
    T.check("…once", v is not None and v.count("Two") == 1 and v.count("One") == 1, repr(v))

    # ---- a lost reply midway through a batch ------------------------------------------
    rt.fault("drop_during", "batch")
    steps = [{"tool": "type_text", "text": f"B{i} ", "element_index": ia} for i in (1, 2, 3)]
    r, _, err = m.call("batch", app=app, steps=steps)
    v = text_of(obs, app, A)
    T.check("batch whose connection dropped midway: every step ran exactly once",
            not err and v is not None and all(v.count(f"B{i}") == 1 for i in (1, 2, 3)), r[:300] + repr(v))
    T.check("…and the result lists the three steps", all(f"{i}. type_text" in r for i in (1, 2, 3))
            and m.meta().get("steps_run") == 3, r[:300] + str(m.meta()))

    # The activity log: one finished entry per operation that typed, however often it was asked for.
    typed = [e for e in rt.activity() if e.get("tool") == "type_text" and e.get("decision") == "ok"]
    ops = [e.get("op") for e in typed]
    per_op = {o: ops.count(o) for o in set(ops)}
    T.check("activity log: 5 typing entries, under 3 operation identities (a batch is one), none repeated",
            len(typed) == 5 and len(per_op) == 3 and sorted(per_op.values()) == [1, 1, 3], str(per_op))
    replays = [e for e in rt.activity() if e.get("status") == "replayed"]
    T.check("…and each resend is logged as a replay, not as an action", len(replays) >= 1, str(len(replays)))

    # ---- timing fields ----------------------------------------------------------------
    e = typed[-1]
    T.check("each action logs its stages (queue, input, total) and the bridge's travel time",
            all(isinstance(e.get(k), int) for k in ("queue_ms", "input_ms", "ms")) and e.get("status"),
            str({k: e.get(k) for k in ("queue_ms", "input_ms", "effect_ms", "ms", "bridge_ms", "think_ms", "status")}))

    # ---- expected results, separate from the target check ------------------------------
    r, _, err = m.call("type_text", app=app, text="Seen ", element_index=ia, expect_after="Seen")
    T.check("expect_after that shows: reported as seen, status verified",
            not err and "Expected result seen" in r and m.meta().get("status") == "verified", r[:300])
    r, _, err = m.call("type_text", app=app, text="Sent ", element_index=ia, expect_after="NEVER-THERE", timeout=0.6)
    v = text_of(obs, app, A)
    T.check("expect_after that doesn't show: an error that says the input was sent, status unverified",
            err and "input was sent" in r and "not seen" in r and m.meta().get("status") == "unverified", r[:300])
    T.check("…and the input went out once (nothing was retried)", v is not None and v.count("Sent") == 1, repr(v))
    r, _, err = m.call("type_text", app=app, text="x", element_index=ia, expect="No such label")
    v2 = text_of(obs, app, A)
    T.check("a target precondition (expect) that fails withholds the input",
            err and m.meta().get("status") == "withheld" and v2 == v, r[:200])

    # ---- batch: a step that depends on an uncertain one is not sent --------------------
    # Scrolling up a document that is already at its top changes nothing (the first scroll
    # also brings the tree up to date, so the second one has nothing to show).
    r, _, err = m.call("batch", app=app, steps=[
        {"tool": "scroll", "direction": "up", "element_index": ia},
        {"tool": "scroll", "direction": "up", "element_index": ia},
        {"tool": "type_text", "text": "Dependent "},
        {"tool": "type_text", "text": "Never "},
    ])
    v = text_of(obs, app, A)
    T.check("batch: after a step with no visible effect, a step with no element of its own is not sent",
            err and "not sent" in r and "Step 4 was not run" in r and v is not None
            and "Dependent" not in v and "Never" not in v, r[:500])
    T.check("…and it says how far it got (2 of 4, partial)",
            "2 of 4" in r and m.meta().get("status") == "partial" and m.meta().get("steps_run") == 2,
            r[:200] + str(m.meta()))
    # A click on the text field that already has the focus has done its job: typing goes on.
    r, _, err = m.call("batch", app=app, steps=[
        {"tool": "click", "element_index": ia},
        {"tool": "click", "element_index": ia},
        {"tool": "type_text", "text": " Clicked-then-typed"},
    ])
    v = text_of(obs, app, A)
    T.check("batch: click a field (already focused), then type: the type goes on",
            not err and v is not None and v.count("Clicked-then-typed") == 1, r[:500] + repr(v))
    r, _, err = m.call("batch", app=app, steps=[
        {"tool": "press_key", "key": "cmd+a"},
        {"tool": "type_text", "text": "Fresh start "},
    ])
    v = text_of(obs, app, A)
    T.check("batch: keys after keys go to the same focus, so both run", not err and v == "Fresh start", r[:300] + repr(v))
    # Select All holds until the next action even when something drops the selection in between, as a click
    # just before it did on GitHub's Mac (macOS 27.0.1, 2026-12-27): the text went in front of the old one.
    m.call("press_key", app=app, key="cmd+a")
    t, _, _ = obs.call("get_app_state", app=app, window=A, full=True, screenshot=False)
    r0, _, err0 = obs.call("select_text", app=app, element_index=area(t), text="Fresh", selection_type="cursor_before")
    r, _, err = m.call("type_text", app=app, text="Replaced ")
    v = text_of(obs, app, A)
    T.check("text typed after Select All replaces everything, also when the selection was lost in between",
            not err0 and not err and v == "Replaced", f"{r0[:200]} | {r[:300]}" + repr(v))

    # ---- window selectors never guess --------------------------------------------------
    odd = os.path.join(DIR, f"report {wid_a}.txt")
    # The spare document's window takes the new name when its file is renamed.
    os.rename(os.path.join(DIR, names["spare"]), odd)
    time.sleep(2.5)
    t, _, err = m.call("get_app_state", app=app, window=str(wid_a), screenshot=False)
    T.check("a number is a window id, also when another window's title contains it",
            not err and L.header(t) == (A, wid_a), t[:160])
    t, _, err = m.call("get_app_state", app=app, window=f"report {wid_a}", screenshot=False)
    T.check("…and the title with that number still selects its own window",
            not err and L.header(t)[0] == f"report {wid_a}.txt", t[:160])
    t, _, err = m.call("get_app_state", app=app, window="Notes", screenshot=False)
    T.check("two windows match a title: both are listed with their ids, nothing is chosen",
            err and N1 in t and N2 in t and "Nothing was chosen" in t and t.count("window id") >= 2, t[:300])
    t, _, err = m.call("get_app_state", app=app, screenshot=False)
    T.check("…and the workspace stays where it was", not err and L.header(t)[0] == f"report {wid_a}.txt", t[:160])
    t, _, err = m.call("get_app_state", app=app, window="99999999", screenshot=False)
    T.check("an id no window has is refused (never matched against titles)", err, t[:200])

    # ---- one workspace per session -----------------------------------------------------
    t, _, _ = m.call("get_app_state", app=app, window=B, screenshot=False)
    ib = area(t)
    s2 = rt.mcp(client="second-session")
    t2, _, _ = s2.call("get_app_state", app=app, window=N1, screenshot=False)
    i1 = area(t2)
    m.call("type_text", app=app, text="first ", element_index=ib)
    s2.call("type_text", app=app, text="second ", element_index=i1)
    # No element named: each goes to its own window's field.
    r1, _, e1 = m.call("type_text", app=app, text="again-first ")
    r2, _, e2 = s2.call("type_text", app=app, text="again-second ")
    vb, v1 = text_of(obs, app, B), text_of(obs, app, N1)
    T.check("two sessions in two windows of one app: each one's text is in its own window only",
            not e1 and not e2 and vb == "first again-first" and v1 == "second again-second",
            repr((vb, v1, r1[:120], r2[:120])))
    t, _, _ = m.call("get_app_state", app=app, screenshot=False)
    t2, _, _ = s2.call("get_app_state", app=app, screenshot=False)
    T.check("…and a plain refresh shows each its own window, whatever the other did last",
            L.header(t)[0] == B and L.header(t2)[0] == N1, f"{L.header(t)} {L.header(t2)}")

    # ---- reconnect: a new bridge of the same agent finds its window again ---------------
    s2.close()
    m.close()
    time.sleep(0.3)
    m = rt.mcp(client="plain-mcp")
    t, _, err = m.call("get_app_state", app=app, screenshot=False)
    T.check("after a reconnect, a refresh recovers the session's window (not the app's focused one)",
            not err and L.header(t)[0] == B, t[:160])
    r, _, err = m.call("type_text", app=app, text="after-reconnect ", element_index=ib)
    T.check("…and its element_index values still work", not err and text_of(obs, app, B).endswith("after-reconnect"), r[:200])

    # ---- a closed window stops the wait and the action ---------------------------------
    t, _, _ = m.call("get_app_state", app=app, window=N2, screenshot=False)
    _, wid_n2 = L.header(t)
    in2 = area(t)
    closer = rt.mcp(client="closer")
    tc, _, _ = closer.call("get_app_state", app=app, window=N2, screenshot=False)
    close_btn = L.ref(tc, r"Button\(CloseButton\)")
    th, box = L.in_thread(lambda: m.call("wait_for", app=app, text="this never shows up", timeout=15))
    time.sleep(0.8)
    t0 = time.time()
    rc, _, ec = closer.call("click", app=app, element_index=close_btn)
    th.join(timeout=10)
    took = time.time() - t0
    r, _, err = box.get("r", ("", None, None))
    T.check("a window closed during a wait ends the wait at once, with what the app has now",
            err and "has closed" in r and "windows now" in r, f"{r[:300]} | {rc[:120]}", speed=(took, 4, "s"))
    T.check("…it is not continued in another window (no \"Found\", no rows of another window)",
            "Found" not in r and "TextArea" not in r, r[:300])
    before_all = {n: text_of(obs, app, n) for n in (A, B, N1)}
    r, _, err = m.call("type_text", app=app, text="into the void ", element_index=in2)
    T.check("an action on the closed window is refused (target closed), naming the windows left",
            err and "has closed" in r and "Nothing was done" in r and m.meta().get("status") == "withheld", r[:300])
    after_all = {n: text_of(obs, app, n) for n in (A, B, N1)}
    T.check("…and no other window got its text", before_all == after_all, repr(after_all))
    t, _, err = m.call("get_app_state", app=app, screenshot=False)
    T.check("the next plain read says the window closed before showing another",
            not err and "has closed" in t and L.header(t)[1] != wid_n2, t[-400:])
    closer.close()

    # ---- AnyCU restarts mid-call ---------------------------------------------------
    t, _, _ = m.call("get_app_state", app=app, window=G, screenshot=False)
    ig = area(t)
    rt.fault("exit_before_end", "type_text")
    th, box = L.in_thread(lambda: m.call("type_text", app=app, text="Crash ", element_index=ig))
    gone = rt.wait_gone()
    rt.start()
    th.join(timeout=20)
    r, _, err = box.get("r", ("", None, None))
    T.check("runtime died right after the input went out: the call comes back \"outcome unknown\", not run again",
            gone and err and "outcome is unknown" in r and "not run again" in r and m.meta().get("status") == "unknown",
            r[:300] + str(box.get("error")))
    obs2 = rt.mcp(client="observer")
    v = text_of(obs2, app, G)
    T.check("…the text is there once (the first run did type it; no second run)", v == "Crash", repr(v))
    t, _, err = m.call("get_app_state", app=app, window=G, screenshot=False)
    ig = area(t)
    rt.fault("exit_after_end", "type_text")
    th, box = L.in_thread(lambda: m.call("type_text", app=app, text="Done ", element_index=ig))
    gone = rt.wait_gone()
    rt.start()
    th.join(timeout=20)
    r, _, err = box.get("r", ("", None, None))
    T.check("runtime died after the call ended: the resend is told it had finished, with what it did",
            gone and not err and "already finished" in r and "not run again" in r and "Typed" in r
            and m.meta().get("replayed") is True, r[:300] + str(box.get("error")))
    obs3 = rt.mcp(client="observer")
    v = text_of(obs3, app, G)
    T.check("…once", v is not None and v.count("Done") == 1 and v.count("Crash") == 1, repr(v))
    r, _, err = m.call("type_text", app=app, text="more", element_index=ig)
    T.check("after a restart an old element_index asks for a fresh look (no guess at the window)",
            err and "get_app_state" in r, r[:200])
    t, _, err = m.call("get_app_state", app=app, window=G, screenshot=False)
    ig = area(t)

    # ---- the user's Pause and Stop -------------------------------------------------------
    rt.control("pause_all")
    th, box = L.in_thread(lambda: m.call("type_text", app=app, text="held ", element_index=ig))
    time.sleep(1.0)
    v = text_of_cli(pid, G)
    T.check("Pause holds a call that arrives: nothing is typed while paused",
            th.is_alive() and (v is None or "held" not in v), repr(v))
    rt.control("resume_all")
    th.join(timeout=10)
    r, _, err = box.get("r", ("", None, None))
    T.check("Resume lets it through, checked against the window as it is then", not err and "Typed" in r, r[:200])
    # Stop while a wait is in flight, then calls after the Stop was acknowledged.
    th, box = L.in_thread(lambda: m.call("wait_for", app=app, text="never appears either", timeout=15))
    time.sleep(0.6)
    stopped_at = rt.control("stop_all")
    th.join(timeout=6)
    took = time.time() - stopped_at
    r, _, err = box.get("r", ("", None, None))
    T.check("Stop ends a call in flight within a second",
            err and "stopped" in r.lower(), r[:200], speed=(took, 2.5, "s"))
    v_before = text_of_cli(pid, G)
    results = [m.call("type_text", app=app, text="after stop ", element_index=ig) for _ in range(3)]
    results.append(m.call("press_key", app=app, key="cmd+a"))
    late = rt.mcp(client="late-connection")
    results.append(late.call("type_text", app=app, text="after stop ", element_index=ig))
    late.close()
    v_after = text_of_cli(pid, G)
    T.check("after Stop is acknowledged, no call of that agent sends input (old or new connection)",
            all(e and "stopped" in r.lower() for r, _, e in results) and v_before == v_after
            and "after stop" not in (v_after or ""), repr((v_after, [r[:60] for r, _, _ in results])))
    sent_after = [e for e in rt.activity()
                  if e.get("ts", 0) > stopped_at and e.get("decision") == "ok" and e.get("tool") not in ("task",)]
    T.check("…and the activity log has no action after the Stop", not sent_after, str(sent_after)[:300])


def text_of_cli(pid, title):
    """A window's text read by the dev CLI: the only reader left once the agent is stopped."""
    out = L.cli("tree", f"pid:{pid}@{title.lower()}")
    m = re.search(r'TextArea(?: value="(.*?)")?', out)
    return None if m is None else (m.group(1) or "")


if __name__ == "__main__":
    sys.exit(main())
