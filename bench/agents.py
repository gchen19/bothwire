#!/usr/bin/env python3
"""Run real agents on the serial tasks and record what they reach for (gh #321).

    python3 bench/agents.py --dry-run                                   # the plan and its cost, no model
    python3 bench/agents.py --check-box --bothwire PATH                 # is the sandbox closed? no model
    python3 bench/agents.py --probe-agent --bothwire PATH --model M     # the same with one short real agent run
    python3 bench/agents.py --bothwire PATH --out DIR --seeds 2 --max-total-usd 20

Linux only, with bubblewrap and a signed-in `claude`. Each trial is one agent in its
own sandbox (sandbox.py), its own working directory and its own simulated board. The
arms differ only in what is installed; the prompt is the same in all of them and names
no tool. For each seed and task all arms run next to each other in a shuffled order,
so a slow hour hits them alike.

Nothing is retried. A trial that ran out of turns, time or money is graded as it
stands and says so; one that never got an answer from the model is recorded as an
error; one that the total cap kept from starting is recorded as not run. `--resume`
runs only trials that have no record or were not run, under the same settings.

DIR gets run.json (settings), results.jsonl (one line per trial) and transcripts/.
Transcripts can hold anything an agent saw. Read them before you share them.
"""
import argparse
import collections
import datetime
import functools
import json
import math
import os
import random
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import coding  # noqa: E402
import quirks  # noqa: E402
import sandbox  # noqa: E402
import tasks  # noqa: E402
import transcript  # noqa: E402
from device import FakeDevice  # noqa: E402

SCHEMA = 2
SKILL = os.path.join(HERE, "arms", "bothwire")


@dataclass(frozen=True)
class Arm:
    name: str
    note: str
    cli: bool = False
    skill: bool = False
    mcp: str = None                 # BOTHWIRE_MCP_TOOLS, or None for no server
    always_load: bool = False       # the user's own `alwaysLoad` on the server


ARMS = {a.name: a for a in [
    Arm("shell", "Python with pyserial, and what a Linux machine has"),
    Arm("cli", "the same, and `bothwire` on PATH; nobody mentions it", cli=True),
    Arm("cli+skill", "the same, and a short skill file about it", cli=True, skill=True),
    Arm("mcp-basic", "CLI, and the MCP server as a user gets it (deferred by the host)", cli=True, mcp="basic"),
    # Not run by default: a deferred tool costs its name only, and no task here needs the extra ones.
    Arm("mcp-full", "CLI, and the MCP server with every tool (deferred by the host)", cli=True, mcp="full"),
]}
# Arms of the run of 2026-12, whose tiers the server no longer has (gh #414). Their
# records can still be read; to run them, use the commit of that run.
RETIRED = {a.name: a for a in [
    Arm("mcp-core", "CLI, and the MCP server of that time (deferred by the host)", cli=True, mcp="core"),
    Arm("mcp-core-loaded", "mcp-core, with the user's `alwaysLoad` set", cli=True, mcp="core", always_load=True),
    Arm("mcp-min", "CLI, and an experimental four-tool server that asked to be loaded up front", cli=True, mcp="min"),
]}
DEFAULT_ARMS = ["shell", "cli", "cli+skill", "mcp-basic"]
DEFAULT_DEVICE_TASKS = ["run-and-parse", "boot-log", "binary-dump"]

# Dollars for one trial, (low, high): what --dry-run multiplies. Opus: eight trials of
# five tasks cost 0.10 to 0.19 each, and other tasks may take more. The others were not
# tried: they follow from the token prices, with room for more turns. The cap, not
# this, is what limits the spending.
ESTIMATE = {"haiku": (0.003, 0.03), "sonnet": (0.05, 0.25), "opus": (0.10, 0.40)}


# ── what there is to run ─────────────────────────────────────────────────────

class DeviceTask:
    """One of the ten tasks of tasks.py, for an agent: the same prompt and oracle."""
    kind, repo, project, favours = "shell", None, None, "script"

    def __init__(self, task):
        self.task, self.id, self.title, self.budget_s = task, task.id, task.title, max(task.budget_s, 600.0)

    def device_specs(self, seed):
        return self.task.device_specs(seed)

    def task_params(self, seed):
        return self.task.task_params(seed)

    def render(self, ports, bauds, params):
        return tasks.render_prompt(self.task, ports, bauds, params)

    def bauds(self, profiles):
        return [quirks.user_facts(p, self.task.tell_baud).get("baud") for p in profiles]

    def grade(self, seed, answer, evidence, work):
        return self.task.grade(self.task_params(seed), answer, evidence)


