import os, re, subprocess, sys, time, base64
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_chrome as C
from mcp_client import MCP
pid, url, bench = int(sys.argv[1]), sys.argv[2], sys.argv[3]
SP = os.path.dirname(os.path.abspath(__file__))
def last():
    lines = [l for l in open(os.path.join(bench, "server.log")) if "/log?who=agent" in l]
    return re.sub(r"t=\d+&", "", re.search(r"n=\S+", lines[-1]).group(0)) if lines else ""
front = T.front_pid()
proc, sock, log = T.start_headless("lazy", "allow_always", {"ANYCU_SCOPE_PIDS": str(pid)})
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
runtime = C.runtime_pids(sock)
app = f"pid:{pid}"
ok = True
def check(name, cond, detail=""):
    global ok; ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name, "" if cond else detail)
try:
    t, im, e = mcp.call("open_window", app=app, url=url + "lazy.html?agent", additional=True)
    print(t[:330]); print("...", t[-900:])
    wid = int(re.search(r"window id (\d+)", t).group(1))
    time.sleep(4.5)
    a = last(); time.sleep(2.2); b = last()
    print("page says:", a, "|", b)
    fa, fb = int(re.search(r"frames=(\d+)", a).group(1)), int(re.search(r"frames=(\d+)", b).group(1))
    check("page is visible while the user's windows are in front", "vis=visible" in b, b)
    check("page keeps drawing (frames advance)", fb > fa + 30, f"{fa}->{fb}")
    check("first section loaded", "Loaded: s1 content" in t or "Loaded: s1 content" in mcp.call("get_app_state", app=app, full=True, screenshot=False)[0])
    for _ in range(3):
        r, _, _ = mcp.call("scroll", app=app, direction="down", pages=1)
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    print("STATE TAIL", s[-700:])
    check("sections below load after scrolling", "Loaded: s2 content" in s and "Loaded: s3 content" in s, re.findall(r"Loaded[^\"]*|Loading…", s))
    if im:
        raw = base64.b64decode(im[0]["data"]); open(os.path.join(SP, "lazy.jpg"), "wb").write(raw)
        check("screenshot has content", len(raw) > 30000, str(len(raw)))
    check("front app unchanged", T.front_pid() == front, f"{front}->{T.front_pid()}")
    print(subprocess.run([os.path.join(ROOT, "scripts/anycu.sh"), "cli", "winmove", app, str(wid), "0", "0", "x"], capture_output=True, text=True).stdout[-200:])
finally:
    mcp.close(); proc.terminate()
    for p in runtime:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
        if "AnyCU --headless" in cmd:
            os.kill(p, 15)
print("RESULT", "ok" if ok else "FAILED")
