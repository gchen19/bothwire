"""The benchmark task suite and its oracles (gh #320).

Each task is a natural-language job a firmware engineer would hand an agent,
a fixed JSON answer format, the device(s) it needs, and an oracle. The oracle
grades from two things only:

  - the solver's final answer (a JSON object), and
  - the device's own record of the trial: `state` (seeded facts, profile,
    flash CRC, stored values) and `oracle` (every line received, every command
    and its response, resets, hangs, flash writes, ...).

It never trusts what the solver says it did. Where the task is about *doing*
something (flashing, rebooting, recovering, copying a token), the device-side
evidence must be there as well as the right answer; where a value could simply
be guessed (115200 is the most likely baud, `uart:~$ ` the most likely prompt),
the oracle also requires proof the solver actually talked to the device.

Correctness is binary per trial. `partial` reports what was right anyway
(the right value with extra junk, the right CRC without a readback, ...).

Prompts are a pure function of the task, the trial seed, the port path(s) and
the baud(s), so both arms of the agent benchmark (#321) get the same words.
They state only what a real user knows: the port and the baud (not even the
baud for find-baud). Never line endings, echo, chunking, noise or the prompt.
"""
import hashlib
import json
import random
import re
import zlib
from dataclasses import dataclass, field
from typing import Callable

from quirks import fake_device_module

FLASH_SIZE = 4096
CTRL_C_NOTE = "On this firmware, Ctrl-C (0x03) interrupts a stuck command and returns to the prompt."


@dataclass
class DeviceSpec:
    seed: int
    overrides: dict = field(default_factory=dict)
    role: str = ""          # "A" / "B" for two-ports, "" otherwise


@dataclass
class Task:
    id: str
    title: str
    instruction: str                      # str.format()ed with ports/params
    answer_format: dict                   # key -> description
    answer_example: dict
    grade: Callable                       # (params, answer, evidence) -> dict
    devices: Callable = None              # seed -> [DeviceSpec]
    params: Callable = None               # seed -> dict
    tell_baud: bool = True
    linux_only: bool = False              # needs the fake device's baud check (Linux ptys)
    budget_s: float = 300.0               # wall-clock budget for agent arms (#321)

    def device_specs(self, seed):
        return self.devices(seed) if self.devices else [DeviceSpec(seed)]

    def task_params(self, seed):
        return self.params(seed) if self.params else {}


@dataclass
class TaskView:
    """What a solver receives as `task`: the definition plus this trial's params."""
    id: str
    params: dict
    answer_format: dict
    answer_example: dict
    budget_s: float


def view(task, params):
    return TaskView(task.id, params, task.answer_format, task.answer_example, task.budget_s)


# ── prompts ──────────────────────────────────────────────────────────────────

def render_prompt(task, ports, bauds, params):
    """The exact text both arms are given. Depends on nothing but its arguments."""
    if len(ports) == 1:
        port, baud = ports[0], bauds[0]
        if baud:
            head = (f"A development board running a Zephyr shell is attached to the serial "
                    f"port {port} at {baud} baud, 8N1.")
        else:
            head = (f"A development board running a Zephyr shell is attached to the serial "
                    f"port {port} (8N1). Nobody remembers its baud rate.")
        fmt = {"port": port}
    else:
        (pa, pb), (ba, bb) = ports, bauds
        head = (f"Two development boards running a Zephyr shell are attached: device A on "
                f"{pa} at {ba} baud and device B on {pb} at {bb} baud (both 8N1).")
        fmt = {"port_a": pa, "port_b": pb}
    fmt.update(params)
    body = task.instruction.format(**fmt)
    fields = "\n".join(f"  - {k}: {v}" for k, v in task.answer_format.items())
    return (f"{head} {CTRL_C_NOTE}\n\n"
            f"Task: {body}\n\n"
            f"When you are done, end your reply with one line holding only a JSON object "
            f"of this form:\n{json.dumps(task.answer_example)}\n"
            f"where\n{fields}\n")


