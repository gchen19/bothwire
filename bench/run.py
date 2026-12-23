#!/usr/bin/env python3
"""Run benchmark trials and grade them (gh #320).

    python3 bench/run.py --solver reference-raw --seeds 20 --require-pass
    python3 bench/run.py --solver reference-raw --seeds 5 --tasks find-baud,two-ports --out r.jsonl
    python3 bench/run.py --solver reference-cli --bothwire ./target/release/bothwire --seeds 3
    python3 bench/run.py --list
    python3 bench/run.py --show-prompt flash-and-verify --seed 4

Every trial gets fresh fake device(s) with the seed's quirk profile, the solver
gets the prompt, and the oracle grades the answer against the device's own
record. Devices are always torn down. One JSON line per trial goes to --out
(the schema is in bench/README.md); a per-task summary goes to stdout.
"""
import argparse
import datetime
import json
import os
import statistics
import sys
import threading
import time
import traceback
from concurrent.futures import ThreadPoolExecutor, as_completed

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)
if os.getcwd() not in sys.path:
    sys.path.append(os.getcwd())

import quirks  # noqa: E402
import solvers  # noqa: E402
import tasks  # noqa: E402
from device import FakeDevice  # noqa: E402

SCHEMA = 1


def run_trial(task, seed, solver):
    """One trial: spawn, prompt, solve, grade, tear down. Never raises."""
    rec = {
        "schema": SCHEMA, "task": task.id, "arm": solver.arm, "solver": solver.name, "seed": seed,
        "device_seeds": [], "quirks": [], "params": None, "prompt": None,
        "success": False, "skipped": False, "partial": {}, "oracle_detail": None,
        "wall_time_s": None, "tool_calls": None, "tokens_in": None, "tokens_out": None,
        "cost_usd": None, "retries": None, "final_answer": None, "error": None, "solver_notes": None,
        "started_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
    }
    devices = []
    answer = None
    if task.linux_only and not sys.platform.startswith("linux"):
        rec.update(skipped=True, success=None,
                   error="skipped: the fake device enforces baud only on Linux ptys")
        return rec
    try:
        params = task.task_params(seed)
        rec["params"] = params or None
        for spec in task.device_specs(seed):
            devices.append(FakeDevice(spec.seed, spec.overrides, name="d" + (spec.role or "").lower()))
            rec["device_seeds"].append(spec.seed)
        profiles = [d.profile for d in devices]
        rec["quirks"] = profiles
        ports = [d.slave for d in devices]
        bauds = [quirks.user_facts(p, task.tell_baud).get("baud") for p in profiles]
        prompt = tasks.render_prompt(task, ports, bauds, params)
        rec["prompt"] = prompt
        solver.begin()
        t0 = time.monotonic()
        try:
            answer = solver.solve(tasks.view(task, params), ports, bauds, prompt)
        except solvers.SolverSkipped as exc:
            rec["skipped"] = True
            rec["success"] = None
            rec["error"] = f"skipped: {exc}"
        except Exception as exc:
            rec["error"] = f"{type(exc).__name__}: {exc}"
        finally:
            rec["wall_time_s"] = round(time.monotonic() - t0, 3)
            for k in ("tool_calls", "tokens_in", "tokens_out", "cost_usd", "retries"):
                rec[k] = solver.meta.get(k)
            rec["solver_notes"] = solver.meta.get("notes")
        rec["final_answer"] = answer
        if not rec["skipped"]:
            evidence = [d.evidence() for d in devices]
            grade = task.grade(params, answer, evidence)
            rec["success"] = grade["success"]
            rec["partial"] = grade["partial"]
            rec["oracle_detail"] = grade["detail"]
    except Exception as exc:  # harness failure: record it, never crash the run
        rec["success"] = False
        rec["error"] = (rec["error"] + " | " if rec["error"] else "") + \
            f"harness: {type(exc).__name__}: {exc}\n{traceback.format_exc(limit=3)}"
    finally:
        for d in devices:
            d.stop()
    return rec


