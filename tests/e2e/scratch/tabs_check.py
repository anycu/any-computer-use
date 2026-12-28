import os, re, subprocess, sys, time
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_chrome as C
from mcp_client import MCP

front = T.front_pid()
out = subprocess.run([C.FIXTURE, "start"], capture_output=True, text=True)
assert out.returncode == 0, out.stderr
env = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
pid = int(env["CHROME_PID"])
if T.front_pid() != front:
    C.activate(front)
proc, sock, log = T.start_headless("tabs", "allow_always", {"ANYCU_SCOPE_PIDS": str(pid)})
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
runtime = C.runtime_pids(sock)
app = f"pid:{pid}"
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name, detail if not cond else "")
def wid(text):
    m = re.search(r"window id (\d+)", text)
    return m and int(m.group(1))
def tabs(text):
    return re.findall(r'^\s*\[\d+\] (?:Radio ?Button|Tab)[^\n]*$', text, re.M)
try:
    t0 = time.time()
    a, _, e = mcp.call("open_window", app=app, url=env["URL"] + "links.html", screenshot=False)
    print("--- first open (%.1fs)\n" % (time.time() - t0) + a[:600])
    check("first open ok", not e)
    w1 = wid(a)
    t0 = time.time()
    b, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    print("--- second open (%.1fs)\n" % (time.time() - t0) + b[:900])
    check("second open ok", not e, b[:300])
    check("same window", wid(b) == w1, f"{w1} vs {wid(b)}")
    check("says new tab", "new tab of the window you already have" in b)
    check("no fallback note", "no New Tab button" not in b)
    s, _, _ = mcp.call("get_app_state", app=app, screenshot=False, full=True)
    print("--- tab rows\n" + "\n".join(tabs(s)))
    check("form page shown", "form.html" in s or "Form" in s)
    check("two tabs", len(tabs(s)) >= 2, str(len(tabs(s))))
    # same address again: nothing new
    c, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    check("same url again reuses", "nothing new was opened" in c and wid(c) == w1, c[:200])
    check("the agent is told, on the window's first open only, that it closes at the end",
          "eave nothing in it that the user needs" in a and "eave nothing in it that the user needs" not in b, a[:700])
    # no app: the user's default browser, here the only one the test may use
    n, _, e = mcp.call("open_window", url=env["URL"] + "form.html", screenshot=False)
    check("no app: opens in a browser, and says which app to use from then on",
          not e and re.match(r"Opened " + re.escape(env["URL"]) + r"form\.html in [^\n]*(the user's default browser|is no browser AnyCU can use here\))\. Use app=\"[^\"]+\" for this page\.\n", n), n[:300])
    check("…the same window there", wid(n) == w1, n[:300])
    n, _, e = mcp.call("open_window", screenshot=False)
    check("neither app nor url: refused", e and "Missing `app`" in n, n[:200])
    # additional=true still makes a window
    d, _, e = mcp.call("open_window", app=app, url=env["URL"] + "page2.html", additional=True, screenshot=False)
    check("additional opens a window", not e and wid(d) not in (None, w1), d[:200])
    # Chrome can activate itself a moment after its window appears; AnyCU gives the
    # front back within 2 s (engine open_window), so the check waits that long.
    for _ in range(20):
        if T.front_pid() == front:
            break
        time.sleep(0.1)
    check("front app unchanged", T.front_pid() == front, f"{front} -> {T.front_pid()}")
    # The end of the turn closes the agent's own windows, whatever they show; not the user's, and
    # not one the user has a part in. (T.TOUCH_FILE: marks this Chrome's windows as used by the user.)
    def end_turn():
        subprocess.run([T.BRIDGE, "turn-ended"], env={**os.environ, "ANYCU_SOCKET": sock}, timeout=5)
        time.sleep(4)
    def there(w):
        s, _, e = mcp.call("get_app_state", app=app, window=str(w), screenshot=False)
        return not e and wid(s) == w, s
    users = re.findall(r"\(id (\d+)\)", s)
    wd = wid(d)
    end_turn()
    check("turn end: both windows of the agent are closed", not there(w1)[0] and not there(wd)[0], there(w1)[1][:300])
    check("…the user's window is not", users and there(int(users[0]))[0], f"{users} {s[-300:]}")
    k, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    wk = wid(k)
    time.sleep(0.5)
    open(T.TOUCH_FILE, "w").write(str(pid))
    time.sleep(0.5)
    end_turn()
    kept, s = there(wk)
    check("turn end: a window the user used since stays open", not e and kept, s[:300])
    k, _, e = mcp.call("open_window", app=app, url=env["URL"] + "leave.html", screenshot=False)
    check("…and is the user's from then on: the next page gets a new window", not e and wid(k) not in (None, wk), k[:300])
    wk = wid(k)
    m = re.search(r'\[(\d+)\][^\n]*"Start a draft"', k)
    r, _, e = mcp.call("click", app=app, element_index=int(m.group(1)), expect_after="draft started") if m else ("no button: " + k[:300], None, True)
    end_turn()
    kept, s = there(wk)
    # "asked" shows once the question was answered (until then the page stands still at "draft started", and Chrome's
    # question is a window of its own); had the answer been Leave, the window would be gone.
    check("turn end: a page that asks before leaving keeps its window, and the question is gone",
          not e and kept and "leave status: asked" in s, r[:200] + s[:1500])
    check("front app unchanged by closing windows", T.front_pid() == front, f"{front} -> {T.front_pid()}")
finally:
    mcp.close()
    proc.terminate()
    for p in runtime:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
        if "AnyCU --headless" in cmd:
            os.kill(p, 15)
    print(subprocess.run([C.FIXTURE, "stop"], capture_output=True, text=True).stdout.strip())
    if T.front_pid() != front:
        C.activate(front)
print("OK" if ok else "FAILED")