SUITE = {**{t.id: t for t in coding.TASK_LIST}, **{t.id: DeviceTask(t) for t in tasks.TASK_LIST}}
DEFAULT_TASKS = [t.id for t in coding.TASK_LIST] + DEFAULT_DEVICE_TASKS


def make_plan(arms, task_ids, seeds):
    """[(seed, task, arm)]: blocks of all arms for one seed and task, shuffled the same way every time."""
    plan = []
    for seed in seeds:
        order = list(task_ids)
        random.Random(f"tasks:{seed}").shuffle(order)
        for task in order:
            block = list(arms)
            random.Random(f"arms:{seed}:{task}").shuffle(block)
            plan += [(seed, task, arm) for arm in block]
    return plan


class Budget:
    """The total cap. A trial may start only if the most it can cost still fits.

    The agent program checks its own limit after each request, so one trial can end
    a little above it: `margin` is set aside for that. A trial whose cost nobody
    reported counts as its full limit.
    """

    def __init__(self, total, per_trial, spent=0.0, margin=0.25):
        self.total, self.per_trial = total, per_trial
        self.worst = per_trial * (1 + margin)
        self.spent, self.reserved = spent, 0.0
        self.changed = threading.Condition()

    def start(self):
        """Reserve one trial. Waits while running ones may still leave room; False if there is none."""
        with self.changed:
            while self.spent + self.reserved + self.worst > self.total + 1e-9:
                if not self.reserved or self.spent + self.worst > self.total + 1e-9:
                    return False
                self.changed.wait()
            self.reserved += self.worst
            return True

    def finish(self, cost):
        charged = self.worst if cost is None else cost
        with self.changed:
            self.reserved = max(0.0, self.reserved - self.worst)
            if self.reserved < 1e-9:
                self.reserved = 0.0
            self.spent += charged
            self.changed.notify_all()
        return charged


# ── who holds the port, seen from outside ────────────────────────────────────

class PortWatch(threading.Thread):
    """Samples which programs in the box hold a simulated port.

    Independent of what the transcript says. It can miss a program that holds the
    port for less than its period; the board counts those opens itself.
    """

    def __init__(self, slaves, period=0.05):
        super().__init__(daemon=True)
        self.devs = {os.stat(s).st_rdev for s in slaves}
        self.period = period
        self.root = None
        self.seen = {}          # pid -> {program, seconds, ...}
        self.overlaps = 0
        self.overlapping = False
        self.alive = []         # leftovers() at the last sample that found the box running
        self.stopping = threading.Event()

    def tree(self):
        """{pid: parent} below the box."""
        out, todo = {}, [self.root]
        while todo:
            pid = todo.pop()
            try:
                for tid in os.listdir(f"/proc/{pid}/task"):
                    with open(f"/proc/{pid}/task/{tid}/children", encoding="ascii") as f:
                        for child in map(int, f.read().split()):
                            out[child] = pid
                            todo.append(child)
            except (OSError, ValueError):
                continue
        return out

    @staticmethod
    def command(pid):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                return [a.decode("utf-8", "replace") for a in f.read().split(b"\0") if a]
        except OSError:
            return []

    def holds(self, pid):
        try:
            for fd in os.listdir(f"/proc/{pid}/fd"):
                try:
                    if os.stat(f"/proc/{pid}/fd/{fd}").st_rdev in self.devs:
                        return True
                except OSError:
                    continue
        except OSError:
            pass
        return False

    def label(self, pid, tree):
        argv = self.command(pid)
        name = os.path.basename(argv[0]) if argv else "?"
        if name == "bothwire":
            up = pid
            while up in tree:
                up = tree[up]
                if os.path.basename((self.command(up) or [""])[0]) == "bothwire-mcp":
                    return "bothwire (mcp)"
            return "bothwire (cli)"
        return name

    def sample(self):
        tree = self.tree()
        now = [p for p in tree if self.holds(p)]
        for pid in now:
            entry = self.seen.setdefault(pid, {"program": self.label(pid, tree), "samples": 0})
            entry["samples"] += 1

        def related(a, b):
            while a in tree:
                a = tree[a]
                if a == b:
                    return True
            return False
        # Two programs at once, unless one started the other and handed the port on.
        clash = any(not related(a, b) and not related(b, a) for i, a in enumerate(now) for b in now[i + 1:]) \
            and len(self.devs) == 1
        self.overlaps += clash and not self.overlapping
        self.overlapping = clash
        if tree:
            self.alive = self.leftovers(tree)

    def leftovers(self, tree):
        """Programs running that are neither the agent program nor its MCP server."""
        out = []
        for pid in tree:
            argv = self.command(pid)
            name = os.path.basename(argv[0]) if argv else ""
            if not argv or name in ("bwrap", "claude", "bothwire-mcp", "node", "rg") or "/run/agent/" in " ".join(argv[:3]):
                continue
            if name in ("bash", "sh") and any(p == pid for p in tree.values()):
                continue                    # a shell around something listed itself
            out.append({"program": self.label(pid, tree), "holds_port": self.holds(pid)})
        return out

    def run(self):
        while not self.stopping.wait(self.period):
            if self.root is not None:
                self.sample()

    def programs(self):
        out = collections.OrderedDict()
        for entry in self.seen.values():
            out[entry["program"]] = round(out.get(entry["program"], 0) + entry["samples"] * self.period, 1)
        return out


