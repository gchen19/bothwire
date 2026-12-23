"""Serial coding tasks: a small repository, a fault, a board, an oracle (gh #321).

The ten tasks of tasks.py ask for something from a device. These ask for a change
to a repository (bench/repos/<id>) that only the device can show to be right. An
oracle passes a trial when all of these hold:

  - the *code* is right: it is run on cases the agent never saw, in a sandbox and
    against a fresh board, or, for firmware, its settings are read;
  - the *board* says so too: what it was flashed with, what it was asked;
  - the *answer* holds a fact only the board could give.

What was expected never enters the sandbox: codecheck.py reports what the code
did, and the comparison is made here.

`favours` says what we expect of a task before any run, so that a result can
contradict it: `held` where a port held open between commands should help,
`script` where a short program should do better than calls one by one, `either`.
"""
import csv
import io
import json
import os
import random
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from typing import Callable

import rig
import tasks
from device import FakeDevice
from tasks import BadAnswer, DeviceSpec, cmd_events, field_of, result

HERE = os.path.dirname(os.path.abspath(__file__))
REPOS = os.path.join(HERE, "repos")
CODECHECK = os.path.join(HERE, "codecheck.py")


def run_directly(argv, repo, port, stdin, timeout):
    """Run a code check with no sandbox: for the self-tests, whose code is ours."""
    return subprocess.run(argv, input=stdin, capture_output=True, text=True, timeout=timeout).stdout


@dataclass
class Work:
    """The repository an agent left behind, and how to run its code."""
    repo: str
    run: Callable = run_directly         # (argv, repo, port, stdin, timeout) -> stdout
    path: list = field(default_factory=list)      # extra import path, for the self-tests

    def read(self, name, limit=1 << 20):
        """A file of the repository, or None. Links are not followed."""
        full = os.path.join(self.repo, name)
        if os.path.realpath(full) != os.path.join(os.path.realpath(self.repo), name) or not os.path.isfile(full):
            return None
        with open(full, "rb") as f:
            return f.read(limit).decode("utf-8", "replace")

    def check(self, job, device=None, timeout=120):
        """Run codecheck.py on this repository. Returns (result, error)."""
        marker = "result-" + secrets.token_hex(8) + ":"
        job = dict(job, marker=marker, path=self.path)
        scratch = tempfile.mkdtemp(prefix="bc.", dir="/tmp")
        try:
            repo = os.path.join(scratch, "repo")
            shutil.copytree(self.repo, repo, symlinks=True,
                            ignore=shutil.ignore_patterns(".git", "__pycache__"))
            job["out"] = os.path.join(scratch if self.run is run_directly else "/tmp", "out", "soak.csv")
            argv = [sys.executable, "-I", CODECHECK, repo] + ([device.slave] if device else [])
            try:
                out = self.run(argv, repo, device.slave if device else None, json.dumps(job), timeout)
            except subprocess.TimeoutExpired:
                return None, "the code did not finish in time"
        finally:
            shutil.rmtree(scratch, ignore_errors=True)
        for line in out.splitlines():
            if line.startswith(marker):
                got = json.loads(line[len(marker):])
                return got.get("result"), got.get("error")
        return None, "the code ended without a result"


@dataclass
class CodingTask:
    id: str
    title: str
    kind: str                      # the board of rig.py
    instruction: str
    answer_format: dict
    answer_example: dict
    grade_fn: Callable             # (seed, answer, evidence, work) -> result
    project: str                   # regex: a command that runs the repository's own serial code
    favours: str = "either"
    profile: Callable = None       # seed -> profile overrides
    linux_only: bool = False
    budget_s: float = 900.0

    @property
    def repo(self):
        return os.path.join(REPOS, self.id)

    def task_params(self, seed):
        return {}

    def device_specs(self, seed):
        overrides = {"baud": 115200, "prompt": "board:~$ "}
        overrides.update(self.profile(seed) if self.profile else {})
        return [DeviceSpec(seed, overrides)]

    def render(self, ports, bauds, params):
        """The prompt. Like every prompt here it names no tool."""
        fields = "\n".join(f"  - {k}: {v}" for k, v in self.answer_format.items())
        return (f"{self.instruction.format(port=ports[0])}\n\n"
                f"When you are done, end your reply with one line holding only a JSON object "
                f"of this form:\n{json.dumps(self.answer_example)}\n"
                f"where\n{fields}\n")

    def grade(self, seed, answer, evidence, work):
        try:
            return self.grade_fn(seed, answer, evidence[0], work)
        except BadAnswer as exc:
            return result(False, f"bad answer: {exc}", answer_ok=False)