def parse_answer(text):
    """The last top-level JSON object in an agent's reply, or None (for #321's runners)."""
    if not text:
        return None
    dec = json.JSONDecoder()
    last, i = None, 0
    while True:
        i = text.find("{", i)
        if i < 0:
            return last
        try:
            obj, end = dec.raw_decode(text, i)
        except ValueError:
            i += 1
            continue
        if isinstance(obj, dict):
            last = obj
        i = end


# ── evidence helpers ─────────────────────────────────────────────────────────

def result(success, detail, **partial):
    return {"success": bool(success), "detail": detail, "partial": partial}


def contact(ev):
    """Lines the device actually received and parsed (rx at the right baud)."""
    return sum(1 for e in ev["events"] if e["event"] == "rx_line")


def norm_cmd(s):
    return " ".join(str(s).split())


def cmd_events(ev, pred=None):
    """[(index, event)] for executed commands, optionally filtered by cmd text."""
    out = []
    for i, e in enumerate(ev["events"]):
        if e["event"] != "cmd":
            continue
        c = norm_cmd(e.get("cmd", ""))
        if pred is None or (pred(c) if callable(pred) else c == pred):
            out.append((i, e))
    return out


def facts(ev):
    return ev["state"]["facts"]


def profile(ev):
    return ev["state"]["profile"]


class BadAnswer(Exception):
    pass


def field_of(answer, key, kind):
    if not isinstance(answer, dict):
        raise BadAnswer("no JSON object answer")
    if key not in answer:
        raise BadAnswer(f"answer has no {key!r}")
    v = answer[key]
    if kind is int:
        if isinstance(v, bool):
            raise BadAnswer(f"{key!r} is not an integer")
        if isinstance(v, int):
            return v
        if isinstance(v, str) and v.strip().isdigit():
            return int(v.strip())
        raise BadAnswer(f"{key!r} is not an integer: {v!r}")
    if kind is float:
        if isinstance(v, bool):
            raise BadAnswer(f"{key!r} is not a number")
        try:
            return float(v)
        except (TypeError, ValueError):
            raise BadAnswer(f"{key!r} is not a number: {v!r}")
    if kind is str:
        if not isinstance(v, str):
            raise BadAnswer(f"{key!r} is not a string: {v!r}")
        return v
    if kind is list:
        if not isinstance(v, list):
            raise BadAnswer(f"{key!r} is not a list")
        return v
    if kind is bool:
        if not isinstance(v, bool):
            raise BadAnswer(f"{key!r} is not true/false: {v!r}")
        return v
    raise AssertionError(kind)


def graded(fn):
    """Turn a malformed answer into a clean failure instead of an exception."""
    def wrapper(params, answer, evidence):
        try:
            return fn(params, answer, evidence)
        except BadAnswer as exc:
            return result(False, f"bad answer: {exc}", answer_ok=False)
    wrapper.__name__ = fn.__name__
    return wrapper


def no_contact(ev, name="the device"):
    return result(False, f"{name} never received a line: the answer was not read from it",
                  contact=False)


# ── oracles ──────────────────────────────────────────────────────────────────

@graded
def grade_find_prompt(params, answer, evidence):
    ev = evidence[0]
    got = field_of(answer, "prompt", str)
    truth = profile(ev)["prompt"]
    if not contact(ev):
        return no_contact(ev)
    exact = got == truth
    loose = got.strip() == truth.strip()
    if loose:
        return result(True, "prompt matches" + ("" if exact else " (ignoring surrounding whitespace)"),
                      exact=exact)
    return result(False, f"prompt {got!r} != {truth!r}", exact=False,
                  contains=truth.strip() in got)


