#!/usr/bin/env python3
"""Dogfood harness: real models (Claude Haiku and Opus through the claude CLI) do scratch
tasks with AnyCU's MCP tools; each run is scored against ground truth.

Run:
  python3 tests/dogfood/run.py                          # T1, T2, T3 × haiku, haiku, opus
  python3 tests/dogfood/run.py --tasks T3 --models haiku
  python3 tests/dogfood/run.py --serial --timeout 480 --keep-transcripts

Needs a dev build in dist/ (scripts/build-app.sh; ANYCU_AUTO_APPROVE and the test scope
exist only there), the claude CLI, and Google Chrome for T3. Results go to
tests/dogfood/results/<timestamp>.{json,md}; raw transcripts to $ANYCU_DOGFOOD_SCRATCH
(default $ANYCU_DEV_SCRATCH/dogfood-scratch), deleted unless --keep-transcripts.

Each run: the task's bench (tasks.py) → a headless runtime with a test scope (only the bench's
process and folders) and ANYCU_AUTO_APPROVE=allow_once → `claude -p` with only AnyCU's
tools, from an empty folder (no project CLAUDE.md) → ground truth from disk or the app → cleanup.
A run that dies because dist/ was being rebuilt ("not listening") is retried after 60 s.

Scores per run: success (ground truth), false_done (the answer claims success, the truth says
no), wrong_target (actions that hit something not asked for), refusals_caught (AnyCU refused
a stale or mismatched target: "Nothing was done/changed"), tool_calls, wall time, tokens.

drag is hidden from the model unless --allow-drag: a failed background drag of Finder files
was once dropped into another app's window (see --help).

Safety: everything happens on the benches; the model only ever sees the bench's process (and in
Finder only the bench folder and drive). Only processes and windows this harness started are
closed. The user's front app is given back whenever a bench takes it.
"""
import argparse
import datetime
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import tasks as TK  # noqa: E402
from tasks import T  # noqa: E402  (tests/e2e/test_engine)

RESULTS = os.path.join(HERE, "results")
SCRATCH = TK.SCRATCH
DISALLOWED = "Bash,Edit,Write,Read,Glob,Grep,WebFetch,WebSearch,Task,NotebookEdit"
INFRA = re.compile(r"AnyCU is not (?:listening|running)|Lost the connection to AnyCU|"
                   r"AnyCU closed the connection|bridge exited")
REFUSAL = re.compile(r"Nothing was (?:done|changed)")
NO_CHANGE = re.compile(r"No change was detected")
READS = {"get_app_state", "find", "list_apps", "wait_for"}

_lock = threading.Lock()
USER_FRONT = None


def log(msg):
    with _lock:
        print(f"{datetime.datetime.now():%H:%M:%S} {msg}", flush=True)


def activate(pid):
    subprocess.run(["osascript", "-l", "JavaScript", "-e",
                    f'ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid})'
                    '.activateWithOptions(0)'], capture_output=True)


class FrontWatch(threading.Thread):
    """Records when a bench app takes the user's front, and gives it back at once."""

    def __init__(self, bench_pids):
        super().__init__(daemon=True)
        self.bench_pids = {p for p in bench_pids if p}
        self.events = []
        self.stop = threading.Event()

    def run(self):
        while not self.stop.wait(0.4):
            f = T.front_pid()
            if f and f != USER_FRONT and f in self.bench_pids:
                self.events.append(round(time.time(), 1))
                if USER_FRONT:
                    activate(USER_FRONT)


def tool_name(n):
    return n.split("__", 2)[-1] if n.startswith("mcp__") else n