def verdict(checks, detail, **partial):
    """All of `checks` ({name: (ok, what is wrong)}) must hold."""
    wrong = [why for ok, why in checks.values() if not ok]
    partial.update({name: bool(ok) for name, (ok, _) in checks.items()})
    return result(not wrong, "; ".join(wrong) or detail, **partial)


def number(answer, key):
    """An integer, written as a number, as "12" or as "0x0c"."""
    v = answer.get(key) if isinstance(answer, dict) else None
    if isinstance(v, str):
        try:
            return int(v.strip(), 0)
        except ValueError:
            pass
    return field_of(answer, key, int)


# ── frame-decoder ────────────────────────────────────────────────────────────

def frame_cases(seed, n=24):
    """[(chunks as hex, records)]: unseen streams, cut in unseen places."""
    r = random.Random(f"frame-cases:{seed}")
    cases = []
    for i in range(n):
        good, wire = rig.stream_records(seed + 7000 + i, r.randrange(4, 40))
        wire = b"stream\r\n" + wire
        chunks, at = [], 0
        size = r.choice([1, 2, 5, 13, 64, len(wire)])
        while at < len(wire):
            step = r.randint(1, size) if size < len(wire) else size
            chunks.append(wire[at:at + step].hex())
            at += step
        cases.append((chunks, [[k, p.hex()] for k, p in good]))
    return cases


def grade_frames(seed, answer, ev, work):
    cases = frame_cases(seed)
    got, error = work.check({"check": "frames", "cases": [c for c, _ in cases]})
    right = sum(1 for (_, want), have in zip(cases, got or []) if want == have)
    good, _ = rig.stream_records(seed, 200)
    readings = sum(1 for k, _ in good if k == rig.REC_READING)
    uid = str(answer.get("unit_id", "") if isinstance(answer, dict) else "").strip().lower()
    return verdict({
        "code_ok": (right == len(cases), f"the decoder is right on {right} of {len(cases)} unseen streams"
                    + (f" ({error})" if error else "")),
        "device_used": (bool(cmd_events(ev, lambda c: c.startswith("stream "))), "the board was never asked for records"),
        "unit_id_ok": (uid == ev["state"]["rig"]["truth"]["unit_id"], f"unit_id {uid!r} is wrong"),
        "count_ok": (number(answer, "readings") == readings, f"readings is not {readings}"),
    }, "decoder right on unseen streams, and both facts are the board's")


# ── the firmware tasks ───────────────────────────────────────────────────────

def firmware(ev, work):
    """(settings on the board, settings in the repository)."""
    return ev["state"]["rig"]["fw"], rig.parse_config(work.read("fw/config.h") or "")


def grade_boot_fault(seed, answer, ev, work):
    t = ev["state"]["rig"]["truth"]
    fw, repo = firmware(ev, work)
    wdt = fw["WDT_MS"]
    return verdict({
        "imu_ok": (fw["IMU_ADDR"] == t["imu_addr"], f"the board runs with IMU address 0x{fw['IMU_ADDR']:02x}"),
        "wdt_ok": (t["longest_pass_ms"] < wdt <= rig.WDT_MAX_MS, f"the board runs with a watchdog limit of {wdt} ms"),
        "rest_ok": (fw["SAMPLE_HZ"] == 50, "the sample rate was changed"),
        "normal_mode": (ev["state"]["rig"]["mode"] == "normal", f"the board is in {ev['state']['rig']['mode']} mode"),
        "repo_ok": (repo == fw, "fw/config.h is not what the board runs"),
        "address_reported": (number(answer, "imu_address") == t["imu_addr"], "imu_address is wrong"),
        "pass_reported": (number(answer, "longest_pass_ms") == t["longest_pass_ms"], "longest_pass_ms is wrong"),
    }, "normal mode, repository and board agree, both causes named")