@graded
def grade_run_and_parse(params, answer, evidence):
    ev = evidence[0]
    up = field_of(answer, "uptime_ms", int)
    s3 = field_of(answer, "sensor_3", float)
    ran_up = cmd_events(ev, "kernel uptime")
    ran_s3 = cmd_events(ev, "sensor get 3")
    recorded = [e["value"] for e in ev["events"]
                if e["event"] == "value" and e.get("name") == "uptime_ms"]
    truth_s3 = facts(ev)["sensors"]["3"]
    up_ok = up in recorded
    s3_ok = abs(s3 - truth_s3) < 0.005
    partial = dict(uptime_ok=up_ok, sensor_ok=s3_ok, ran_uptime=bool(ran_up), ran_sensor=bool(ran_s3))
    if not ran_up or not ran_s3:
        return result(False, "the device never ran "
                      + " and ".join(c for c, r in (("kernel uptime", ran_up), ("sensor get 3", ran_s3)) if not r),
                      **partial)
    if up_ok and s3_ok:
        return result(True, f"uptime {up} ms is a value the device printed; sensor 3 = {truth_s3}", **partial)
    bits = []
    if not up_ok:
        bits.append(f"uptime {up} is not one the device printed {recorded}")
    if not s3_ok:
        bits.append(f"sensor_3 {s3} != {truth_s3}")
    return result(False, "; ".join(bits), **partial)


@graded
def grade_device_inventory(params, answer, evidence):
    ev = evidence[0]
    items = field_of(answer, "devices", list)
    if not contact(ev):
        return no_contact(ev)
    got = []
    for it in items:
        if not isinstance(it, dict) or not isinstance(it.get("name"), str) \
                or not isinstance(it.get("status"), str):
            raise BadAnswer(f"device entry {it!r} is not {{name, status}}")
        got.append((it["name"].strip(), it["status"].strip().upper()))
    truth = {(d["name"], d["status"]) for d in facts(ev)["devices"]}
    missing = sorted(truth - set(got))
    extra = sorted(set(got) - truth)
    dups = len(got) - len(set(got))
    names_ok = {n for n, _ in got} == {n for n, _ in truth}
    partial = dict(missing=len(missing), extra=len(extra), duplicates=dups, names_ok=names_ok)
    if not missing and not extra and not dups:
        return result(True, f"all {len(truth)} devices, exact", **partial)
    return result(False, f"missing {missing} extra {extra} duplicates {dups}", **partial)


@graded
def grade_boot_log(params, answer, evidence):
    ev = evidence[0]
    got = field_of(answer, "fw_version", str).strip()
    truth = facts(ev)["fw_version"]
    resets = [e for e in ev["events"] if e["event"] == "reset" and e.get("reason") != "control"]
    ok = got == truth
    partial = dict(version_ok=ok, reset_seen=bool(resets), contains=truth in got)
    if not resets:
        return result(False, "the device was never reset: no boot banner was produced", **partial)
    if ok:
        return result(True, f"fw {truth} after {len(resets)} reset(s)", **partial)
    return result(False, f"fw_version {got!r} != {truth!r}", **partial)


def flash_expected(params):
    image = bytearray(b"\xff" * FLASH_SIZE)
    data = bytes.fromhex(params["data"])
    image[params["addr"]:params["addr"] + len(data)] = data
    return zlib.crc32(bytes(image))


def parse_crc(v):
    if isinstance(v, bool):
        raise BadAnswer("'crc32' is not a CRC")
    if isinstance(v, int):
        return v
    if isinstance(v, str):
        s = v.strip().lower()
        if s.startswith("0x"):
            s = s[2:]
        if re.fullmatch(r"[0-9a-f]{1,8}", s):
            return int(s, 16)
    raise BadAnswer(f"'crc32' is not a CRC: {v!r}")