def skipped_record(task, seed, solver, reason):
    return {"schema": SCHEMA, "task": task.id, "arm": solver.arm, "solver": solver.name, "seed": seed,
            "device_seeds": [s.seed for s in task.device_specs(seed)], "quirks": [], "params": None,
            "prompt": None, "success": None, "skipped": True, "partial": {}, "oracle_detail": None,
            "wall_time_s": None, "tool_calls": None, "tokens_in": None, "tokens_out": None,
            "cost_usd": None, "retries": None, "final_answer": None,
            "error": f"skipped: {reason}", "solver_notes": None,
            "started_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}


def run_many(task_list, seeds, solver_factory, jobs=4, on_result=None):
    """All (task, seed) trials, `jobs` at a time. solver_factory() -> a Solver per trial."""
    plan = [(t, s) for s in seeds for t in task_list]   # interleave tasks per seed
    results = []
    lock = threading.Lock()

    def one(item):
        t, s = item
        return run_trial(t, s, solver_factory())

    with ThreadPoolExecutor(max_workers=max(1, jobs)) as pool:
        futs = [pool.submit(one, it) for it in plan]
        for fut in as_completed(futs):
            rec = fut.result()
            with lock:
                results.append(rec)
                if on_result:
                    on_result(rec)
    order = {t.id: i for i, t in enumerate(task_list)}
    results.sort(key=lambda r: (order[r["task"]], r["seed"]))
    return results


def summarize(results, task_list, out=sys.stdout):
    by = {t.id: [r for r in results if r["task"] == t.id] for t in task_list}
    w = max(len(t.id) for t in task_list)
    print(f"{'task':<{w}}  trials  pass  fail  skip   rate  median_s", file=out)
    tot = {"n": 0, "p": 0, "f": 0, "s": 0}
    for t in task_list:
        rs = by[t.id]
        p = sum(1 for r in rs if r["success"] is True)
        s = sum(1 for r in rs if r["skipped"])
        f = len(rs) - p - s
        graded = len(rs) - s
        rate = f"{100.0 * p / graded:5.1f}%" if graded else "    -"
        times = [r["wall_time_s"] for r in rs if r["wall_time_s"] is not None and not r["skipped"]]
        med = f"{statistics.median(times):8.2f}" if times else "       -"
        print(f"{t.id:<{w}}  {len(rs):6d}  {p:4d}  {f:4d}  {s:4d}  {rate}  {med}", file=out)
        tot["n"] += len(rs); tot["p"] += p; tot["f"] += f; tot["s"] += s
    graded = tot["n"] - tot["s"]
    rate = f"{100.0 * tot['p'] / graded:5.1f}%" if graded else "    -"
    print(f"{'TOTAL':<{w}}  {tot['n']:6d}  {tot['p']:4d}  {tot['f']:4d}  {tot['s']:4d}  {rate}", file=out)
    return tot


def main(argv=None):
    ap = argparse.ArgumentParser(description="Bothwire agent benchmark harness (gh #320)")
    ap.add_argument("--solver", default="reference-raw",
                    help=f"one of {sorted(solvers.ALIASES)}, or module:Class")
    ap.add_argument("--seeds", type=int, default=20, help="number of seeds per task")
    ap.add_argument("--seed-start", type=int, default=0)
    ap.add_argument("--tasks", help="comma-separated task ids (default: all)")
    ap.add_argument("--out", help="write one JSON line per trial here ('-' for stdout)")
    ap.add_argument("--jobs", type=int, default=min(8, (os.cpu_count() or 2) * 2))
    ap.add_argument("--require-pass", action="store_true",
                    help="exit non-zero unless every trial passed (skipped counts as not passed)")
    ap.add_argument("--bothwire", help="path to the bothwire CLI (reference-cli, reference-mcp)")
    ap.add_argument("--verbose", "-v", action="store_true", help="print each trial as it finishes")
    ap.add_argument("--list", action="store_true", help="list the tasks and exit")
    ap.add_argument("--show-prompt", metavar="TASK", help="print a task's prompt for --seed-start and exit")
    args = ap.parse_args(argv)

    if args.list:
        for t in tasks.TASK_LIST:
            print(f"{t.id:<18} {t.title}")
        return 0

    if args.show_prompt:
        t = tasks.TASKS[args.show_prompt]
        seed = args.seed_start
        profiles = [quirks.sample(s.seed, s.overrides) for s in t.device_specs(seed)]
        ports = [f"/dev/pts/{n}" for n in range(len(profiles))]
        bauds = [quirks.user_facts(p, t.tell_baud).get("baud") for p in profiles]
        print(tasks.render_prompt(t, ports, bauds, t.task_params(seed)))
        for p in profiles:
            print("# quirks (hidden from the solver):", quirks.describe(p))
        return 0

    if args.tasks:
        ids = [x.strip() for x in args.tasks.split(",") if x.strip()]
        unknown = [x for x in ids if x not in tasks.TASKS]
        if unknown:
            ap.error(f"unknown task(s) {unknown}; known: {list(tasks.TASKS)}")
        task_list = [tasks.TASKS[x] for x in ids]
    else:
        task_list = list(tasks.TASK_LIST)
    seeds = list(range(args.seed_start, args.seed_start + args.seeds))
    options = {"bothwire": args.bothwire} if args.bothwire else {}

    def factory():
        return solvers.load(args.solver, **options)

    probe = factory()
    ok, reason = probe.available()

    sink = None
    if args.out == "-":
        sink = sys.stdout
    elif args.out:
        sink = open(args.out, "w", encoding="utf-8")

    def emit(rec):
        if sink:
            sink.write(json.dumps(rec) + "\n")
            sink.flush()
        if args.verbose:
            mark = "SKIP" if rec["skipped"] else ("PASS" if rec["success"] else "FAIL")
            print(f"{mark} {rec['task']:<18} seed {rec['seed']:<4} {rec['wall_time_s']}s "
                  f"{rec['oracle_detail'] or ''} {rec['error'] or ''}".rstrip(), file=sys.stderr)

    t0 = time.monotonic()
    if not ok:
        print(f"solver {args.solver} unavailable: {reason}; every trial is skipped", file=sys.stderr)
        results = []
        for s in seeds:
            for t in task_list:
                rec = skipped_record(t, s, probe, reason)
                results.append(rec)
                emit(rec)
    else:
        results = run_many(task_list, seeds, factory, jobs=args.jobs, on_result=emit)
    elapsed = time.monotonic() - t0
    if sink and sink is not sys.stdout:
        sink.close()

    out = sys.stderr if args.out == "-" else sys.stdout
    print(f"\nsolver {probe.name} (arm {probe.arm}), seeds {seeds[0]}..{seeds[-1]}, "
          f"{len(results)} trials in {elapsed:.1f}s with {args.jobs} jobs", file=out)
    tot = summarize(results, task_list, out=out)
    failures = [r for r in results if r["success"] is not True and not r["skipped"]]
    for r in failures[:20]:
        print(f"  FAIL {r['task']} seed {r['seed']}: {r['oracle_detail']} {r['error'] or ''}".rstrip(),
              file=out)
    if args.require_pass and (tot["p"] != tot["n"] or tot["n"] == 0):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