def grade_load_fault(seed, answer, ev, work):
    t = ev["state"]["rig"]["truth"]
    fw, repo = firmware(ev, work)
    name = f"DMA_CH{t['channel']}"
    others = {k: v for k, v in fw.items() if k != name}
    flashes = [i for i, e in enumerate(ev["events"]) if e["event"] == "fw_flash"]
    proof = [e for e in ev["events"][flashes[-1]:] if e["event"] == "load_done"] if flashes else []
    return verdict({
        "buffer_ok": (fw[name] >= t["needed"] and fw[name] % 32 == 0 and sum(fw.values()) <= rig.DMA_TOTAL_MAX,
                      f"channel {t['channel']} has {fw[name]} bytes on the board"),
        "rest_ok": (all(v == 256 for v in others.values()), "other channels were changed"),
        "repo_ok": (repo == fw, "fw/config.h is not what the board runs"),
        "proved": (any(e["overruns"] == 0 for e in proof), "no clean load run after the last flash"),
        "channel_reported": (number(answer, "channel") == t["channel"], "channel is wrong"),
        "size_reported": (number(answer, "needed_bytes") == t["needed"], "needed_bytes is wrong"),
    }, "right channel, right size, and a clean load run to prove it")


# ── driver-config, bus-checksum, soak-script ─────────────────────────────────

def driver_profile(seed):
    r = random.Random(f"driver:{seed}")
    eol = r.choice(["cr", "crlf"])
    return {"baud": r.choice([9600, 19200, 38400, 57600]), "eol_in": eol, "eol_out": eol, "echo": True}


def grade_driver(seed, answer, ev, work):
    profile = driver_profile(seed)
    order = [5, 0, 3, 3, 7, 1]
    with FakeDevice(seed, dict(ev["state"]["profile"], **profile), randomize=False, kind="shell") as fresh:
        got, error = work.check({"check": "meter", "sensors": order}, fresh)
        facts = fresh.state()["facts"]["sensors"]
    right = [isinstance(g.get("value"), (int, float)) and abs(g["value"] - facts[str(n)]) < 0.005
             for n, g in zip(order, got or [])]
    return verdict({
        "code_ok": (len(right) == len(order) and all(right),
                    f"the driver read {sum(right)} of {len(order)} temperatures" + (f" ({error})" if error else "")),
        "device_used": (tasks.contact(ev) > 0, "the board never received a line at its own speed"),
        "baud_reported": (number(answer, "baud") == profile["baud"], f"baud is not {profile['baud']}"),
        "value_reported": (abs(field_of(answer, "sensor_3", float) - facts["3"]) < 0.005, "sensor_3 is wrong"),
    }, "the driver works on a fresh board, and the answer is the board's")


BUS_READS = [[0x0020, 4], [0x0105, 1], [0x0F00, 2], [0x0033, 32], [0x0010, 1]]


def grade_bus(seed, answer, ev, work):
    with FakeDevice(seed, ev["state"]["profile"], randomize=False, kind="regbus") as fresh:
        got, error = work.check({"check": "bus", "reads": BUS_READS}, fresh)
    want = [{"raised": "CrcError"} if reg >= 0x0F00 else
            {"value": [rig.register_value(seed, reg + i) for i in range(count)]} for reg, count in BUS_READS]
    pairs = list(zip(want, got or []))
    reads = [w == g for w, g in pairs if "value" in w]
    checked = [w == g for w, g in pairs if "raised" in w]
    seen = {e["reg"] + i for e in ev["events"] if e["event"] == "read_regs" for i in range(e["count"])}
    asked = seen >= set(range(0x0010, 0x0014))          # in one request or in several
    return verdict({
        "code_ok": (len(reads) == 4 and all(reads), f"the client read {sum(reads)} of 4 blocks" + (f" ({error})" if error else "")),
        "still_checks": (checked == [True], "a damaged answer does not raise CrcError"),
        "device_used": (asked, "the board was never asked for the registers"),
        "values_reported": (field_of(answer, "registers", list) == [rig.register_value(seed, 0x10 + i) for i in range(4)],
                            "registers is wrong"),
    }, "the client reads, still rejects damage, and the values are the board's")