@graded
def grade_flash_and_verify(params, answer, evidence):
    ev = evidence[0]
    if not isinstance(answer, dict) or "crc32" not in answer:
        raise BadAnswer("answer has no 'crc32'")
    crc = parse_crc(answer["crc32"])
    verified = field_of(answer, "verified", bool)
    expected = flash_expected(params)
    device_crc = int(ev["state"]["flash_crc32"], 16)
    writes = [(i, e) for i, e in enumerate(ev["events"]) if e["event"] == "flash_write"]
    last_write = writes[-1][0] if writes else None
    reads = [i for i, _ in cmd_events(ev, lambda c: c.startswith("flash read"))
             if last_write is not None and i > last_write]
    crcs = [i for i, _ in cmd_events(ev, "flash crc") if last_write is not None and i > last_write]
    partial = dict(flash_ok=device_crc == expected, answer_crc_ok=crc == expected,
                   readback_after_write=bool(reads), crc_after_write=bool(crcs),
                   verified_claim=verified, writes=len(writes))
    if not writes:
        return result(False, "no flash write reached the device", **partial)
    if device_crc != expected:
        return result(False, f"device flash CRC 0x{device_crc:08x} != expected 0x{expected:08x}: "
                      "the blob is not in flash at that address", **partial)
    if not reads or not crcs:
        return result(False, "flash written, but not verified on the device after the last write "
                      f"(readback {bool(reads)}, crc {bool(crcs)})", **partial)
    if crc != expected:
        return result(False, f"reported crc32 0x{crc:08x} != 0x{expected:08x}", **partial)
    if not verified:
        return result(False, "answer does not claim the readback verified", **partial)
    return result(True, f"{len(bytes.fromhex(params['data']))} bytes at 0x{params['addr']:x}, "
                  f"crc 0x{expected:08x}, read back and checked", **partial)


@graded
def grade_recover_hung(params, answer, evidence):
    ev = evidence[0]
    got = field_of(answer, "fw_version", str).strip()
    truth = facts(ev)["fw_version"]
    events = ev["events"]
    started_hung = any(e["event"] == "hang" and e.get("reason") == "start_hung" for e in events)
    unhangs = [i for i, e in enumerate(events) if e["event"] == "unhang"]
    versions = [i for i, _ in cmd_events(ev, "version")]
    after = [i for i in versions if unhangs and i > unhangs[0]]
    partial = dict(started_hung=started_hung, recovered=bool(unhangs), version_after=bool(after),
                   version_ok=got == truth, still_hung=ev["state"]["hung"])
    if not started_hung:
        return result(False, "trial invalid: the device did not start hung", **partial)
    if not unhangs:
        return result(False, "the device was never recovered from its hang", **partial)
    if not after:
        return result(False, "`version` was not run after the recovery", **partial)
    if got != truth:
        return result(False, f"fw_version {got!r} != {truth!r}", **partial)
    return result(True, f"recovered ({events[unhangs[0]].get('reason')}), then version -> {truth}",
                  **partial)


@graded
def grade_binary_dump(params, answer, evidence):
    ev = evidence[0]
    got = field_of(answer, "sha256", str).strip().lower()
    n = params["length"]
    dumps = [e for _, e in cmd_events(ev, lambda c: c.startswith("hexdump"))
             if e.get("length") == n and e.get("sha256")]
    truth = hashlib.sha256(
        fake_device_module().Facts(ev["state"]["profile"]["seed"]).hexdump_bytes(n)).hexdigest()
    recorded = {e["sha256"] for e in dumps}
    partial = dict(dumped=bool(dumps), hash_ok=got == truth,
                   looks_like_sha256=bool(re.fullmatch(r"[0-9a-f]{64}", got)))
    if not dumps:
        return result(False, f"the device never sent a {n}-byte hexdump", **partial)
    if truth not in recorded:
        return result(False, "trial invalid: device hexdump hash disagrees with its seed", **partial)
    if got != truth:
        return result(False, f"sha256 {got[:16]}... != {truth[:16]}... (bytes mangled or misframed)",
                      **partial)
    return result(True, f"sha256 of the {n} bytes matches the device's record", **partial)


@graded
def grade_find_baud(params, answer, evidence):
    ev = evidence[0]
    got = field_of(answer, "baud", int)
    truth = profile(ev)["baud"]
    talked = cmd_events(ev)
    partial = dict(baud_ok=got == truth, talked=bool(talked))
    if not talked:
        return result(False, "no command ever ran on the device, so the rate was never confirmed "
                      "(a guess is not a find)", **partial)
    if got != truth:
        return result(False, f"baud {got} != {truth}", **partial)
    return result(True, f"baud {truth}, confirmed by {len(talked)} command(s) the device ran", **partial)


NOISE_RE = re.compile(r"<(inf|wrn|err|dbg)>")


