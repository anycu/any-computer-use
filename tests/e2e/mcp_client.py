"""Minimal MCP stdio client for end-to-end tests of anycu-mcp."""
import json
import os
import subprocess
import sys

# Where tests put their files (scripts/dev-env.sh says where that is).
SCRATCH = os.environ.get("ANYCU_DEV_SCRATCH") or sys.exit("Run `source scripts/dev-env.sh` first.")


class MCP:
    def __init__(self, binary, client="e2e-test", env=None, elicit=None):
        """`elicit`: this client shows questions in its chat, and answers each with that action ("accept", …)."""
        self.elicit, self.asked = elicit, []
        self.p = subprocess.Popen(
            [binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, env={**os.environ, **(env or {})},
        )
        self.n = 0
        r = self.rpc("initialize", {"protocolVersion": "2025-06-18", "clientInfo": {"name": client, "version": "1"},
                                    "capabilities": {"elicitation": {}} if elicit else {}})
        assert r["result"]["serverInfo"]["name"] == "anycu", r
        self.notify("notifications/initialized")

    def notify(self, method, params=None):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()

    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError("bridge exited: " + self.p.stderr.read())
            m = json.loads(line)
            if m.get("method") == "elicitation/create":
                self.asked.append(m["params"]["message"])
                self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": {"action": self.elicit}}) + "\n")
                self.p.stdin.flush()
            elif "method" not in m:
                return m

    def call(self, tool, **args):
        r = self.rpc("tools/call", {"name": tool, "arguments": args})["result"]
        # The whole result of the last call: `_meta` carries the call's facts (status, window, timings).
        self.last = r
        text = "\n".join(c["text"] for c in r["content"] if c["type"] == "text")
        images = [c for c in r["content"] if c["type"] == "image"]
        return text, images, r["isError"]

    def meta(self):
        """The last call's facts (`_meta["io.github.anycu/result"]`), or {}."""
        return (getattr(self, "last", None) or {}).get("_meta", {}).get("io.github.anycu/result", {})

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=5)
