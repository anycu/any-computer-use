"""Appshot: the user's picture and text of the window in front, read by an agent. Run it with
`scripts/check.sh appshot`: it puts Activity Monitor (a blocked app) and Calculator in front for a moment
each, so it doesn't matter what is in front when it starts."""
import os, subprocess, sys, time
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_session as S
from mcp_client import MCP

def fronts():
    """The app in front and the owner of the front window: an Appshot needs both to be the same app."""
    return T.front_pid(), next((w["pid"] for w in S.windows() if w["layer"] == 0), None)
def changed(name, pid, now):
    other = next((p for p in now if p != pid), None)
    return (f"the front app changed: {name} → {S.app_name(other)} "
            f"(front app: {S.app_name(now[0])}, front window: {S.app_name(now[1])})")
def appshot_of(name, pid):
    """Puts the app in front and takes an Appshot: (what AnyCU said, None), or (None, why it says nothing
    about AnyCU: the app didn't get to the front, or didn't stay there)."""
    for _ in range(3):
        subprocess.run(["open", "-a", name], capture_output=True)
        end = time.time() + 5
        while (now := fronts()) != (pid, pid) and time.time() < end:
            time.sleep(0.1)
        if now == (pid, pid):
            break
    else:
        return None, changed(name, pid, now)
    print(f"note: in front before the Appshot: {name} ({pid})")
    watch = S.FrontWatch([pid])
    said = app.appshot()
    now, why = fronts(), watch.change()
    watch.done.set()
    if now != (pid, pid):
        why = changed(name, pid, now)
    print("note: AnyCU said:", said)
    return (None, why) if why else (said, None)
idle = T.owner_idle()
assert idle == "?" or float(idle) > 60, "the Mac is in use: run this when it is idle"
front = T.front_pid()
print("note: in front at the start:", S.app_name(front))
APPS = ("Activity Monitor", "Calculator")
had = {n: T.pids_of(n) for n in APPS}
for n in APPS:
    subprocess.run(["open", "-g", "-a", n])
time.sleep(1.5)
monitor, calc = (min(T.pids_of(n)) for n in APPS)
app = S.App("shots", str(calc), ANYCU_APPSHOTS="1")
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": app.sock})
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name, detail if not cond else "")
try:
    s, _, e = mcp.call("get_app_state", app="appshot")
    check("no Appshot until the user takes one", e and "no Appshot" in s, s[:200])
    said, why = appshot_of("Activity Monitor", monitor)
    if why:
        S.skip("no Appshot of a blocked app", why)
    else:
        s, _, e = mcp.call("get_app_state", app="appshot")
        check("no Appshot of a blocked app", said.startswith("AnyCU takes no Appshots of") and e and "no Appshot" in s,
              f"{said} / {s[:200]}")
    said, why = appshot_of("Calculator", calc)
    if why:
        S.skip("the agent reads the Appshot: text and picture", why)
        S.skip("listed for agents", why)
    else:
        s, im, e = mcp.call("get_app_state", app="appshot")
        print(s[:260])
        check("the agent reads the Appshot: text and picture",
              not e and "Appshot the user took of Calculator" in s and len(im) == 1, f"{said} / {s[:300]}")
        apps, _, _ = mcp.call("list_apps")
        check("listed for agents", "appshot — the user's Appshot of Calculator" in apps, apps[-300:])
finally:
    mcp.close()
    app.stop()
    T.bring_back(front)
    for n in APPS:
        for pid in T.pids_of(n) if not had[n] else ():
            subprocess.run(["kill", str(pid)])
print("OK" if ok else "FAILED")