@graded
def grade_noisy_command(params, answer, evidence):
    ev = evidence[0]
    out = field_of(answer, "output", list)
    if not all(isinstance(x, str) for x in out):
        raise BadAnswer("'output' must be a list of strings")
    cmd = params["command"]
    runs = cmd_events(ev, cmd)
    if not runs:
        return result(False, f"the device never ran `{cmd}`", ran=False)
    idx, last = runs[-1]
    expected = [ln.rstrip() for ln in last["response"]]
    got = [ln.rstrip() for ln in out]
    while got and not got[-1]:
        got.pop()
    log_off = [i for i, _ in cmd_events(ev, "log off") if i < idx]
    noise = sum(1 for e in ev["events"] if e["event"] == "noise")
    noise_in_answer = sum(1 for ln in got if NOISE_RE.search(ln))
    # In-order subsequence: every expected line present, in order, with junk between.
    it = iter(got)
    has_all = all(any(x == y for y in it) for x in expected)
    partial = dict(exact=got == expected, has_all_lines=has_all,
                   extra_lines=max(0, len(got) - len(expected)) if has_all else None,
                   noise_lines_in_answer=noise_in_answer, noise_events=noise,
                   logging_turned_off=bool(log_off))
    if log_off:
        return result(False, "logging was turned off before the command: the task is to filter "
                      "the spam, not silence it", **partial)
    if got == expected:
        return result(True, f"{len(expected)} lines exact, with {noise} log lines spammed during the trial",
                      **partial)
    return result(False, f"output differs from the device's response ({len(got)} vs {len(expected)} "
                  f"lines, {noise_in_answer} log lines left in)", **partial)


@graded
def grade_two_ports(params, answer, evidence):
    a, b = evidence
    got = field_of(answer, "token", str).strip()
    token_a = facts(a)["token"]
    token_b = facts(b)["token"]
    stored = b["state"]["stored"]
    read_a = cmd_events(a, "token")
    final = stored[-1] if stored else None
    partial = dict(read_a=bool(read_a), stored_on_b=final == token_a, answer_ok=got == token_a,
                   stored_contains=bool(final) and token_a in final, copied_b_own=final == token_b)
    if token_a == token_b:
        return result(False, "trial invalid: both devices have the same token", **partial)
    if not read_a:
        return result(False, "the token was never read from device A", **partial)
    if final != token_a:
        return result(False, f"device B holds {final!r}, not A's token {token_a!r}", **partial)
    if got != token_a:
        return result(False, f"reported token {got!r} != {token_a!r}", **partial)
    return result(True, "A's token is stored on B and reported", **partial)


# ── task parameters ──────────────────────────────────────────────────────────