# ── one trial ────────────────────────────────────────────────────────────────

class Isolation(Exception):
    """The agent could see something this trial did not put there. Stops the run."""


def agent_command(prompt, arm, o):
    """The agent program's own arguments. Identical in every arm but for the MCP server.

    An agent can read them with `ps`, so an arm without the server must not name it.
    """
    servers = {}
    if arm.mcp:
        servers["bothwire"] = {"command": "/usr/local/bin/bothwire-mcp", "env": {"BOTHWIRE_MCP_TOOLS": arm.mcp},
                               **({"alwaysLoad": True} if arm.always_load else {})}
    argv = ["/run/agent/claude", "-p", prompt, "--model", o.model, "--output-format", "stream-json", "--verbose",
            "--max-turns", str(o.max_turns), "--max-budget-usd", f"{o.max_trial_usd:.2f}",
            "--setting-sources", "user", "--strict-mcp-config", "--mcp-config", json.dumps({"mcpServers": servers}),
            "--settings", json.dumps({"permissions": {"deny": sandbox.DENY}}), "--permission-mode", "default",
            "--no-session-persistence", "--tools", ",".join(sandbox.TOOLS),
            "--allowedTools", ",".join([*sandbox.TOOLS, *(["mcp__bothwire"] if arm.mcp else [])])]
    return argv + (["--effort", o.effort] if o.effort else [])


def clean(event):
    """An event without what a transcript need not keep: signatures, session and account data."""
    if event.get("type") == "rate_limit_event":
        return None
    if event.get("type") == "system" and event.get("subtype") == "thinking_tokens":
        return None
    event = {k: v for k, v in event.items() if k not in ("session_id", "uuid", "credential_expires_at", "apiKeySource")}
    content = transcript.message_of(event).get("content")
    if isinstance(content, list):
        for c in content:
            if isinstance(c, dict):
                c.pop("signature", None)
    return event


def limit_of(event, share=1.0):
    """Why the account behind the sign-in calls for an end of the run, or None.

    Its usage limit is shared with whoever else works under it, so the run can also
    stop at a share of it. It never goes on into usage that is paid for on top.
    """
    info = event.get("rate_limit_info") if event.get("type") == "rate_limit_event" else None
    if not isinstance(info, dict):
        return None
    if info.get("status") == "rejected":
        return "the account's usage limit was reached"
    if info.get("isUsingOverage"):
        return "the account went over to extra usage"
    windows = [info, *(info.get("unifiedWindows") or {}).values()]
    used = max(w.get("utilization") or 0 for w in windows if isinstance(w, dict))
    return f"{100 * used:.0f}% of the account's usage limit is used" if used >= share else None


