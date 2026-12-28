"""Release tests: a window of the agent's own is opened once, found again, and never mistaken.

Run:  python3 tests/e2e/test_windows.py
Needs a dev build in dist/ (scripts/build-app.sh). Works in Finder, on scratch folders this test
creates in the temporary folder (the test scope allows only those). Finder windows open in the
background behind whatever is in front; no key is posted. The test closes its windows by id
before it deletes its folders.

What is injected (dev builds only): the reply to open_window is lost after the window was
created; the window "doesn't show up in time" (a slow app); its first read fails; another
window arrives at the same moment (the "user" opens a folder too).

What is asserted, by counting Finder's windows through the dev CLI (a separate process, not the
session under test): exactly one window per folder asked for, however often open_window had to
be called; the workspace is bound to it also when its first read failed; a window that was
already open is used but never called the agent's; the end of the task names only the windows
the agent created.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
import test_engine as T  # noqa: E402
import release_lib as L  # noqa: E402

# Scratch folders in the system's temporary folder (resolved: the test scope compares real paths).
BASE = os.path.realpath(tempfile.mkdtemp(prefix="us-release-bench-"))
NAMES = ["Alpha rel", "Beta rel", "Gamma rel", "Delta rel", "Epsilon rel", "Zeta rel"]


def finder_pid():
    out = subprocess.run(["pgrep", "-x", "Finder"], capture_output=True, text=True).stdout.split()
    return int(out[0]) if out else None


def main():
    fpid = finder_pid()
    if fpid is None:
        print("FAIL Finder is not running")
        return 1
    for n in NAMES:
        os.makedirs(os.path.join(BASE, n))
        with open(os.path.join(BASE, n, f"{n} file.txt"), "w") as f:
            f.write(n)
    front = T.front_pid()
    rt = L.Runtime("windows", pids=[fpid], roots=[BASE])
    m = rt.mcp(client="plain-mcp")
    try:
        run(rt, m, fpid)
        T.check("the front app never changed to Finder", T.front_pid() != fpid or front == fpid,
                f"front {T.front_pid()}")
    finally:
        # Close the test's windows by id (never by a title that could be the user's), then
        # delete the folders (a window whose folder disappears would jump to another folder).
        for wid, title in L.windows_of(fpid):
            if title in NAMES:
                L.close_window(fpid, wid)
        left = [t for _, t in L.windows_of(fpid) if t in NAMES]
        T.check("the test closed its own Finder windows", not left, str(left))
        m.close()
        rt.stop()
        if not left:
            shutil.rmtree(BASE, ignore_errors=True)
    return L.finish("windows", {"runtime_log": rt.log})


def run(rt, m, fpid):
    path = {n: os.path.join(BASE, n) for n in NAMES}
    A, B, G, D, E, Z = NAMES

    def count(name):
        return sum(1 for _, t in L.windows_of(fpid) if t == name)

    # ---- a lost reply after the window was created --------------------------------------
    rt.fault("drop_reply", "open_window")
    r, _, err = m.call("open_window", app="Finder", path=path[A], screenshot=False)
    T.check("lost reply after open_window: the bridge gets the result of the call that opened it",
            not err and "window of your own" in r and m.meta().get("replayed") is True, r[:200] + str(m.meta()))
    T.check("…and there is exactly one window for that folder", count(A) == 1, str(L.windows_of(fpid)))
    title, wid_a = L.header(r)
    r, _, err = m.call("open_window", app="Finder", path=path[A], screenshot=False)
    T.check("asking again for the same folder returns the window the agent has (nothing new opens)",
            not err and "nothing new was opened" in r and L.header(r)[1] == wid_a and count(A) == 1
            and m.meta().get("status") == "already_satisfied", r[:240])

    # ---- the window shows up late (the call reports it didn't come) ----------------------
    rt.fault("open_miss", "open_window")
    r, _, err = m.call("open_window", app="Finder", path=path[B], screenshot=False)
    T.check("a window that isn't seen in time: the call says so, and that the next call will take it",
            err and "didn't show a new window" in r and "takes it" in r, r[:300])
    time.sleep(0.5)
    T.check("…Finder did open it (the situation a blind retry would duplicate)", count(B) == 1, str(L.windows_of(fpid)))
    r, _, err = m.call("open_window", app="Finder", path=path[B], screenshot=False)
    T.check("the retry reconciles: it takes the window the first call opened, and opens nothing",
            not err and "had already opened this window" in r and L.header(r)[0] == B and count(B) == 1,
            r[:300] + str(L.windows_of(fpid)))

    # ---- the first read of the new window fails ------------------------------------------
    rt.fault("read_fail", "open_window")
    r, _, err = m.call("open_window", app="Finder", path=path[G], screenshot=False)
    if err and "didn't show a new window" in r:
        # Finder itself can stall (seen once: 5.1 s between the request and its opening the folder). The
        # call then says so, as checked above, and the next one takes the window: the fault is still
        # waiting for its read.
        print("NOTE Finder took longer than the call waits; the window is taken by a second call")
        time.sleep(2.0)
        r, _, err = m.call("open_window", app="Finder", path=path[G], screenshot=False)
    wid_g = re.search(r"window id (\d+)", r)
    T.check("first read fails: the call still reports the window it opened, and says not to open another",
            not err and wid_g and "couldn't be read yet" in r and "don't open another" in r, r[:300])
    t, _, err = m.call("get_app_state", app="Finder", screenshot=False)
    T.check("…and the workspace is bound to it: a plain read shows that window",
            not err and L.header(t) == (G, int(wid_g.group(1)) if wid_g else -1) and count(G) == 1, t[:200])

    # ---- another window arrives at the same moment ---------------------------------------
    def also_open():
        time.sleep(0.05)
        subprocess.run(["open", "-g", path[E]])
    th, _ = L.in_thread(also_open)
    r, _, err = m.call("open_window", app="Finder", path=path[D], screenshot=False)
    th.join()
    time.sleep(0.6)
    T.check("two windows arrive together: the agent gets the one showing its folder",
            not err and L.header(r)[0] == D and count(D) == 1 and count(E) == 1, r[:200] + str(L.windows_of(fpid)))

    # ---- a window that was already open is never the agent's ------------------------------
    r, _, err = m.call("open_window", app="Finder", path=path[E], screenshot=False)
    T.check("a folder already open in a window: that window is used, and called not the agent's",
            not err and "already open" in r and "not a window you opened" in r and count(E) == 1, r[:300])
    subprocess.run(["open", "-g", path[Z]])
    time.sleep(1.2)
    r, _, err = m.call("open_window", app="Finder", path=path[Z], screenshot=False)
    T.check("…also for one opened before the agent ever asked", not err and "not a window you opened" in r
            and count(Z) == 1, r[:300])

    # ---- the end of the task names only what the agent created ----------------------------
    env = {**os.environ, "ANYCU_SOCKET": rt.sock}
    subprocess.run([T.BRIDGE, "turn-ended"], env=env)
    end = None
    for _ in range(60):
        ends = [e for e in rt.activity() if e.get("tool") == "task" and "its turn ended" in e.get("summary", "")]
        if ends:
            end = ends[-1]["summary"]
            break
        time.sleep(0.1)
    T.check("turn end: the windows the agent created are named as left open (they show something)",
            end is not None and all(n in end for n in (A, B, G, D)), str(end))
    T.check("…and the windows that were already open are not claimed", end is not None and E not in end and Z not in end,
            str(end))
    T.check("…and none of them was closed (only a blank window the agent created ever is)",
            all(count(n) == 1 for n in NAMES), str(L.windows_of(fpid)))


if __name__ == "__main__":
    sys.exit(main())