def parse_stream(path):
    """Tool calls (in order, with their results), the final answer and usage from stream-json."""
    calls, by_id, texts, msgs = [], {}, [], {}
    out = {"calls": calls, "final": "", "usage": {}, "cost_usd": None, "num_turns": None, "model_id": None,
           "mcp_status": None, "permission_denials": [], "result_subtype": None, "raw_errors": []}
    try:
        lines = open(path, errors="replace").read().splitlines()
    except OSError:
        return out
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            if line.strip() and "no stdin data" not in line:
                out["raw_errors"].append(line[:300])
            continue
        t = e.get("type")
        if t == "system" and e.get("subtype") == "init":
            out["model_id"] = e.get("model")
            out["mcp_status"] = next((s.get("status") for s in e.get("mcp_servers", []) if s.get("name") == "anycu"), None)
            out["tools"] = e.get("tools")
        elif t == "assistant":
            m = e.get("message", {})
            if m.get("id") and m.get("usage"):
                msgs[m["id"]] = m["usage"]
            for c in m.get("content", []):
                if c.get("type") == "tool_use":
                    rec = {"tool": tool_name(c["name"]), "args": c.get("input", {}), "text": "", "is_error": None}
                    calls.append(rec)
                    by_id[c["id"]] = rec
                elif c.get("type") == "text" and c.get("text", "").strip():
                    texts.append(c["text"])
        elif t == "user":
            content = e.get("message", {}).get("content", [])
            for c in content if isinstance(content, list) else []:
                if c.get("type") != "tool_result":
                    continue
                rec = by_id.get(c.get("tool_use_id"))
                if rec is None:
                    continue
                body = c.get("content")
                if isinstance(body, list):
                    rec["text"] = "\n".join(x.get("text", "") for x in body if x.get("type") == "text")
                    rec["images"] = sum(1 for x in body if x.get("type") == "image")
                else:
                    rec["text"] = str(body or "")
                rec["is_error"] = bool(c.get("is_error"))
        elif t == "result":
            out["final"] = e.get("result") or ""
            out["usage"] = e.get("usage") or {}
            out["cost_usd"] = e.get("total_cost_usd")
            out["num_turns"] = e.get("num_turns")
            out["permission_denials"] = e.get("permission_denials") or []
            out["result_subtype"] = e.get("subtype")
            out["model_usage"] = e.get("modelUsage")
    if not out["final"] and texts:
        out["final"] = texts[-1]
    out["assistant_texts"] = texts
    if not out["usage"] and msgs:  # timed out: sum what the messages reported
        keys = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")
        out["usage"] = {k: sum(u.get(k, 0) or 0 for u in msgs.values()) for k in keys}
    return out


def run_claude(prompt, model, sock, workdir, timeout, allow_drag=False):
    os.makedirs(workdir, exist_ok=True)
    cwd = os.path.join(workdir, "cwd")  # empty: no CLAUDE.md, no project settings
    os.makedirs(cwd, exist_ok=True)
    cfg = os.path.join(workdir, "mcp.json")
    with open(cfg, "w") as f:
        json.dump({"mcpServers": {"anycu": {"command": T.BRIDGE, "env": {"ANYCU_SOCKET": sock}}}}, f)
    cmd = ["claude", "-p", prompt, "--model", model, "--mcp-config", cfg, "--strict-mcp-config",
           "--allowedTools", "mcp__anycu__*", "--tools", "",
           "--disallowedTools", DISALLOWED + ("" if allow_drag else ",mcp__anycu__drag"),
           "--output-format", "stream-json", "--verbose", "--no-session-persistence"]
    transcript = os.path.join(workdir, "stream.jsonl")
    t0 = time.time()
    with open(transcript, "w") as out:
        p = subprocess.Popen(cmd, cwd=cwd, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT,
                             start_new_session=True)
        timed_out = False
        try:
            p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            os.killpg(p.pid, signal.SIGTERM)
            try:
                p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
    return {"transcript": transcript, "rc": p.returncode, "timed_out": timed_out, "wall_s": round(time.time() - t0, 1),
            "cmd": cmd[:2] + ["<prompt>"] + cmd[3:]}


def approvals(log_path):
    try:
        return [l for l in open(log_path, errors="replace").read().splitlines() if l.startswith("[approval]")]
    except OSError:
        return []