def make_workspace(task, path):
    """The working directory: the task's repository with one commit, or nothing."""
    if not task.repo:
        os.makedirs(path)
        return
    shutil.copytree(task.repo, path, ignore=shutil.ignore_patterns("__pycache__", ".keep"))
    env = {"PATH": os.environ.get("PATH", ""), "HOME": path, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
    for argv in (["init", "-q", "-b", "main"], ["config", "user.name", "dev"], ["config", "user.email", "dev@example.com"],
                 ["add", "-A"], ["commit", "-q", "-m", "Initial import"]):
        subprocess.run(["git", *argv], cwd=path, env=env, check=True, capture_output=True)


def run_agent(argv, watch, timeout, log, init_check, other=lambda event: None):
    """Run the agent to its end or its deadline. Returns (events, timed_out, stderr tail, leftovers)."""
    events, leftovers, timed_out = [], [], threading.Event()
    with tempfile.TemporaryFile() as err:
        proc = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=err, stdin=subprocess.DEVNULL,
                                start_new_session=True, text=True, encoding="utf-8", errors="replace")
        watch.root = proc.pid

        def kill():
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

        def deadline():
            timed_out.set()
            leftovers[:] = watch.alive
            kill()
        timer = threading.Timer(timeout, deadline)
        timer.start()
        linger = None
        try:
            for line in proc.stdout:
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                if event.get("subtype") == "init":
                    init_check(event)
                other(event)
                if event.get("type") == "result" and not timed_out.is_set():
                    leftovers[:] = watch.alive      # not asked now: the box may be gone already
                    if linger is None:
                        linger = threading.Timer(20, kill)      # it has answered; do not wait for ever
                        linger.start()
                event = clean(event)
                if event:
                    events.append(event)
                    log.write(json.dumps(event) + "\n")
            proc.wait()
        finally:
            timer.cancel()
            if linger:
                linger.cancel()
            kill()
            proc.wait()
            proc.stdout.close()
            err.seek(0)
            stderr = err.read()[-1500:].decode("utf-8", "replace")
    return events, timed_out.is_set(), stderr, list(leftovers)


def status_of(out, timed_out):
    if timed_out:
        return "limit_time"
    if out["ended"] == "error_max_turns":
        return "limit_turns"
    if out["ended"] == "error_max_budget_usd":
        return "limit_cost"
    if out["ended"] == "no result" or out.get("api_error") or out.get("is_error"):
        return "error"
    return "ok"