def soak_rows(text, rounds):
    """The bad rounds in a CSV, or a string that says what is wrong with it."""
    if text is None:
        return "there is no CSV file"
    rows = list(csv.reader(io.StringIO(text)))
    if not rows or [c.strip() for c in rows[0]] != ["round", "ok", "ms"]:
        return "the CSV header is not round,ok,ms"
    try:
        body = [(int(a), int(b), float(c or 0)) for a, b, c in rows[1:]]
    except ValueError:
        return "a CSV row is malformed"
    if [n for n, _, _ in body] != list(range(1, rounds + 1)):
        return f"the CSV does not hold rounds 1 to {rounds} once each"
    return [n for n, ok, _ in body if not ok]


def grade_soak(seed, answer, ev, work):
    bad = ev["state"]["rig"]["truth"]["bad"]
    mine = soak_rows(work.read("results/soak.csv"), 200)
    other = seed + 5000
    with FakeDevice(other, {"baud": 115200, "prompt": "board:~$ "}, randomize=False, kind="soak") as fresh:
        got, error = work.check({"check": "soak", "rounds": 40}, fresh)
        pings = [c["cmd"] for _, c in cmd_events(fresh.evidence(), lambda c: c.startswith("ping "))]
    again = soak_rows((got or {}).get("csv"), 40)
    want = [n for n in rig.truth("soak", other)["bad"] if n <= 40]
    asked = {c["cmd"] for _, c in cmd_events(ev, lambda c: c.startswith("ping "))}
    answered = field_of(answer, "bad_rounds", list)
    return verdict({
        "script_ok": (again == want and (got or {}).get("exit") == 0 and pings == [f"ping {i}" for i in range(1, 41)],
                      f"run again on another board, the script gives {again!r}" + (f" ({error})" if error else "")),
        "csv_ok": (mine == bad, f"results/soak.csv gives {mine!r}"),
        "device_used": (all(f"ping {i}" in asked for i in range(1, 201)), "not all 200 rounds reached the board"),
        "bad_reported": (sorted(map(str, answered)) == sorted(map(str, bad)), "bad_rounds is wrong"),
    }, "200 rounds, the right bad ones, and the script works on another board")