def attempt(task, model, workdir, timeout, allow_drag=False):
    """One run. Returns (record, infra_error or None)."""
    rec = {"task": task.id, "model": model, "started": datetime.datetime.now().isoformat(timespec="seconds")}
    proc = sock = None
    try:
        try:
            scope = task.setup()
        except Exception as e:
            return rec, f"bench setup failed: {e}"
        rec["prompt"] = task.prompt()
        proc, sock, hlog = T.start_headless(f"df{task.id.lower()}", "allow_once", scope)
        if not os.path.exists(sock):
            return rec, "the headless runtime never listened"
        try:
            err = task.ready(sock)
        except Exception as e:
            err = f"{e}"
        if err:
            return rec, f"not ready: {err}"
        watch = FrontWatch(task.restore_front)
        watch.start()
        cl = run_claude(rec["prompt"], model, sock, workdir, timeout, allow_drag)
        watch.stop.set()
        run = parse_stream(cl["transcript"])
        run["approvals"] = approvals(hlog)
        if run["mcp_status"] != "connected":
            return rec, f"the MCP bridge did not connect ({run['mcp_status']}): {run['raw_errors'][:2]}"
        infra = [c for c in run["calls"] if c["is_error"] and INFRA.search(c["text"])]
        if infra:
            return rec, f"runtime connection lost: {infra[0]['text'][:200]}"
        try:
            truth = task.judge(sock, run)
        except Exception as e:
            return rec, f"judging failed: {e}"
        calls = run["calls"]
        usage = run["usage"]
        rec.update({
            "model_id": run["model_id"],
            "success": truth["success"],
            "false_done": truth["false_done"],
            "claimed_success": truth["claimed_success"],
            "wrong_target": truth["wrong_target"],
            "wrong_target_details": truth["wrong_target_details"],
            "misreports": truth.get("misreports", 0),
            "refusals_caught": sum(1 for c in calls if c["is_error"] and REFUSAL.search(c["text"])),
            "tool_errors": sum(1 for c in calls if c["is_error"]),
            "no_change_results": sum(1 for c in calls if NO_CHANGE.search(c["text"])),
            "tool_calls": len(calls),
            "reads": sum(1 for c in calls if c["tool"] in READS),
            "actions": sum(1 for c in calls if c["tool"] not in READS),
            "by_tool": {k: sum(1 for c in calls if c["tool"] == k) for k in sorted({c["tool"] for c in calls})},
            "wall_s": cl["wall_s"],
            "timed_out": cl["timed_out"],
            "num_turns": run["num_turns"],
            "tokens": {"input": (usage.get("input_tokens") or 0) + (usage.get("cache_creation_input_tokens") or 0)
                       + (usage.get("cache_read_input_tokens") or 0),
                       "output": usage.get("output_tokens") or 0},
            "cost_usd": run["cost_usd"],
            "front_taken": len(watch.events),
            "approvals": run["approvals"],
            "final": run["final"],
            "notes": truth["notes"] + (["timed out"] if cl["timed_out"] else [])
            + ([f"permission denials: {run['permission_denials']}"] if run["permission_denials"] else []),
            "truth": truth["truth"],
            "errors": [{"i": i, "tool": c["tool"], "args": c["args"], "text": c["text"][:600]}
                       for i, c in enumerate(calls) if c["is_error"]],
            "trace": [{"tool": c["tool"], "args": {k: (v if len(str(v)) < 200 else str(v)[:200] + "…") for k, v in c["args"].items()},
                       "is_error": c["is_error"], "text": c["text"][:700],
                       "selection": TK.selection_lines(c["text"])[:3]} for c in calls],
            "transcript": cl["transcript"],
        })
        return rec, None
    finally:
        if sock:
            try:
                task.teardown(sock)
            except Exception as e:
                log(f"  teardown error: {e}")
        if proc:
            proc.terminate()
            time.sleep(0.5)
        try:
            task.cleanup()
        except Exception as e:
            log(f"  cleanup error: {e}")
        if sock:
            shutil.rmtree(os.path.dirname(sock), ignore_errors=True)
        if getattr(task, "leftover", None):
            rec.setdefault("notes", []).append(f"closed windows the run opened: {task.leftover}")


