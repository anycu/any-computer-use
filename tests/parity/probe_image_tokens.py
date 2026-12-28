"""How much one get_app_state screenshot costs the model through Codex (and whether it is seen as
an image): the same one-call task with screenshot=false and screenshot=true, input tokens compared.
Two short codex exec runs on the light model. Needs an unlocked Mac and Calculator."""
import json
import subprocess
import sys

import bench as B
import run as R

MODEL = sys.argv[1] if len(sys.argv) > 1 else "gpt-6-luna"


def one(shot):
    rt = B.start_runtime("imgprobe", {"ANYCU_SCOPE_PIDS": ",".join(map(str, sorted(B.pids("Calculator"))))})
    try:
        prompt = (f"Call get_app_state once with app=\"Calculator\", full=false, screenshot={str(shot).lower()}. "
                  "Then answer in one short line: the number on Calculator's display, and the colour of its "
                  "\"=\" key if you can see it in a screenshot (say \"no image\" if you got none). "
                  "Make no other call.")
        cmd = R.codex_args("anycu", rt.sock, MODEL, "low") + [prompt]
        p = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=180)
        usage, msg, calls = None, "", 0
        for line in p.stdout.splitlines():
            try:
                e = json.loads(line)
            except ValueError:
                continue
            it = e.get("item") or {}
            if e.get("type") == "turn.completed":
                usage = e.get("usage")
            if e.get("type") == "item.completed" and it.get("type") == "agent_message":
                msg = it.get("text", "")
            if e.get("type") == "item.completed" and it.get("type") == "mcp_tool_call":
                calls += 1
        return {"screenshot": shot, "calls": calls, "usage": usage, "answer": msg[:200]}
    finally:
        rt.stop()


if __name__ == "__main__":
    subprocess.run(["open", "-g", "-a", "Calculator"])
    for shot in (False, True):
        print(json.dumps(one(shot)))
