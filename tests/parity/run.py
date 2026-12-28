#!/usr/bin/env python3
"""Side-by-side: the same prompt through Codex's own computer use and through Codex with
AnyCU (for that session only), scored from the bench itself.

  python3 tests/parity/run.py                           every task, both sides, 3 runs each
  python3 tests/parity/run.py --tasks calc,note --runs 1 --arms anycu
  python3 tests/parity/run.py --list

Arms:
  codex       `codex exec` with the user's config: its own computer use (`mcp__cua_repl`).
  anycu  `codex exec` with AnyCU added for that session (`-c mcp_servers.anycu=…`,
              a headless dev runtime with a test scope and auto-approve) and Codex's own computer
              use turned off for that session. No setting of Codex's is changed.

Every run: wait for an unlocked Mac idle 3 minutes (--idle), build the task's bench, run
`codex exec --json` with stdin closed and a timeout, then judge from the bench, count windows
left open, close only windows that appeared during the run, and delete the bench. Results go
to tests/parity/results/<time>.json; `scoreboard.py` turns them into a table.

Recorded per run: success, wrong targets, false "done", wall time, round trips (tool calls),
shell commands, tokens, windows left open, focus taken from the user (front app changes),
approvals asked (AnyCU), and the Codex, ChatGPT and AnyCU versions.
"""
import argparse
import datetime
import json
import os
import re
import statistics
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench as B  # noqa: E402
import tasks as TK  # noqa: E402

RESULTS = os.path.join(HERE, "results")
EMPTY = os.path.join(B.DEV, "empty")
TOOLS = ["list_apps", "get_app_state", "click", "set_value", "type_text", "press_key", "scroll", "drag", "paste",
         "select_text", "perform_secondary_action", "open_window", "select", "find", "wait_for", "batch"]


def log(msg):
    print(f"{datetime.datetime.now():%H:%M:%S} {msg}", flush=True)


def versions():
    def out(args):
        try:
            return B.sh(args, timeout=30).stdout.strip()
        except Exception as e:  # noqa: BLE001
            return f"? ({e})"
    plist = lambda app: out(["defaults", "read", f"{app}/Contents/Info.plist", "CFBundleShortVersionString"])  # noqa: E731
    return {
        "codex_cli": out(["bash", "-c", "codex --version </dev/null"]),
        "chatgpt": plist("/Applications/ChatGPT.app"),
        "codex_computer_use": plist(os.path.expanduser("~/.codex/computer-use/Codex Computer Use.app")),
        "anycu_commit": out(["git", "-C", B.ROOT, "rev-parse", "--short", "HEAD"]),
        "anycu_app": B.APP,
        "anycu_build": plist(B.APP).strip() + " " + out(
            ["defaults", "read", f"{B.APP}/Contents/Info.plist", "CFBundleVersion"]),
    }


def stop_group(p):
    import signal
    try:
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(timeout=10)
    except (subprocess.TimeoutExpired, ProcessLookupError, PermissionError):
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        p.wait(timeout=10)


def codex_has_server(name):
    import tomllib
    try:
        return name in tomllib.load(open(os.path.expanduser("~/.codex/config.toml"), "rb")).get("mcp_servers", {})
    except (OSError, ValueError):
        return False