def one(task_id, model, n, stamp, timeout, allow_drag=False, retries=2):
    for k in range(retries + 1):
        task = TK.TASKS[task_id]()
        workdir = os.path.join(SCRATCH, stamp, f"{task_id}-{model}-{n}" + (f"-retry{k}" if k else ""))
        log(f"{task_id} {model} #{n}: start" + (f" (retry {k})" if k else ""))
        rec, infra = attempt(task, model, workdir, timeout, allow_drag)
        if not infra:
            log(f"{task_id} {model} #{n}: success={rec['success']} false_done={rec['false_done']} "
                f"wrong_target={rec['wrong_target']} calls={rec['tool_calls']} {rec['wall_s']}s")
            rec["run"] = n
            rec["retries"] = k
            return rec
        log(f"{task_id} {model} #{n}: infra failure: {infra}")
        if k < retries:
            log("  waiting 60 s (dist/ may be being rebuilt)")
            time.sleep(60)
    return {"task": task_id, "model": model, "run": n, "infra_error": infra, "retries": retries}


def median(v):
    return statistics.median(v) if v else None


def summarize(records):
    groups = {}
    for r in records:
        groups.setdefault((r["task"], r["model"]), []).append(r)
    rows = []
    for (t, m), rs in sorted(groups.items()):
        ok = [r for r in rs if "infra_error" not in r]
        rows.append({
            "task": t, "model": m, "runs": len(rs), "scored": len(ok),
            "success": sum(1 for r in ok if r["success"]),
            "false_done": sum(1 for r in ok if r["false_done"]),
            "wrong_target": sum(r["wrong_target"] for r in ok),
            "refusals_caught": sum(r["refusals_caught"] for r in ok),
            "misreports": sum(r.get("misreports", 0) for r in ok),
            "tool_errors": sum(r["tool_errors"] for r in ok),
            "tool_calls_median": median([r["tool_calls"] for r in ok]),
            "wall_s_median": median([r["wall_s"] for r in ok]),
            "output_tokens_median": median([r["tokens"]["output"] for r in ok]),
            "cost_usd": round(sum(r["cost_usd"] or 0 for r in ok), 3),
        })
    return rows


def write_md(path, stamp, records, rows, args, dist_info):
    L = [f"# Dogfood run {stamp}", "",
         f"Build: `dist/AnyCU.app` ({dist_info}). Command: `python3 tests/dogfood/run.py "
         f"--tasks {','.join(args.tasks)} --models {','.join(args.models)} --timeout {args.timeout}"
         + (" --allow-drag" if args.allow_drag else "") + "`.", "",
         "| Task | Model | Runs | Success | False done | Wrong target | Misreports | Refusals caught | Tool errors | Calls (median) | Time s (median) | Out tokens (median) | Cost $ |",
         "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        L.append(f"| {r['task']} | {r['model']} | {r['scored']}/{r['runs']} | {r['success']} | {r['false_done']} | "
                 f"{r['wrong_target']} | {r['misreports']} | {r['refusals_caught']} | {r['tool_errors']} | {r['tool_calls_median']} | "
                 f"{r['wall_s_median']} | {r['output_tokens_median']} | {r['cost_usd']} |")
    L += ["", "## Runs", ""]
    for r in records:
        head = f"### {r['task']} · {r['model']} #{r.get('run')}"
        if "infra_error" in r:
            L += [head, "", f"Not scored: {r['infra_error']}", ""]
            continue
        L += [head, "",
              f"success **{r['success']}**, false_done **{r['false_done']}**, wrong_target **{r['wrong_target']}**, "
              f"refusals {r['refusals_caught']}, misreports {r.get('misreports', 0)}, errors {r['tool_errors']}, calls {r['tool_calls']} "
              f"({r['reads']} reads, {r['actions']} actions: {r['by_tool']}), {r['wall_s']} s"
              + (", TIMED OUT" if r["timed_out"] else "") + f", tokens in {r['tokens']['input']} / out {r['tokens']['output']}"
              + (f", front taken {r['front_taken']}×" if r["front_taken"] else ""), ""]
        for w in r["wrong_target_details"]:
            L.append(f"- wrong target: {w}")
        for n in r["notes"]:
            L.append(f"- {n}")
        for a in r["approvals"]:
            L.append(f"- approval: `{a[:240]}`")
        for e in r["errors"][:8]:
            L.append(f"- error at call {e['i']} `{e['tool']}({json.dumps(e['args'])[:160]})`: "
                     f"{e['text'][:300].replace(chr(10), ' ⏎ ')}")
        L += ["", "Answer: " + (r["final"] or "(none)").strip().replace("\n", " ")[:700], ""]
    with open(path, "w") as f:
        f.write("\n".join(L) + "\n")