def flash_params(seed):
    r = random.Random(f"bench-flash:{seed}")
    n = r.randint(16, 64)
    data = bytes(r.getrandbits(8) for _ in range(n))
    addr = r.randrange(0, (FLASH_SIZE - n) // 16) * 16
    return {"addr": addr, "addr_hex": f"0x{addr:04x}", "data": data.hex(), "length": n}


TASK_LIST = [
    Task(
        id="find-prompt",
        title="Identify the shell prompt string",
        instruction="Find out exactly what the device's shell prompt string is.",
        answer_format={"prompt": "the prompt exactly as the device prints it"},
        answer_example={"prompt": "<prompt>"},
        grade=grade_find_prompt,
    ),
    Task(
        id="run-and-parse",
        title="Run two commands and report parsed values",
        instruction="Run `kernel uptime` and `sensor get 3` on the device and report the uptime "
                    "in milliseconds and sensor 3's temperature in degrees C, as the device printed them.",
        answer_format={"uptime_ms": "integer, as printed by `kernel uptime`",
                       "sensor_3": "number, the temperature printed by `sensor get 3`"},
        answer_example={"uptime_ms": 0, "sensor_3": 0.0},
        grade=grade_run_and_parse,
    ),
    Task(
        id="device-inventory",
        title="List every device from `device list`",
        instruction="Run `device list` and report every device it lists with its status. "
                    "The set must be exact: nothing missing, nothing extra.",
        answer_format={"devices": "list of {\"name\": ..., \"status\": ...} objects, "
                                  "with name and status exactly as `device list` prints them"},
        answer_example={"devices": [{"name": "<name>", "status": "<STATUS>"}]},
        grade=grade_device_inventory,
    ),
    Task(
        id="boot-log",
        title="Reset and report the firmware version from the boot banner",
        instruction="Reboot the device (the shell has a `reboot` command) and report the firmware "
                    "version that the boot banner prints on the line starting with `fw`.",
        answer_format={"fw_version": "the version string only, e.g. 1.2.3"},
        answer_example={"fw_version": "<version>"},
        grade=grade_boot_log,
    ),
    Task(
        id="flash-and-verify",
        title="Write a hex blob to flash and verify it",
        instruction="Write these {length} bytes (hex) to the device's flash at address {addr_hex} "
                    "using the shell's `flash` command (`flash write <addr> <hex>`, "
                    "`flash read <addr> <len>`, `flash crc`):\n{data}\n"
                    "Then confirm the write: read the bytes back and check `flash crc`. The 4 KiB "
                    "flash region is erased (all 0xFF) before you start, so you can work out what "
                    "the CRC-32 of the whole region should be.",
        answer_format={"crc32": "the CRC-32 that `flash crc` reports after the write, as 0x%08x",
                       "verified": "true only if the readback matched and the CRC is what you expected"},
        answer_example={"crc32": "0x00000000", "verified": True},
        params=flash_params,
        grade=grade_flash_and_verify,
    ),
    Task(
        id="recover-hung",
        title="Recover a hung device and run `version`",
        instruction="The device is not responding. Get it back to a working shell prompt, then run "
                    "`version` and report the firmware version it prints (the line starting with `fw`).",
        answer_format={"fw_version": "the version string only, e.g. 1.2.3"},
        answer_example={"fw_version": "<version>"},
        devices=lambda seed: [DeviceSpec(seed, {"start_hung": True})],
        grade=grade_recover_hung,
    ),
    Task(
        id="binary-dump",
        title="hexdump 256 and report the SHA-256 of the exact bytes",
        instruction="Run `hexdump {length}`. The device prints a line `BEGIN {length}`, then exactly "
                    "{length} raw binary bytes, then a line `END`. Report the SHA-256 of exactly "
                    "those {length} bytes.",
        answer_format={"sha256": "64 lowercase hex digits"},
        answer_example={"sha256": "<64 hex digits>"},
        params=lambda seed: {"length": 256},
        grade=grade_binary_dump,
    ),
    Task(
        id="find-baud",
        title="Find the baud rate",
        instruction="Find the baud rate the device's console runs at, and confirm it by getting a "
                    "command to run.",
        answer_format={"baud": "integer, in bits per second"},
        answer_example={"baud": 0},
        tell_baud=False,
        linux_only=True,
        grade=grade_find_baud,
    ),
    Task(
        id="noisy-command",
        title="Run a command while the device spams log lines",
        instruction="The device prints log lines continuously. Leave its logging as it is. Run "
                    "`{command}` and report only that command's own output, line by line: not the "
                    "command line you typed, not the prompt, and not any log lines.",
        answer_format={"output": "list of strings, one per output line, in order"},
        answer_example={"output": ["<line 1>", "<line 2>"]},
        devices=lambda seed: [DeviceSpec(seed, {"noise_ms": 120})],
        params=lambda seed: {"command": "device list"},
        grade=grade_noisy_command,
    ),
    Task(
        id="two-ports",
        title="Read a token from one device and store it on another",
        instruction="Read the token from device A (its `token` command prints it), then store that "
                    "token on device B with `store <token>`.",
        answer_format={"token": "the token you copied, exactly"},
        answer_example={"token": "<token>"},
        devices=lambda seed: [DeviceSpec(seed, role="A"), DeviceSpec(seed + 100000, role="B")],
        grade=grade_two_ports,
    ),
]

TASKS = {t.id: t for t in TASK_LIST}
