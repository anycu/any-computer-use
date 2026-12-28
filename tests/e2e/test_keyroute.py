"""Release test for the background-keys incident.

What happened: text typed for a background TextEdit was delivered to the app the user had in
front (the keys followed a window-server routing that had gone stale across a screen lock), and
its line breaks pressed Return there.

Run:  python3 tests/e2e/test_keyroute.py
Needs a dev build in dist/. A small window ("AnyCU key holder", tests/tools/keyholder.swift)
comes to the front and holds the keyboard for the whole test, so a key that leaks lands there,
is counted, and can't reach a real app. It takes the front, so scripts/check.sh runs this only
on an idle Mac.

What is asserted: with another app holding the keyboard, the incident's exact calls (select all,
then several lines typed with no element named) put the text in the background document and
send nothing to the holder; keys that must be real keys (arrows, a calculation) arrive in their
app and not in the holder; and when the key route can't be trusted (forced here; in real use:
the app was running while the Mac was locked and hasn't been in front since) no key is sent at
all, the call says how the user can hand the app back, and the routes that need no keys still
work.

Not covered here: the stale routing itself. It needs a screen lock with an app launched during
it, and unlocking needs the user.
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
import test_chrome as C  # noqa: E402

HOLDER = os.path.join(L.DEV, "parity/bin/keyholder")


def keys(log):
    """Key lines the holder received (everything but its "ready" and "fullscreen" lines)."""
    try:
        with open(log) as f:
            return [line.strip() for line in f if line.strip() and not line.startswith(("ready", "fullscreen"))]
    except OSError:
        return []


def start(app, *args):
    before = T.pids_of(app)
    subprocess.run(["open", "-n", "-g", "-a", app, *args])
    for _ in range(80):
        new = T.pids_of(app) - before
        if new:
            return next(iter(new))
        time.sleep(0.1)
    return None


def build_holder():
    """Builds the key holder if it is missing or old. Returns what went wrong, or None."""
    if not os.path.exists(HOLDER) or os.path.getmtime(HOLDER) < os.path.getmtime(
            os.path.join(T.ROOT, "tests/tools/keyholder.swift")):
        os.makedirs(os.path.dirname(HOLDER), exist_ok=True)
        b = subprocess.run(["swiftc", "-O", os.path.join(T.ROOT, "tests/tools/keyholder.swift"), "-o", HOLDER],
                           capture_output=True, text=True)
        if b.returncode != 0:
            return b.stderr[-400:]
    return None


def main():
    why = build_holder()
    if why:
        print("FAIL the key holder did not build: " + why)
        return 1
    d = tempfile.mkdtemp(prefix="us-keyroute-")
    doc = os.path.join(d, f"keyroute-{os.getpid()}.txt")
    with open(doc, "w") as f:
        f.write("old text")
    front = T.front_pid()
    te = start("TextEdit", doc)
    calc = start("Calculator")
    if te is None or calc is None:
        print("FAIL could not start the test's own TextEdit and Calculator")
        return 1
    time.sleep(2.0)
    log = os.path.join(d, "holder.log")
    holder = subprocess.Popen([HOLDER, log])
    for _ in range(50):
        if os.path.exists(log) and "ready" in open(log).read():
            break
        time.sleep(0.1)
    rt = L.Runtime("keyroute", pids=[te, calc])
    m = rt.mcp(client="plain-mcp")
    try:
        T.check("the key holder is in front and holds the keyboard", T.front_pid() == holder.pid,
                f"front {T.front_pid()} holder {holder.pid}")
        run(rt, m, f"pid:{te}", f"pid:{calc}", log, os.path.basename(doc))
        T.check("in the whole test, not one key reached the app holding the keyboard", keys(log) == [], str(keys(log)))
    finally:
        m.close()
        rt.stop()
        holder.terminate()
        for p in (te, calc):
            subprocess.run(["kill", str(p)])
        if front:
            C.activate(front)
    return L.finish("keyroute", {"runtime_log": rt.log})


def run(rt, m, te, calc, log, title):
    def doc_text():
        t, _, _ = m.call("get_app_state", app=te, window=title, full=True, screenshot=False)
        v = re.search(r'TextArea(?: value="(.*?)")?(?: focused| selected)*$', t, re.M)
        return t, (v.group(1) or "") if v else None

    t, _ = doc_text()
    ia = L.ref(t, r"TextArea")

    # ---- the incident's calls -------------------------------------------------------------
    r, _, err = m.call("batch", app=te, steps=[
        {"tool": "press_key", "key": "cmd+a"},
        {"tool": "type_text", "text": "Agenda\nBudget review\nHiring plan\nLaunch date"},
    ])
    _, v = doc_text()
    T.check("the incident's batch (select all, then four lines with no element named) lands in the document",
            not err and v is not None and v.startswith("Agenda") and "Launch date" in v and "old text" not in v,
            r[:300] + repr(v))
    T.check("…with no key sent at all (the text went in through Accessibility)", "no keys were sent" in r, r[:300])
    T.check("…and nothing reached the app holding the keyboard", keys(log) == [], str(keys(log)))

    r, _, err = m.call("type_text", app=te, text="\nOne more line", element_index=ia)
    _, v = doc_text()
    T.check("a line break typed into a named field is text there, not a Return anywhere else",
            not err and v is not None and "One more line" in v and keys(log) == [], r[:200] + str(keys(log)))

    # ---- keys that have to be real keys -----------------------------------------------------
    r, _, err = m.call("press_key", app=te, key="left")
    T.check("an arrow key for the background document doesn't reach the holder", keys(log) == [], r[:200] + str(keys(log)))
    r, _, err = m.call("get_app_state", app=calc, screenshot=False)
    r, _, err = m.call("type_text", app=calc, text="17*23=")
    time.sleep(0.4)
    t = T.calculator(m, calc)
    T.check("keys typed for a background Calculator arrive there (391) and not in the holder",
            not err and T.display(t, 391) and keys(log) == [], r[:200] + t[:200] + str(keys(log)))

    # ---- the route can't be trusted: no key goes out ----------------------------------------
    rt.fault("key_route_uncertain", "press_key")
    r, _, err = m.call("press_key", app=te, key="right")
    T.check("uncertain key route: the key is withheld, and the call says so and how to hand the app back",
            err and "can't be sure keys would reach" in r and "No key was sent" in r and "click once" in r
            and m.meta().get("status") == "withheld", r[:400])
    r, _, err = m.call("type_text", app=calc, text="2+2=")
    time.sleep(0.3)
    t = T.calculator(m, calc)
    T.check("…also for typed keys (Calculator keeps showing 391)",
            err and "No key was sent" in r and T.display(t, 391), r[:300] + t[:200])
    T.check("…and nothing reached the holder", keys(log) == [], str(keys(log)))
    r, _, err = m.call("batch", app=te, steps=[
        {"tool": "press_key", "key": "cmd+a"},
        {"tool": "type_text", "text": "Still works without keys"},
    ])
    _, v = doc_text()
    T.check("the routes that need no keys still work while the key route is uncertain",
            not err and v == "Still works without keys", r[:300] + repr(v))
    b = L.ref(m.call("get_app_state", app=calc, full=True, screenshot=False)[0], r'Button[^\n]*"All Clear"|Button[^\n]*"Clear"')
    r, _, err = m.call("click", app=calc, element_index=b)
    T.check("…and so do the controls themselves (a button pressed through Accessibility)", not err, r[:200])

    # ---- back to an observed route ------------------------------------------------------------
    rt.fault("key_route_observed", "press_key")
    r, _, err = m.call("press_key", app=te, key="left")
    T.check("with the route known again, keys go out again (and still not to the holder)",
            not err and keys(log) == [], r[:200] + str(keys(log)))


if __name__ == "__main__":
    sys.exit(main())