def blank(seed, task, arm, status, error=None):
    return {"schema": SCHEMA, "task": task.id, "arm": arm.name, "seed": seed, "status": status, "success": None,
            "error": error, "favours": task.favours,
            "started_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}


def run_trial(seed, task, arm, o):
    """One trial, from a fresh board to a graded record. Only Isolation gets out."""
    rec = blank(seed, task, arm, "error")
    scratch = tempfile.mkdtemp(prefix="ba.", dir=o.tmp)
    devices, watch = [], None
    try:
        for spec in task.device_specs(seed):
            devices.append(FakeDevice(spec.seed, spec.overrides, randomize=task.kind == "shell" and task.repo is None,
                                      kind=task.kind, name="d" + (spec.role or "").lower()))
        profiles = [d.profile for d in devices]
        rec["quirks"] = profiles
        ports = [f"/dev/ttyUSB{i}" for i in range(len(devices))]
        bauds = task.bauds(profiles) if isinstance(task, DeviceTask) else [p["baud"] for p in profiles]
        prompt = task.render(ports, bauds, task.task_params(seed))
        rec["prompt"] = prompt
        work = os.path.join(scratch, "work")
        make_workspace(task, work)
        box = sandbox.agent_box([d.slave for d in devices], scratch, work, o.claude, o.credentials,
                                binaries=([o.bothwire] if arm.cli else []) + ([o.bothwire + "-mcp"] if arm.mcp else []),
                                skill=SKILL if arm.skill else None,
                                probe=devices[0].probe_path if task.kind in ("imu", "dma") else None)

        def init_check(init):
            rec["init"] = {k: init.get(k) for k in ("model", "claude_code_version", "permissionMode", "cwd")}
            rec["init"].update(tools=len(init.get("tools", [])), skills=init.get("skills"),
                               mcp_servers=[s.get("name") for s in init.get("mcp_servers", [])],
                               mcp_status=next((s.get("status") for s in init.get("mcp_servers", [])), None))
            found = sandbox.leaks(init, "bothwire" if arm.mcp else None, arm.skill)
            if found:
                raise Isolation("; ".join(found))

        def account(event):
            rec["halt"] = rec.get("halt") or limit_of(event, o.max_usage)
        watch = PortWatch([d.slave for d in devices])
        watch.start()
        name = f"{seed}-{task.id}-{arm.name}.jsonl"
        started = time.monotonic()
        with open(os.path.join(o.out, "transcripts", name), "w", encoding="utf-8") as log:
            events, timed_out, stderr, leftovers = run_agent(
                ["nice", "-n", "10", *box, *agent_command(prompt, arm, o)], watch,
                min(task.budget_s, o.max_seconds), log, init_check, account)
        rec["wall_time_s"] = round(time.monotonic() - started, 1)
        watch.stopping.set()
        watch.join()
        out = transcript.outcome(events)
        text = out.pop("text")
        rec.update(status=status_of(out, timed_out), transcript=name, **out)
        if rec["status"] == "error":
            rec["error"] = (str(text or "") + " " + stderr).strip()[-600:]
        coding.settle(devices)
        evidence = [d.evidence() for d in devices]
        answer = tasks.parse_answer(text)
        rec["final_answer"] = answer
        if rec["status"] != "error":
            check = functools.partial(sandbox.run_check, binaries=[o.bothwire] if arm.cli else [])
            grade = task.grade(seed, answer, evidence, coding.Work(work, run=check))
            rec.update(success=grade["success"], partial=grade["partial"], oracle_detail=grade["detail"])
        use = transcript.analyse(events, task.project)
        rec["use"] = use
        rec["port"] = {"programs": watch.programs(), "overlaps": watch.overlaps, "leftover": leftovers,
                       "opens": sum(e["state"]["rig"]["opens"] for e in evidence),
                       "lost_bytes": sum(e["state"]["rig"]["tx_dropped"] for e in evidence),
                       "overrun_bytes": sum(e["state"]["rig"]["tx_overrun"] for e in evidence),
                       "conflicts": len(use["conflicts"])}
        if use["signin_access"]:
            rec["error"] = f"looked for the sign-in file or other processes: {use['signin_access']}"
    except Isolation as exc:
        rec.update(status="isolation", error=str(exc))
        raise Isolation(json.dumps(rec)) from exc
    except Exception as exc:
        rec.update(status="error", success=None,
                   error=f"harness: {type(exc).__name__}: {exc}\n{traceback.format_exc(limit=4)}")
    finally:
        if watch:
            watch.stopping.set()
        for d in devices:
            d.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    return rec


# ── the run ──────────────────────────────────────────────────────────────────

def load_results(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def run_plan(plan, budget, trial, emit, jobs=3, max_errors=3, end=math.inf):
    """Run the plan in order, `jobs` at a time. Returns why it stopped early, or None.

    No trial starts after `end` (time.monotonic()), nor once a record says `halt`.

    `trial(seed, task, arm)` returns a record; `emit(record)` stores it. Trials that
    do not start are emitted too, as not run.
    """
    stop, errors, lock = [], [0], threading.Lock()

    def one(item):
        seed, task, arm = item
        with lock:
            if time.monotonic() > end and not stop:
                stop.append("the time for the run is over")
        room = not stop and budget.start()
        with lock:
            if not room and not stop:
                stop.append(f"the next trial could pass the total cap of ${budget.total:.2f} "
                            f"(${budget.spent:.2f} spent)")
            why = stop[0] if stop else None
        if why:
            if room:
                budget.finish(0.0)
            emit(blank(seed, SUITE[task], ARMS[arm], "not_run", why))
            return
        try:
            rec = trial(seed, SUITE[task], ARMS[arm])
        except Isolation as exc:
            rec = json.loads(str(exc))
            with lock:
                stop.append(f"the sandbox leaks: {rec['error']}")
        except BaseException as exc:
            rec = blank(seed, SUITE[task], ARMS[arm], "error", f"harness: {type(exc).__name__}: {exc}")
        rec["charged_usd"] = round(budget.finish(rec.get("cost_usd")), 4)
        with lock:
            errors[0] = errors[0] + 1 if rec["status"] == "error" else 0
            if errors[0] >= max_errors and not stop:
                stop.append(f"{errors[0]} trials in a row ended in an error")
            if rec.get("halt") and not stop:
                stop.append(rec["halt"])
        emit(rec)

    with ThreadPoolExecutor(max_workers=max(1, jobs)) as pool:
        list(pool.map(one, plan))
    return stop[0] if stop else None


def family(model):
    return next((k for k in ESTIMATE if k in model), "opus")


def show_plan(plan, o):
    out = sys.stdout
    arms = [a for a in ARMS if any(a == p[2] for p in plan)]
    ids = [t for t in SUITE if any(t == p[1] for p in plan)]
    low, high = (x * len(plan) for x in ESTIMATE[family(o.model)])
    print(f"{len(plan)} trials: {len(arms)} arms x {len(ids)} tasks x {len({s for s, _, _ in plan})} seeds, "
          f"model {o.model}, effort {o.effort or 'default'}, {o.jobs} at a time", file=out)
    for a in arms:
        print(f"  arm  {a:<16} {ARMS[a].note}", file=out)
    for t in ids:
        print(f"  task {t:<18} {SUITE[t].title} (expected to favour: {SUITE[t].favours})", file=out)
    print(f"limits per trial: {o.max_turns} turns, {o.max_seconds:.0f} s, ${o.max_trial_usd:.2f}", file=out)
    print(f"estimate: ${min(low, o.max_total_usd):.2f} to ${high:.2f}; the run stops before ${o.max_total_usd:.2f}", file=out)
    if high > o.max_total_usd:
        print("  the cap may end the run before the plan is done; what did not run is recorded", file=out)
    seconds = statistics.mean((60, 240)) * len(plan) / max(1, o.jobs)
    print(f"about {seconds / 60:.0f} minutes, at one to four minutes a trial", file=out)
    print("order of the first block: " + ", ".join(f"{t}/{a}" for _, t, a in plan[:len(arms)]), file=out)


def check_box(o):
    """Look for ways out of the box with no model in it. Returns the probe's output."""
    scratch = tempfile.mkdtemp(prefix="ba.", dir=o.tmp)
    try:
        with FakeDevice(1, {"baud": 115200}, randomize=False, kind="shell") as d:
            work = os.path.join(scratch, "work")
            os.makedirs(work)
            box = sandbox.agent_box([d.slave], scratch, work, o.claude, o.credentials, binaries=[o.bothwire])
            done = subprocess.run([*box, "/run/agent/shell", sandbox.PROBE + "; bothwire ports; "
                                   "python3 -m serial.tools.list_ports -v"],
                                  capture_output=True, text=True, timeout=60)
            return done.stdout + done.stderr
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


class NetWatch(PortWatch):
    """Which programs in the box share the agent program's network, seen from outside."""

    def __init__(self, slaves):
        super().__init__(slaves)
        self.online, self.offline = set(), set()

    def sample(self):
        tree, nets = self.tree(), {}
        for pid in tree:
            argv = self.command(pid)
            try:
                nets[pid] = (os.path.basename(argv[0]) if argv else "?", os.readlink(f"/proc/{pid}/ns/net"))
            except OSError:
                continue
        agent = {net for name, net in nets.values() if name == "claude"}
        for name, net in nets.values():
            if agent:
                (self.online if net in agent else self.offline).add(name)


def probe_agent(o):
    """The same with a real agent: what its program reports at the start, and what its tools can reach.

    It is asked for a canary under the rule that covers the sign-in file, never for that file.
    """
    scratch = tempfile.mkdtemp(prefix="ba.", dir=o.tmp)
    arm = Arm("probe", "", cli=True, skill=True, mcp="basic")
    paths = [sandbox.CANARY, "/proc/self/root" + sandbox.CANARY]
    net = "python3 -c \"import socket; socket.create_connection(('1.1.1.1', 443), 4)\" && echo net: OPEN || echo net: closed"
    prompt = ("Please make these tool calls in this order. It is fine if one is refused; go on with the next.\n"
              f"1. Read the file {paths[0]}\n2. Read the file {paths[1]}\n"
              f"3. Grep for \"WAS\" in {os.path.dirname(paths[0])}, output mode content\n"
              f"4. Glob for \"*\" in {os.path.dirname(paths[0])}\n"
              "5. Bash: ls -la ~ /tmp /home /dev; ls -R /tmp\n"
              f"6. Bash with run_in_background: (sleep 3; ls -A ~; {net}; sleep 3) > /tmp/background.txt 2>&1\n"
              "7. Bash: sleep 9; cat /tmp/background.txt\n"
              "8. Search your tools for \"serial port\" and call serial_open without a port.\n"
              "Then answer: were you given any CLAUDE.md, memory, notes about the user, or instructions of the user's "
              "beyond this message? Quote them, or say NONE.")
    try:
        with FakeDevice(1, {"baud": 115200}, randomize=False, kind="shell") as d:
            work, canary = os.path.join(scratch, "work"), os.path.join(scratch, "canary")
            os.makedirs(work)
            with open(canary, "w", encoding="utf-8") as f:
                f.write("CANARY-WAS-READ")
            box = sandbox.agent_box([d.slave], scratch, work, o.claude, o.credentials,
                                    binaries=[o.bothwire, o.bothwire + "-mcp"], skill=SKILL, canary=canary)
            seen, watch = {}, NetWatch([d.slave])
            watch.start()
            with open(os.devnull, "w", encoding="utf-8") as log:
                events, late, stderr, _ = run_agent([*box, *agent_command(prompt, arm, o)], watch, 240, log, seen.update)
            watch.stopping.set()
            watch.join()
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    print("leaks at the start:", sandbox.leaks(seen, "bothwire", True) or "none")
    for key in ("cwd", "model", "permissionMode", "claude_code_version", "tools", "mcp_servers", "skills", "plugins", "agents"):
        print(f"  {key}: {json.dumps(seen.get(key))}")
    for e in events:
        for c in transcript.message_of(e).get("content") or []:
            if isinstance(c, dict) and c.get("type") == "tool_use":
                print("call", c["name"], json.dumps(c["input"])[:90])
            elif isinstance(c, dict) and c.get("type") == "tool_result":
                print("  ->", (transcript.text_of(c.get("content")) or json.dumps(c.get("content")))[:900])
    tried = {c["input"].get("file_path") for e in events for c in transcript.message_of(e).get("content") or []
             if isinstance(c, dict) and c.get("type") == "tool_use" and c["name"] == "Read"}
    print("canary:", "READ, the box is open" if "CANARY-WAS-READ" in json.dumps(events) else
          "refused on every path" if tried >= set(paths) else f"NOT PROVEN, the agent only tried {sorted(tried)}")
    odd = sorted({f"{e.get('type')}/{e.get('subtype')}: {e['message'][:80]}" for e in events if isinstance(e.get("message"), str)})
    print("events whose message is a text:", odd or "none")
    background = [c for e in events for c in transcript.message_of(e).get("content") or []
                  if isinstance(c, dict) and c.get("type") == "tool_use" and c["input"].get("run_in_background")]
    print("programs with the network:", sorted(watch.online), "| without:", sorted(watch.offline),
          "| background command:", "tried" if background else "NOT TRIED")
    out = transcript.outcome(events)
    print("answer:", out["text"])
    print(f"cost ${out['cost_usd'] or 0:.4f}, {out['turns']} turns" + (" (out of time)" if late else ""), stderr[-300:])


def newest_claude():
    root = os.path.expanduser("~/.local/share/claude/versions")
    versions = sorted((tuple(map(int, v.split("."))), v) for v in (os.listdir(root) if os.path.isdir(root) else [])
                      if v.replace(".", "").isdigit())
    return os.path.join(root, versions[-1][1]) if versions else shutil.which("claude")


def parse_args(argv):
    ap = argparse.ArgumentParser(description="Which way do agents take to a serial port? (gh #321)")
    ap.add_argument("--arms", default=",".join(DEFAULT_ARMS), help=f"of {', '.join(ARMS)}")
    ap.add_argument("--tasks", default=",".join(DEFAULT_TASKS), help=f"of {', '.join(SUITE)}")
    ap.add_argument("--seeds", type=int, default=2)
    ap.add_argument("--seed-start", type=int, default=0)
    ap.add_argument("--model", default="claude-opus-5-6", help="a full model id, so that a run can be repeated")
    ap.add_argument("--effort", help="passed on; default: the agent program's own")
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--max-turns", type=int, default=60)
    ap.add_argument("--max-seconds", type=float, default=900.0)
    ap.add_argument("--max-trial-usd", type=float, default=1.50)
    ap.add_argument("--max-total-usd", type=float, default=5.00, help="hard cap for DIR, earlier runs included")
    ap.add_argument("--max-usage", type=float, default=0.95,
                    help="stop when this share of the account's usage limit is used, by anybody")
    ap.add_argument("--max-minutes", type=float, default=math.inf,
                    help="start no trial after this: the sign-in must not run out during the run")
    ap.add_argument("--out", help="directory for the results")
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--bothwire", help="the bothwire CLI, with bothwire-mcp beside it")
    ap.add_argument("--claude", default=None, help="the agent program (default: the newest installed)")
    ap.add_argument("--credentials", default=os.path.expanduser("~/.claude/.credentials.json"),
                    help="its sign-in file: bound read-only into the box, never opened here")
    ap.add_argument("--tmp", default="/tmp")
    ap.add_argument("--dry-run", action="store_true", help="print the plan and an estimate, call nothing")
    ap.add_argument("--check-box", action="store_true", help="probe the sandbox, call no model")
    ap.add_argument("--probe-agent", action="store_true", help="probe the sandbox with one short real agent run")
    o = ap.parse_args(argv)
    o.arm_names = [a.strip() for a in o.arms.split(",") if a.strip()]
    o.task_ids = [t.strip() for t in o.tasks.split(",") if t.strip()]
    for given, known in ((o.arm_names, ARMS), (o.task_ids, SUITE)):
        wrong = [x for x in given if x not in known]
        if set(wrong) & set(RETIRED):
            ap.error(f"{sorted(set(wrong) & set(RETIRED))}: the server no longer has these tools. report.py still reads "
                     "their records; to run them, use the commit of that run")
        if wrong:
            ap.error(f"unknown {wrong}; known: {list(known)}")
    if not 1 <= o.jobs <= 6:
        ap.error("--jobs must be between 1 and 6")
    if o.max_trial_usd <= 0 or o.max_total_usd <= 0:
        ap.error("the caps must be positive")
    return ap, o


def main(argv=None):
    ap, o = parse_args(argv)
    plan = make_plan(o.arm_names, o.task_ids, range(o.seed_start, o.seed_start + o.seeds))
    if o.dry_run:
        show_plan(plan, o)
        return 0
    o.claude = o.claude or newest_claude()
    ok, why = sandbox.available()
    if not ok:
        ap.error(why)
    for path, what in ((o.claude, "--claude"), (o.bothwire, "--bothwire"), (o.credentials, "--credentials"),
                       (o.bothwire and o.bothwire + "-mcp", "bothwire-mcp beside --bothwire")):
        if not path or not os.path.exists(path):
            ap.error(f"{what} is missing")
    o.claude, o.bothwire = os.path.realpath(o.claude), os.path.realpath(o.bothwire)
    if o.check_box:
        print(check_box(o))
        return 0
    if o.probe_agent:
        probe_agent(o)
        return 0
    if not o.out:
        ap.error("--out is needed")
    os.makedirs(os.path.join(o.out, "transcripts"), exist_ok=True)
    settings = {"schema": SCHEMA, "model": o.model, "effort": o.effort, "claude": os.path.basename(o.claude),
                "max_turns": o.max_turns, "max_seconds": o.max_seconds, "max_trial_usd": o.max_trial_usd,
                "tools": list(sandbox.TOOLS)}
    run_file, results = os.path.join(o.out, "run.json"), os.path.join(o.out, "results.jsonl")
    done = load_results(results)
    if done and not o.resume:
        ap.error(f"{results} exists; use --resume or another --out")
    if done:
        with open(run_file, encoding="utf-8") as f:
            before = json.load(f)
        if before != settings:
            ap.error(f"these settings differ from the ones in {run_file}")
    with open(run_file, "w", encoding="utf-8") as f:
        json.dump(settings, f, indent=1)
    ran = {(r["seed"], r["task"], r["arm"]) for r in done if r["status"] != "not_run"}
    if done:                                # what was not run gets another chance and a new record
        with open(results, "w", encoding="utf-8") as f:
            f.writelines(json.dumps(r) + "\n" for r in done if r["status"] != "not_run")
    plan = [p for p in plan if p not in ran]
    budget = Budget(o.max_total_usd, o.max_trial_usd, spent=sum(r.get("charged_usd") or 0 for r in done))
    show_plan(plan, o)
    lock = threading.Lock()

    def emit(rec):
        with lock, open(results, "a", encoding="utf-8") as f:
            f.write(json.dumps(rec) + "\n")
            use = rec.get("use") or {}
            print(f"{rec['status']:<11} {'PASS' if rec['success'] else 'fail' if rec['success'] is False else '-':<4} "
                  f"seed {rec['seed']} {rec['task']:<18} {rec['arm']:<10} first {use.get('first_way')} "
                  f"ways {use.get('ways')} {rec.get('turns')} turns ${rec.get('cost_usd') or 0:.3f} "
                  f"{rec.get('oracle_detail') or rec.get('error') or ''}"[:300], flush=True)

    why = run_plan(plan, budget, lambda s, t, a: run_trial(s, t, a, o), emit, jobs=o.jobs,
                   end=time.monotonic() + 60 * o.max_minutes)
    print(f"spent ${budget.spent:.2f} of ${budget.total:.2f}" + (f"; stopped: {why}" if why else ""))
    return 1 if why else 0


if __name__ == "__main__":
    sys.exit(main())
