"""By hand only, never part of a suite: a bridge goes on after AnyCU's files are really replaced.

Run:  python3 tests/e2e/manual_bridge_update.py <old AnyCU.app> <new AnyCU.app>
Two *different* dev builds (scripts/build-app.sh), both signed with the same certificate and both with
`--handover` in their bridge. They are copied to a scratch folder; the given ones are not touched.

macOS's syspolicyd crashes, and the user is logged out, when a program's file goes soon after its start
(AGENTS.md, Verify). So: every program has run for WAIT seconds before its file moves, and it is moved by rename.
Then the old app is deleted, as the installer does: macOS gives no path any more for a program whose file is deleted,
and the app has to know the bridge all the same. The script prints the folder to delete later.
It opens no window and only calls list_apps.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(__file__))
from mcp_client import MCP  # noqa: E402

WAIT = 30

old, new = (os.path.abspath(p) for p in sys.argv[1:3])
d = tempfile.mkdtemp(prefix="us-bridge-", dir="/tmp")
app = os.path.join(d, "AnyCU.app")
for src, to in [(old, app), (new, app + ".new")]:
    subprocess.run(["ditto", src, to], check=True)
sock = os.path.join(d, "s")
env = {"ANYCU_DIR": os.path.join(d, "state"), "ANYCU_SOCKET": sock, "ANYCU_AUTO_APPROVE": "deny"}


def headless():
    if os.path.exists(sock):
        os.remove(sock)
    p = subprocess.Popen([os.path.join(app, "Contents/MacOS/AnyCU"), "--headless"], env={**os.environ, **env})
    for _ in range(100):
        if os.path.exists(sock):
            return p
        time.sleep(0.1)
    p.kill()
    sys.exit("the app did not start")


def stop(p):
    p.terminate()
    p.wait(timeout=20)


runtime = headless()
bridge = MCP(os.path.join(app, "Contents/MacOS/anycu-mcp"), env=env)
try:
    text, _, err = bridge.call("list_apps")
    assert not err, text
    print(f"works before the update (bridge {bridge.p.pid}); waiting {WAIT} s before its file moves")
    time.sleep(WAIT)
    stop(runtime)
    os.rename(app, app + ".old")
    os.rename(app + ".new", app)
    shutil.rmtree(app + ".old")
    runtime = headless()
    text, _, err = bridge.call("list_apps")
    ok = not err and "AnyCU was updated" in text and bridge.p.poll() is None
    print("PASS: the same bridge process answered after the update" if ok else f"FAIL: {text[-600:]}")
    text, _, err = bridge.call("list_apps")
    ok = ok and not err and "AnyCU was updated" not in text
    print("PASS: and the next call is an ordinary one" if ok else f"FAIL: {text[-600:]}")
finally:
    bridge.close()
    stop(runtime)
    print(f"Delete later, not now: {d}")
sys.exit(0 if ok else 1)
