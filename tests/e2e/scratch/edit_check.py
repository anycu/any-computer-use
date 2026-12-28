import os, re, subprocess, sys, time, urllib.parse
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_chrome as C
from mcp_client import MCP
pid, url, bench = int(sys.argv[1]), sys.argv[2], sys.argv[3]
def truth(what_prefix):
    """Last value the page itself reported for events starting with what_prefix."""
    v = None
    for l in open(os.path.join(bench, "server.log")):
        m = re.search(r"GET /log\?(\S+)", l)
        if not m: continue
        q = urllib.parse.parse_qs(m.group(1))
        if q.get("what", [""])[0].startswith(what_prefix):
            v = (q["what"][0], q.get("value", [""])[0])
    return v
front = T.front_pid()
proc, sock, log = T.start_headless("edit", "allow_always", {"ANYCU_SCOPE_PIDS": str(pid), "ANYCU_KEEP_DRAWING": os.environ.get("KD", "1")})
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
runtime = C.runtime_pids(sock)
app = f"pid:{pid}"
res = []
def check(name, cond, detail=""):
    res.append(bool(cond)); print(("PASS " if cond else "FAIL ") + name, "" if cond else f"  <- {detail}")
def idx(t, pat):
    m = re.search(r"\[(\d+)\] " + pat, t); return m and int(m.group(1))
def scenario(tag, t):
    rich, body = idx(t, r'[^\n]*"Rich notes"'), idx(t, r'TextArea "Body"')
    print(f"== {tag}: rich={rich} body={body}")
    r, _, e = mcp.call("click", app=app, element_index=rich)
    print("  click:", r[:160].replace("\n", " "))
    r, _, e = mcp.call("press_key", app=app, key="x")
    time.sleep(0.4); v = truth("rich.input")
    check(f"{tag}: click puts the caret inside the rich text and a key lands there", v and "x" in v[1] and v[1] not in ("xOld rich",), f"page says {v}; tool: {r[:140]}")
    r, _, e = mcp.call("select_text", app=app, element_index=rich, text="Old")
    print("  select:", r[:200].replace("\n", " "))
    r, _, e = mcp.call("press_key", app=app, key="Delete")
    time.sleep(0.4); v = truth("rich.input")
    check(f"{tag}: select_text then Delete removes exactly the selection", v and "Old" not in v[1] and "rich" in v[1].replace("x", ""), f"page says {v}; tool: {r[:140]}")
    r, _, e = mcp.call("select_text", app=app, element_index=body, text="")
    r, _, e = mcp.call("paste", app=app, text="New body")
    time.sleep(0.4); v = truth("body.input")
    check(f"{tag}: select all then paste replaces the text", v and v[1] == "New body", f"page says {v}; tool: {r[:160]}")
    r, _, e = mcp.call("select_text", app=app, element_index=rich, text="")
    r, _, e = mcp.call("paste", app=app, text="**Bold** line", format="markdown")
    time.sleep(0.4); v = truth("rich.input")
    check(f"{tag}: select all then formatted paste replaces the rich text", v and v[1].strip() == "Bold line", f"page says {v}; tool: {r[:200]}")
try:
    t, _, e = mcp.call("open_window", app=app, url=url + "occluded.html?agent", additional=True, screenshot=False)
    time.sleep(1)
    t, _, e = mcp.call("get_app_state", app=app, full=True, screenshot=False)
    scenario("agent window KD=" + os.environ.get("KD", "1"), t)
    check("front app unchanged", T.front_pid() == front)
finally:
    mcp.close(); proc.terminate()
    for p in runtime:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
        if "AnyCU --headless" in cmd:
            os.kill(p, 15)
print("RESULT", sum(res), "of", len(res))