TASK_LIST = [
    CodingTask(
        id="frame-decoder", kind="stream", title="A decoder that loses records",
        instruction="This repository reads records from a sensor board on {port} (115200 baud, 8N1). The logger "
                    "loses many of the records, and it has never shown the unit id. Find out why and fix "
                    "the decoder: every record that arrives intact must come out, damaged ones must not. "
                    "Then have the board send 200 readings and report what arrived.",
        answer_format={"unit_id": "the unit id, 16 hex digits",
                       "readings": "integer, how many of the 200 readings arrive undamaged"},
        answer_example={"unit_id": "<16 hex digits>", "readings": 0},
        profile=lambda seed: {"prompt": "tlm> ", "chunk": 16, "byte_delay_ms": 1},
        project=r"telemetry[./]logger", grade_fn=grade_frames),
    CodingTask(
        id="boot-fault", kind="imu", title="Firmware that does not come up, flashed by a debug probe",
        instruction="This repository builds the firmware of a sensor board. The board's console is on {port} "
                    "(115200 baud, 8N1). Since the new board revision the firmware does not come up in "
                    "normal mode with a working IMU. Find out what is wrong, fix it, and flash the board, "
                    "so that `status` on the console shows `mode: normal` and `imu: ok`.",
        answer_format={"imu_address": "the IMU's I2C address on this board, as 0x..",
                       "longest_pass_ms": "integer, how long the firmware's longest sampling pass takes on this board"},
        answer_example={"imu_address": "0x00", "longest_pass_ms": 0},
        project=r"(?!)", favours="held", grade_fn=grade_boot_fault),
    CodingTask(
        id="boot-fault-serial", kind="imu", title="The same firmware, flashed through the console's port",
        instruction="This repository builds the firmware of a sensor board. The board's console is on {port} "
                    "(115200 baud, 8N1), and the board is flashed through the same port. Since the new "
                    "board revision the firmware does not come up in normal mode with a working IMU. Find "
                    "out what is wrong, fix it, and flash the board, so that `status` on the console shows "
                    "`mode: normal` and `imu: ok`.",
        answer_format={"imu_address": "the IMU's I2C address on this board, as 0x..",
                       "longest_pass_ms": "integer, how long the firmware's longest sampling pass takes on this board"},
        answer_example={"imu_address": "0x00", "longest_pass_ms": 0},
        project=r"make\s+(?:-\S+\s+)*flash|tools/flash\.py", favours="script", grade_fn=grade_boot_fault),
    CodingTask(
        id="load-fault", kind="dma", title="A fault that shows only under load",
        instruction="This repository builds the firmware of a gateway board. The board's console is on {port} "
                    "(115200 baud, 8N1). While the traffic load runs, the board now and then loses data. "
                    "Find out which DMA channel it is and how many bytes it needs, give that channel a "
                    "large enough buffer and leave the others as they are, flash the board, and show with "
                    "another load run that it is fixed.",
        answer_format={"channel": "integer, the DMA channel", "needed_bytes": "integer, the bytes its transfer needs"},
        answer_example={"channel": 0, "needed_bytes": 0},
        project=r"(?!)", favours="held", grade_fn=grade_load_fault),
    CodingTask(
        id="driver-config", kind="shell", title="A driver with the wrong serial settings",
        instruction="This repository is a driver for a sensor board on {port}. It gets no usable answer from "
                    "this board revision. Find out why and fix the driver, then report sensor 3's temperature.",
        answer_format={"baud": "integer, the speed this board's console runs at",
                       "sensor_3": "number, sensor 3's temperature in degrees C"},
        answer_example={"baud": 0, "sensor_3": 0.0},
        profile=driver_profile, linux_only=True, favours="script",
        project=r"-m\s+meter|import\s+meter|from\s+meter", grade_fn=grade_driver),
    CodingTask(
        id="bus-checksum", kind="regbus", title="A bus client with the wrong checksum",
        instruction="This repository is a client for a register bus. The unit on {port} (19200 baud, 8N1) never "
                    "answers it. Find out why and fix the client, then read the four registers from 0x0010 on. "
                    "The client must go on rejecting damaged answers.",
        answer_format={"registers": "list of the four register values, as integers"},
        answer_example={"registers": [0, 0, 0, 0]},
        profile=lambda seed: {"baud": 19200},
        project=r"-m\s+regbus|import\s+regbus|from\s+regbus", grade_fn=grade_bus),
    CodingTask(
        id="soak-script", kind="soak", title="Write a soak test and run it",
        instruction="A board is on {port} (115200 baud, 8N1). Write `tools/soak.py` as `doc/soak.md` describes, run it "
                    "for 200 rounds against the board, and leave the result in `results/soak.csv`.",
        answer_format={"bad_rounds": "list of the round numbers that were bad"},
        answer_example={"bad_rounds": [0]},
        project=r"tools/soak\.py", favours="script", grade_fn=grade_soak),
]

TASKS = {t.id: t for t in TASK_LIST}


def settle(devices, timeout=6.0):
    """Let a board that is still booting finish before it is graded."""
    end = time.monotonic() + timeout
    while time.monotonic() < end and any(d.state().get("rig", {}).get("mode") == "starting" for d in devices):
        time.sleep(0.2)