def codex_args(arm, sock, model, effort):
    a = ["codex", "exec", "--json", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C", EMPTY]
    if model:
        a += ["-m", model]
    if effort:
        a += ["-c", f"model_reasoning_effort={effort}"]
    if arm == "codex" and codex_has_server("anycu"):
        # Codex's own computer use only (an AnyCU entry in the user's config is off for this run).
        a += ["-c", "mcp_servers.anycu.enabled=false"]
    if arm == "anycu":
        tools = ",".join(f'{t}={{approval_mode="approve"}}' for t in TOOLS)
        a += ["-c", f'mcp_servers.anycu={{command={json.dumps(B.BRIDGE)},args=["--agent","Codex"],'
                    f'env={{ANYCU_SOCKET={json.dumps(sock)}}},tools={{{tools}}}}}',
              # Codex's own computer use off for this session only.
              "--disable", "computer_use",
              "-c", "plugins=" + plugins_without_computer_use(),
              "-c", "mcp_servers.node_repl.enabled=false"]
    return a


def plugins_without_computer_use():
    """The user's own [plugins] table as an inline TOML table, with Codex's computer-use plugins
    turned off (`-c plugins."x@y".enabled=false` isn't parsed as one key, so the whole table is
    passed; everything else stays as the user has it)."""
    import tomllib
    try:
        cfg = tomllib.load(open(os.path.expanduser("~/.codex/config.toml"), "rb"))
    except (OSError, ValueError):
        cfg = {}
    plugins = dict(cfg.get("plugins", {}))
    for k in ("computer-use@openai-bundled", "unified-computer-use@openai-bundled"):
        plugins[k] = {**plugins.get(k, {}), "enabled": False}

    def val(v):
        if isinstance(v, bool):
            return "true" if v else "false"
        if isinstance(v, dict):
            return "{" + ",".join(f"{json.dumps(k)}={val(x)}" for k, x in v.items()) + "}"
        return json.dumps(v)
    return val(plugins)


def parse(path):
    calls, shells, msgs, errors = [], 0, [], []
    usage = {"input_tokens": 0, "cached_input_tokens": 0, "output_tokens": 0, "reasoning_output_tokens": 0}
    for line in open(path, errors="replace"):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        t = e.get("type")
        if t == "item.completed":
            it = e.get("item", {})
            k = it.get("type")
            if k == "mcp_tool_call":
                res = it.get("result") or {}
                text = ""
                if isinstance(res, dict):
                    text = "\n".join(c.get("text", "") for c in res.get("content", []) if isinstance(c, dict))
                calls.append({"server": it.get("server"), "tool": it.get("tool"), "status": it.get("status"),
                              "error": bool(it.get("error")) or (isinstance(res, dict) and res.get("is_error")),
                              "args": json.dumps(it.get("arguments"))[:300], "result": text[:400]})
            elif k == "command_execution":
                shells += 1
            elif k == "agent_message":
                msgs.append(it.get("text", ""))
            elif k == "error":
                errors.append(it.get("message", "")[:200])
        elif t == "turn.completed":
            for k2, v in (e.get("usage") or {}).items():
                if isinstance(v, int):
                    usage[k2] = usage.get(k2, 0) + v
        elif t in ("turn.failed", "error"):
            errors.append(json.dumps(e)[:300])
    return {"calls": calls, "shells": shells, "final": msgs[-1] if msgs else "", "usage": usage,
            "errors": [x for x in errors if "deprecated" not in x and "unrecognized configuration" not in x]}


class FrontWatch(threading.Thread):
    """Records when an app other than the user's takes the front; gives it back (unless the
    user is using the Mac: then the change is theirs)."""

    def __init__(self, user):
        super().__init__(daemon=True)
        self.user, self.events, self.stop = user, [], threading.Event()

    def run(self):
        while not self.stop.wait(0.5):
            if B.idle_secs() < 3:
                continue
            f = B.front_pid()
            if f and self.user and f != self.user:
                name = B.sh(["ps", "-o", "comm=", "-p", str(f)]).stdout.strip().rsplit("/", 1)[-1]
                self.events.append({"t": round(time.time(), 1), "app": name})
                B.activate(self.user)


USAGE_LIMIT = []

# Apps Codex's own computer use was not approved to use (its per-app grant can't be given in an
# unattended `codex exec` run): the Codex side of tasks in those apps is recorded as blocked.
BLOCKED = set()
NOT_APPROVED = re.compile(r"Computer Use was not approved to use ([^\n\"]+?)(?:[.\n\"]|$)")


def wait_idle(secs, max_wait):
    waited = 0
    while B.locked() or B.idle_secs() < secs:
        if waited >= max_wait:
            return False
        time.sleep(15)
        waited += 15
    return True


def one(task_cls, arm, n, args):
    t = task_cls(n)
    t.arm = arm
    rec = {"task": t.id, "arm": arm, "n": n, "ts": time.time()}
    if arm == "codex" and BLOCKED & set(t.apps):
        rec.update(blocked=f"Codex's computer use is not approved for {', '.join(sorted(BLOCKED & set(t.apps)))} "
                           "(the approval needs the user at the screen)")
        return rec
    user = B.front_pid()
    scope = t.setup()
    rt = B.start_runtime(f"{t.id}-{arm}", scope)
    try:
        with B.Judge(rt.sock) as j:
            problem = t.ready(j)
        if problem:
            rec.update(error=f"bench not ready: {problem}")
            return rec
        before = {app: B.windows(app) for app in t.apps}
        if args.dry:
            with B.Judge(rt.sock) as j:
                verdict = t.judge(j, "")
            rec.update(dry=True, verdict=verdict)
            return rec
        out = os.path.join(args.scratch, f"{t.id}-{arm}-{n}-{int(time.time())}.jsonl")
        model, effort = args.model, args.effort
        if args.model_heavy or args.model_light:
            model = args.model_heavy if t.heavy else args.model_light
            effort = (args.effort_heavy if t.heavy else args.effort_light) or effort
        rec.update(model=model or "(user default)", effort=effort or "(user default)")
        cmd = codex_args(arm, rt.sock, model, effort) + [TK.RULES + t.prompt()]
        watch = FrontWatch(user)
        watch.start()
        t0 = time.time()
        errf = out + ".err"
        try:
            with open(out, "w") as f, open(errf, "w") as ef:
                # Its own process group, so its helpers stop with it.
                p = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=ef, text=True,
                                     start_new_session=True)
                # Each event as it arrives, with its time since the start (where the time goes:
                # start-up, the model's turns, the tools).
                timeline = []

                def pump(src=p.stdout, dst=f):
                    for line in src:
                        dst.write(line)
                        dst.flush()
                        try:
                            e = json.loads(line)
                        except ValueError:
                            continue
                        it = e.get("item") or {}
                        timeline.append([round(time.time() - t0, 2), e.get("type"), it.get("type"),
                                         it.get("tool") or it.get("name") or ""])

                reader = threading.Thread(target=pump, daemon=True)
                reader.start()
                rec["timeline"] = timeline
                rc = None
                while rc is None:
                    try:
                        rc = p.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        if time.time() - t0 > t.timeout:
                            stop_group(p)
                            rc = "timeout"
                        elif args.idle and B.idle_secs() < 3:
                            # The user is back: stop at once; retried once the Mac is idle again.
                            stop_group(p)
                            rec.update(interrupted=True)
                            return rec
                        elif B.locked():
                            # The Mac locked: neither side can work (AnyCU refuses, Codex loses its
                            # windows). Not a result: stop and retry once it's unlocked and idle.
                            stop_group(p)
                            rec.update(interrupted=True, note="the Mac locked during the run")
                            return rec
            reader.join(timeout=5)
            stderr = open(errf, errors="replace").read()[-600:]
            wall = time.time() - t0
            time.sleep(3)
        finally:
            watch.stop.set()
            watch.join(timeout=2)
        if B.locked():
            # Locked between the last check and the agent's end: not a result either.
            rec.update(interrupted=True, note="the Mac locked during the run")
            return rec
        run = parse(out)
        if any("usage limit" in e for e in run["errors"]):
            rec.update(error="not run: Codex usage limit reached")
            USAGE_LIMIT.append(True)
            return rec
        if arm == "codex":
            for c in run["calls"]:
                m = NOT_APPROVED.search(c.get("result") or "")
                if m:
                    BLOCKED.add(m.group(1).strip())
                    rec["blocked"] = f"Codex's computer use is not approved for {m.group(1).strip()}"
        with B.Judge(rt.sock) as j:
            verdict = t.judge(j, run["final"])
        after = {app: B.windows(app) for app in t.apps}
        left = {app: {w: title for w, title in after[app].items() if w not in before[app]} for app in t.apps}
        cu_calls = [c for c in run["calls"] if (c["server"] or "") in ("anycu", "cua_repl", "computer-use")]
        journal = rt.journal() if arm == "anycu" else []
        claimed = B.claims_success(run["final"])
        rec.update(
            rc=rc, stderr=stderr if rc not in (0,) else "", wall_s=round(wall, 1),
            success=bool(verdict["success"]) and rc == 0,
            wrong_target=len(verdict.get("wrong_target", [])), wrong_details=verdict.get("wrong_target", []),
            false_done=claimed and not verdict["success"], claimed=claimed,
            round_trips=len(run["calls"]) + run["shells"], cu_calls=len(cu_calls), shells=run["shells"],
            tools=[f'{c["server"]}.{c["tool"]}' for c in run["calls"]],
            tool_errors=sum(1 for c in run["calls"] if c["error"]),
            tokens=run["usage"], final=run["final"][:600], errors=run["errors"][:5],
            notes=verdict.get("notes", []),
            windows_left={a: [f"{t_} (pid {p})" for p, t_ in v.values()] for a, v in left.items() if v},
            front_taken=watch.events[:10],
            approvals=[e["summary"][:160] for e in journal if e.get("decision") in ("approved", "denied", "asked")],
            used_computer_use=bool(cu_calls),
            transcript=out,
        )
        # Close only windows that appeared during the run (the agent's), by id.
        for app, wins in left.items():
            for wid, (pid, title) in wins.items():
                if t.closable(app, pid, title):
                    B.press_close(f"pid:{pid}@{wid}")
        return rec
    finally:
        rt.stop()
        t.cleanup()
        # Give the front back only while the user is away (if they're back, it's their choice).
        if user and B.front_pid() != user and not rec.get("interrupted") and B.idle_secs() >= 3:
            B.activate(user)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--tasks", default=",".join(TK.TASKS))
    ap.add_argument("--arms", default="codex,anycu")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--model", default=None, help="Codex model (default: the user's)")
    ap.add_argument("--effort", default=None, help="reasoning effort (default: the user's)")
    ap.add_argument("--model-heavy", default=None, help="model for heavy tasks (both sides)")
    ap.add_argument("--model-light", default=None, help="model for light tasks (both sides)")
    ap.add_argument("--effort-heavy", default=None)
    ap.add_argument("--effort-light", default=None)
    ap.add_argument("--idle", type=int, default=180, help="seconds of no input before each run (0: don't wait)")
    ap.add_argument("--idle-wait", type=int, default=7200, help="give up waiting for idle after this many seconds")
    ap.add_argument("--scratch", default=os.path.join(B.DEV, "transcripts"))
    ap.add_argument("--first", type=int, default=1, help="number of the first run (to add runs 2-3 later)")
    ap.add_argument("--dry", action="store_true", help="build, check and judge each bench without running Codex")
    ap.add_argument("--list", action="store_true")
    args = ap.parse_args()
    if args.list:
        for k, c in TK.TASKS.items():
            print(f"{k:12} {c.__doc__ or ''}")
        return
    os.makedirs(args.scratch, exist_ok=True)
    os.makedirs(RESULTS, exist_ok=True)
    os.makedirs(EMPTY, exist_ok=True)
    meta = {"started": datetime.datetime.now().isoformat(timespec="seconds"), "versions": versions(),
            "model": args.model or "(user default)", "effort": args.effort or "(user default)"}
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    path = os.path.join(RESULTS if not args.dry else args.scratch, f"{stamp}{'-dry' if args.dry else ''}.json")
    runs = []
    for tid in args.tasks.split(","):
        for n in range(args.first, args.first + args.runs):
            for arm in args.arms.split(","):
                free = int(B.sh(["df", "-g", "/"]).stdout.split("\n")[1].split()[3])
                if free < 3:
                    log(f"stop: only {free} GB free on the internal disk")
                    break
                if args.idle and not wait_idle(args.idle, args.idle_wait):
                    log("stop: the Mac did not become idle")
                    json.dump({"meta": meta, "runs": runs}, open(path, "w"), indent=1)
                    return
                if USAGE_LIMIT:
                    log("stop: Codex usage limit reached")
                    json.dump({"meta": meta, "runs": runs}, open(path, "w"), indent=1)
                    return
                while True:
                    log(f"{tid} {arm} #{n}" + (" (dry)" if args.dry else ""))
                    try:
                        rec = one(TK.TASKS[tid], arm, n, args)
                    except Exception as e:  # noqa: BLE001
                        rec = {"task": tid, "arm": arm, "n": n, "error": repr(e)[:300]}
                    if not rec.get("interrupted"):
                        break
                    if USAGE_LIMIT:
                        break
                    log("  the user came back: run stopped; retrying once the Mac is idle again")
                    if not wait_idle(args.idle, args.idle_wait):
                        log("stop: the Mac did not become idle")
                        json.dump({"meta": meta, "runs": runs}, open(path, "w"), indent=1)
                        return
                runs.append(rec)
                log("  " + ", ".join(f"{k}={rec.get(k)}" for k in ("verdict", "success", "wall_s", "round_trips", "wrong_target",
                                                                 "false_done", "windows_left", "error") if k in rec))
                json.dump({"meta": meta, "runs": runs}, open(path, "w"), indent=1)
    log(f"results: {path}")


if __name__ == "__main__":
    main()
