import os, re, subprocess, sys, time
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_chrome as C
from mcp_client import MCP
pid, url, bench = int(sys.argv[1]), sys.argv[2], sys.argv[3]
front = T.front_pid()
proc, sock, log = T.start_headless("collect", "allow_always", {"ANYCU_SCOPE_PIDS": str(pid)})
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
runtime = C.runtime_pids(sock)
app = f"pid:{pid}"
res = []
def check(name, cond, detail=""):
    res.append(bool(cond)); print(("PASS " if cond else "FAIL ") + name, "" if cond else f"  <- {detail}")
try:
    t, _, e = mcp.call("open_window", app=app, url=url + "virtual.html", additional=True, screenshot=False)
    m = re.search(r'\[(\d+)\] [^\n]*Turn 3 of 300', t) or re.search(r'\[(\d+)\] [^\n]*"Transcript"', t)
    print("target row:", m and m.group(0)[:90])
    t0 = time.time()
    r, _, e = mcp.call("scroll", app=app, direction="down", collect=True, element_index=int(m.group(1)))
    dt = time.time() - t0
    print(r[:230].replace("\n", " | ")); print("...", r[-160:].replace("\n", " | "))
    turns = [int(x) for x in re.findall(r"Turn (\d+) of 300", r)]
    check("one call returned every turn", sorted(set(turns)) == list(range(1, 301)), f"{len(set(turns))} of 300; missing {sorted(set(range(1,301))-set(turns))[:12]}")
    check("each turn once, in order", turns == sorted(turns) and len(turns) == len(set(turns)), f"{len(turns)} lines for {len(set(turns))} turns")
    names = len(re.findall(r"^Speaker (?:One|Two)$", r, re.M))
    check("repeated speaker names are kept", names == 300, f"{names} of 300")
    check("front app unchanged", T.front_pid() == front)
    print(f"took {dt:.1f} s, {len(r)} characters")
finally:
    mcp.close(); proc.terminate()
    for p in runtime:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
        if "AnyCU --headless" in cmd:
            os.kill(p, 15)
print("RESULT", sum(res), "of", len(res))