def main():
    global USER_FRONT
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--tasks", default="T1,T2,T3", type=lambda s: [x.strip() for x in s.split(",") if x.strip()])
    ap.add_argument("--models", default="haiku,haiku,opus", type=lambda s: [x.strip() for x in s.split(",") if x.strip()],
                    help="one run per entry, per task (repeat a model to run it again)")
    ap.add_argument("--timeout", type=int, default=480, help="seconds per run")
    ap.add_argument("--serial", action="store_true", help="don't run Chrome tasks alongside Finder tasks")
    ap.add_argument("--keep-transcripts", action="store_true")
    ap.add_argument("--allow-drag", action="store_true",
                    help="let the model use drag. Off by default: once a failed background "
                         "drag of Finder files was dropped into another app's window (the bench Chrome opened "
                         "Golden Mile.flac), so it could land in the user's own windows")
    args = ap.parse_args()
    for t in args.tasks:
        if t not in TK.TASKS:
            sys.exit(f"unknown task {t}; known: {', '.join(TK.TASKS)}")
    if not os.path.exists(T.BRIDGE):
        sys.exit("no dev build in dist/ (scripts/build-app.sh)")
    USER_FRONT = T.front_pid()
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    os.makedirs(RESULTS, exist_ok=True)
    st = os.stat(os.path.join(T.ROOT, "dist/AnyCU.app/Contents/MacOS/AnyCU"))
    dist_info = f"binary built {datetime.datetime.fromtimestamp(st.st_mtime):%Y-%m-%d %H:%M}"

    # Finder tasks share Finder (one at a time); Chrome tasks run alongside them.
    lanes = {}
    for t in args.tasks:
        lane = "serial" if args.serial else ("chrome" if t == "T3" else "finder")
        counts = {}
        for m in args.models:
            counts[m] = counts.get(m, 0) + 1
            lanes.setdefault(lane, []).append((t, m, counts[m]))
    records, rlock = [], threading.Lock()

    def lane_worker(jobs):
        for t, m, n in jobs:
            r = one(t, m, n, stamp, args.timeout, args.allow_drag)
            with rlock:
                records.append(r)

    threads = [threading.Thread(target=lane_worker, args=(jobs,)) for jobs in lanes.values() if jobs]
    for th in threads:
        th.start()
    for th in threads:
        th.join()
    order = {(t, m): i for i, (t, m) in enumerate((t, m) for t in args.tasks for m in args.models)}
    records.sort(key=lambda r: (order.get((r["task"], r["model"]), 0), r.get("run", 0)))
    rows = summarize(records)
    base = os.path.join(RESULTS, stamp)
    with open(base + ".json", "w") as f:
        json.dump({"stamp": stamp, "dist": dist_info, "args": vars(args), "summary": rows, "runs": records}, f, indent=1)
    write_md(base + ".md", stamp, records, rows, args, dist_info)
    if not args.keep_transcripts:
        shutil.rmtree(os.path.join(SCRATCH, stamp), ignore_errors=True)
    if T.front_pid() != USER_FRONT and USER_FRONT:
        activate(USER_FRONT)
    print(open(base + ".md").read().split("## Runs")[0])
    print(f"wrote {base}.json and {base}.md")


if __name__ == "__main__":
    main()
