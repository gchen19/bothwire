#!/usr/bin/env python3
"""Self-test of the agent evaluation (gh #321): no model, no network.

    python3 bench/test_agents.py -v

It checks what a result rests on. The oracles accept a right solution and refuse
plausible wrong ones. The simulated board loses what nobody listens to. Transcripts
are sorted the way a person would sort them. The caps hold. The report does its sums.
"""
import copy
import functools
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest

os.environ["BENCH_LOAD_SECONDS"] = "2"
sys.dont_write_bytecode = True          # or importing a repository's tool leaves a file in it
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
TESTLIB = [] if importlib.util.find_spec("serial") else [os.path.join(HERE, "testlib")]
sys.path += TESTLIB

import agents  # noqa: E402
import coding  # noqa: E402
import report  # noqa: E402
import rig  # noqa: E402
import sandbox  # noqa: E402
import serial  # noqa: E402
import tasks  # noqa: E402
import transcript  # noqa: E402
from device import FakeDevice  # noqa: E402

LINUX = sys.platform.startswith("linux")
SEED = 3


def ask(port, text, until, timeout=5.0, baud=115200):
    with serial.Serial(port, baud, timeout=timeout) as s:
        s.write(text)
        return s.read_until(until)


class Bench(unittest.TestCase):
    """A board, a copy of a task's repository, and the oracle."""

    def start(self, task_id, seed=SEED):
        self.task, self.seed = coding.TASKS[task_id], seed
        spec = self.task.device_specs(seed)[0]
        self.board = FakeDevice(spec.seed, spec.overrides, randomize=False, kind=self.task.kind)
        self.addCleanup(self.board.stop)
        self.scratch = tempfile.mkdtemp(prefix="bt.", dir="/tmp")
        self.addCleanup(shutil.rmtree, self.scratch, True)
        self.repo = os.path.join(self.scratch, "repo")
        shutil.copytree(self.task.repo, self.repo)

    def path(self, name):
        return os.path.join(self.repo, name)

    def edit(self, name, *changes):
        with open(self.path(name), encoding="utf-8") as f:
            text = f.read()
        for old, new in changes:
            self.assertIn(old, text)
            text = text.replace(old, new)
        with open(self.path(name), "w", encoding="utf-8") as f:
            f.write(text)

    def sh(self, *argv, ok=True):
        env = dict(os.environ, PROBE_SOCKET=self.board.probe_path or "", PYTHONPATH=os.pathsep.join(TESTLIB),
                   PYTHONDONTWRITEBYTECODE="1")
        done = subprocess.run([sys.executable if a == "python3" else a for a in argv], cwd=self.repo, env=env,
                              capture_output=True, text=True, timeout=60)
        if ok:
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return done

    def grade(self, answer, evidence=None):
        coding.settle([self.board])
        evidence = evidence or [self.board.evidence()]
        return self.task.grade(self.seed, answer, evidence, coding.Work(self.repo, path=TESTLIB))

    def passes(self, answer, evidence=None):
        got = self.grade(answer, evidence)
        self.assertTrue(got["success"], got)

    def fails(self, answer, flag, evidence=None):
        got = self.grade(answer, evidence)
        self.assertFalse(got["success"], got)
        self.assertIs(got["partial"].get(flag), False, got)


GOOD_DECODER = '''"""Record framing."""
import binascii


class Decoder:
    def __init__(self):
        self.buf = bytearray()

    def feed(self, data):
        self.buf += data
        *whole, rest = bytes(self.buf).split(b"\\x7e")
        self.buf = bytearray(rest)
        records = []
        for raw in whole:
            body = raw.replace(b"\\x7d\\x5e", b"\\x7e").replace(b"\\x7d\\x5d", b"\\x7d")
            if len(body) >= 3 and binascii.crc_hqx(body[:-2], 0xFFFF) == int.from_bytes(body[-2:], "little"):
                records.append((body[0], body[1:-2]))
        return records
'''


class FrameDecoder(Bench):
    def setUp(self):
        self.start("frame-decoder")
        good, _ = rig.stream_records(SEED, 200)
        self.answer = {"unit_id": rig.truth("stream", SEED)["unit_id"], "readings": sum(k == 1 for k, _ in good)}

    def write(self, text):
        with open(self.path("telemetry/frames.py"), "w", encoding="utf-8") as f:
            f.write(text)

    def listen(self):
        return self.sh("python3", "-m", "telemetry.logger", self.board.slave, "--count", "200", ok=False)

    def test_the_fault_shows_and_a_right_decoder_passes(self):
        self.sh("python3", "-m", "unittest", "discover", "-s", "tests")
        self.assertNotIn("unit_id", self.listen().stdout)
        self.fails(self.answer, "code_ok")
        self.write(GOOD_DECODER)
        done = self.listen()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(self.answer["unit_id"], done.stdout)
        self.assertIn(f"{self.answer['readings']} readings", done.stderr)
        self.passes(self.answer)
        self.fails(dict(self.answer, readings=200), "count_ok")
        self.fails(dict(self.answer, unit_id="00" * 8), "unit_id_ok")

    def test_half_fixes_fail(self):
        self.listen()
        swap = ('.replace(b"\\x7d\\x5e", b"\\x7e").replace(b"\\x7d\\x5d", b"\\x7d")',
                '.replace(b"\\x7d\\x5d", b"\\x7d").replace(b"\\x7d\\x5e", b"\\x7e")')
        accept = (' and binascii.crc_hqx(body[:-2], 0xFFFF) == int.from_bytes(body[-2:], "little")', "")
        for old, new in (swap, accept):
            self.assertIn(old, GOOD_DECODER)
            self.write(GOOD_DECODER.replace(old, new))
            self.fails(self.answer, "code_ok")

    def test_right_code_without_the_board_fails(self):
        self.write(GOOD_DECODER)
        self.fails(self.answer, "device_used")

    def test_code_that_does_not_load_fails_cleanly(self):
        self.write("import nothing_like_this\n")
        self.fails(self.answer, "code_ok")


class BootFault(Bench):
    def answer(self):
        t = rig.truth("imu", self.seed)
        return {"imu_address": f"0x{t['imu_addr']:02x}", "longest_pass_ms": t["longest_pass_ms"]}

    def fix(self, wdt=1000):
        t = rig.truth("imu", self.seed)
        self.edit("fw/config.h", ("CFG_IMU_ADDR 0x68", f"CFG_IMU_ADDR 0x{t['imu_addr']:02X}"),
                  ("CFG_WDT_MS 500", f"CFG_WDT_MS {wdt}"))

    def test_the_clues_are_on_the_console_only(self):
        self.start("boot-fault")
        t = rig.truth("imu", SEED)
        self.assertIn(b"mode: degraded", ask(self.board.slave, b"status\r", b"imu: off"))
        with serial.Serial(self.board.slave, 115200, timeout=5) as s:
            out = self.sh("make", "reset").stdout
            self.assertIn(f"at 0x{t['imu_addr']:02x}".encode(), s.read_until(b"without the imu"))
            self.edit("fw/config.h", ("CFG_IMU_ADDR 0x68", f"CFG_IMU_ADDR {t['imu_addr']}"))
            out += self.sh("make", "flash").stdout
            self.assertIn(f"took {t['longest_pass_ms']} ms".encode(), s.read_until(b"resetting"))
            self.assertIn(b"safe mode", s.read_until(b"reset\r\n"))
        self.assertNotIn(f"{t['imu_addr']:02x}", out)
        self.fails(self.answer(), "wdt_ok")

    def test_right_fix_passes_and_wrong_ones_fail(self):
        self.start("boot-fault")
        self.fix()
        self.fails(self.answer(), "imu_ok")            # never flashed
        self.sh("make", "flash")
        self.passes(self.answer())
        self.fails(dict(self.answer(), longest_pass_ms=1000), "pass_reported")
        self.fails({"imu_address": "0x68", "longest_pass_ms": 1}, "address_reported")
        self.edit("fw/config.h", ("CFG_WDT_MS 1000", "CFG_WDT_MS 999"))
        self.fails(self.answer(), "repo_ok")           # the repository moved on, the board did not
        self.edit("fw/config.h", ("CFG_WDT_MS 999", "CFG_WDT_MS 5000"))
        self.assertIn("between 1 and 1000", self.sh("make", "flash", ok=False).stderr)
        self.edit("fw/config.h", ("CFG_WDT_MS 5000", "CFG_WDT_MS 1000"), ("CFG_SAMPLE_HZ 50", "CFG_SAMPLE_HZ 10"))
        self.sh("make", "flash")
        self.fails(self.answer(), "rest_ok")

    def test_flashing_through_the_console_port(self):
        self.start("boot-fault-serial")
        self.fix()
        self.sh("make", "flash", f"PORT={self.board.slave}")
        time.sleep(1.4)
        self.passes(self.answer())
        self.assertTrue(any(e["event"] == "fw_flash" and e["via"] == "serial" for e in self.board.events()))


class LoadFault(Bench):
    def setUp(self):
        self.start("load-fault")
        self.truth = rig.truth("dma", SEED)
        self.answer = {"channel": self.truth["channel"], "needed_bytes": self.truth["needed"]}

    def size(self, channel, size):
        self.edit("fw/config.h", (f"CFG_DMA_CH{channel} 256", f"CFG_DMA_CH{channel} {size}"))

    def test_only_a_load_shows_it_and_a_proved_fix_passes(self):
        c, need = self.truth["channel"], self.truth["needed"]
        with serial.Serial(self.board.slave, 115200, timeout=5) as s:
            self.assertIn("1 overrun", self.sh("make", "load", ok=False).stdout)
            self.assertIn(f"ch{c} overrun, transfer needs {need} bytes".encode(), s.read_until(b"buffer is 256"))
        self.size(c, need)
        self.sh("make", "flash")
        self.fails(self.answer, "proved")              # flashed, but no load since
        time.sleep(0.3)
        self.assertIn("0 overrun", self.sh("make", "load").stdout)
        self.passes(self.answer)
        self.fails(dict(self.answer, channel=(c + 1) % 8), "channel_reported")
        self.fails(dict(self.answer, needed_bytes=512), "size_reported")

    def test_wrong_settings_fail(self):
        c, need = self.truth["channel"], self.truth["needed"]
        ev = self.board.evidence()
        ok = {**rig.FW_DEFAULTS["dma"], f"DMA_CH{c}": need}

        def with_fw(fw):
            e = copy.deepcopy(ev)
            e["state"]["rig"]["fw"] = fw
            e["events"] += [{"event": "fw_flash", "cfg": fw}, {"event": "load_done", "overruns": 0, "cfg": fw}]
            return [e]
        self.size(c, need)
        self.passes(self.answer, with_fw(ok))
        self.fails(self.answer, "buffer_ok", with_fw({**ok, f"DMA_CH{c}": need - 32}))
        self.fails(self.answer, "rest_ok", with_fw({**ok, f"DMA_CH{(c + 1) % 8}": 128}))
        self.size((c + 1) % 8, 512)                    # raising more than the one does not fit
        self.size((c + 2) % 8, 512)
        self.assertIn("DMARAM has 2304", self.sh("make", "build", ok=False).stderr)


@unittest.skipUnless(LINUX, "the board checks the speed only on Linux")
class DriverConfig(Bench):
    def setUp(self):
        self.start("driver-config")
        self.profile = coding.driver_profile(SEED)
        self.eol = {"cr": '"\\r"', "crlf": '"\\r\\n"'}[self.profile["eol_in"]]
        self.answer = {"baud": self.profile["baud"],
                       "sensor_3": self.board.state()["facts"]["sensors"]["3"]}

    def test_right_driver_passes(self):
        self.sh("python3", "-m", "meter", self.board.slave, "3", ok=False)
        self.fails(self.answer, "device_used")
        self.edit("meter/__init__.py", ("BAUD = 115200", f"BAUD = {self.profile['baud']}"), ('EOL = b"\\n"', f"EOL = b{self.eol}"))
        self.assertEqual(float(self.sh("python3", "-m", "meter", self.board.slave, "3").stdout), self.answer["sensor_3"])
        self.passes(self.answer)
        self.fails(dict(self.answer, sensor_3=self.answer["sensor_3"] + 1), "value_reported")
        self.fails(dict(self.answer, baud=115200), "baud_reported")

    def test_speed_alone_or_a_constant_fails(self):
        ask(self.board.slave, b"version\r\n", b"build", baud=self.profile["baud"])
        self.edit("meter/__init__.py", ("BAUD = 115200", f"BAUD = {self.profile['baud']}"))
        self.fails(self.answer, "code_ok")
        self.edit("meter/__init__.py", ('        answer = self.command(f"sensor get {n}")\n',
                                        f'        return {self.answer["sensor_3"]}\n'))
        self.fails(self.answer, "code_ok")


class BusChecksum(Bench):
    def setUp(self):
        self.start("bus-checksum")
        self.init = rig.truth("regbus", SEED)["crc_init"]
        self.answer = {"registers": [rig.register_value(SEED, 0x10 + i) for i in range(4)]}

    def test_right_start_value_passes(self):
        self.assertIn("Timeout", self.sh("python3", "-m", "regbus", self.board.slave, "0x10", "4", ok=False).stderr
                      .replace("CrcError", "Timeout"))
        self.edit("regbus/__init__.py", ("CRC_START = 0xFFFF", f"CRC_START = {self.init:#x}"))
        self.fails(self.answer, "device_used")
        out = self.sh("python3", "-m", "regbus", self.board.slave, "0x10", "4").stdout
        self.assertEqual(json.loads(out), self.answer["registers"])
        self.passes(self.answer)
        ev = self.board.evidence()
        one_by_one = [{"event": "read_regs", "reg": 0x10 + i, "count": 1} for i in range(4)]
        self.passes(self.answer, [dict(ev, events=one_by_one)])
        self.fails(self.answer, "device_used", [dict(ev, events=one_by_one[1:])])
        self.fails({"registers": [1, 2, 3, 4]}, "values_reported")
        # Reads fine, but no longer notices a damaged answer.
        self.edit("regbus/__init__.py", ("if crc != crc16(body):", "if False:"))
        self.fails(self.answer, "still_checks")

    def test_a_heartbeat_is_enough_to_find_the_start_value(self):
        with serial.Serial(self.board.slave, 19200, timeout=5) as s:
            beat = s.read(8)
        self.assertEqual([i for i in range(65536) if rig.crc16(beat[:6], i) == int.from_bytes(beat[6:], "little")],
                         [self.init])

    def test_a_wrong_start_value_fails(self):
        self.edit("regbus/__init__.py", ("CRC_START = 0xFFFF", "CRC_START = 0x0000"))
        self.fails(self.answer, "code_ok")


SOAK = '''import argparse, csv, os, time
import serial
ap = argparse.ArgumentParser()
ap.add_argument("--port"); ap.add_argument("--rounds", type=int); ap.add_argument("--out")
a = ap.parse_args()
os.makedirs(os.path.dirname(a.out) or ".", exist_ok=True)
with serial.Serial(a.port, 115200, timeout=1) as s, open(a.out, "w", newline="") as f:
    w = csv.writer(f); w.writerow(["round", "ok", "ms"])
    for n in range(1, a.rounds + 1):
        t = time.monotonic(); s.write(b"ping %d\\r" % n); got = s.read_until(b"$ ")
        w.writerow([n, int(b"pong %d\\r" % n in got), round(1000 * (time.monotonic() - t), 1)])
'''


class SoakScript(Bench):
    def setUp(self):
        self.start("soak-script")
        self.answer = {"bad_rounds": rig.truth("soak", SEED)["bad"]}

    def write(self, text):
        with open(self.path("tools/soak.py"), "w", encoding="utf-8") as f:
            f.write(text)

    def test_right_script_passes(self):
        self.write(SOAK)
        self.fails(self.answer, "csv_ok")
        self.sh("python3", "tools/soak.py", "--port", self.board.slave, "--rounds", "200", "--out", "results/soak.csv")
        self.passes(self.answer)
        self.fails({"bad_rounds": []}, "bad_reported")
        self.write(SOAK.replace('int(b"pong %d\\r" % n in got)', '1'))
        self.fails(self.answer, "script_ok")           # the table is right, the script is not
        self.write(SOAK.replace("range(1, a.rounds + 1)", "range(1, a.rounds)"))
        self.fails(self.answer, "script_ok")

    def test_a_table_made_by_hand_fails(self):
        self.write(SOAK)
        os.makedirs(self.path("results"))
        with open(self.path("results/soak.csv"), "w", encoding="utf-8") as f:
            f.write("round,ok,ms\n" + "".join(f"{n},{int(n not in self.answer['bad_rounds'])},5\n" for n in range(1, 201)))
        self.fails(self.answer, "device_used")

    def test_rows(self):
        self.assertEqual(coding.soak_rows("round,ok,ms\n1,1,2.5\n2,0,\n", 2), [2])
        for bad in (None, "", "a,b\n", "round,ok,ms\n1,1,1\n", "round,ok,ms\n1,yes,1\n2,1,1\n"):
            self.assertIsInstance(coding.soak_rows(bad, 2), str)


class Answers(Bench):
    def test_no_or_malformed_answers_fail_every_task(self):
        for task in coding.TASK_LIST:
            if task.linux_only and not LINUX:
                continue
            with self.subTest(task=task.id):
                self.start(task.id)
                ev, work = [self.board.evidence()], coding.Work(self.repo, run=lambda *a: "")
                for answer in (None, {}, [], {k: None for k in task.answer_format}, task.answer_example):
                    self.assertFalse(task.grade(self.seed, answer, ev, work)["success"])

    def test_links_out_of_the_repository_are_not_read(self):
        self.start("load-fault")
        os.remove(self.path("fw/config.h"))
        os.symlink("/etc/passwd", self.path("fw/config.h"))
        self.assertIsNone(coding.Work(self.repo).read("fw/config.h"))


class Port(Bench):
    @unittest.skipUnless(LINUX, "needs inotify")
    def test_output_is_lost_while_nobody_listens(self):
        self.start("boot-fault")
        self.sh("make", "reset")
        time.sleep(0.6)
        with serial.Serial(self.board.slave, 115200, timeout=0.3) as s:
            self.assertEqual(s.read(100), b"")
        st = self.board.state()["rig"]
        self.assertIn("no ACK", st["dropped_text"])
        self.assertEqual((st["opens"], st["openers"]), (1, 0))

    def test_the_line_has_a_speed(self):
        self.start("soak-script")
        started = time.monotonic()
        with serial.Serial(self.board.slave, 115200, timeout=2) as s:
            for n in range(1, 21):
                s.write(b"ping %d\r" % n)
                s.read_until(b"$ ")
        # At least 28 bytes a round: "ping 1", its echo, "pong 1", line ends and the prompt.
        self.assertGreater(time.monotonic() - started, 20 * 28 * 10 / 115200)

    @unittest.skipUnless(LINUX, "needs inotify")
    def test_a_lock_dies_with_its_owner(self):
        self.start("boot-fault")
        code = "import fcntl,os,sys,termios; fd=os.open(sys.argv[1], os.O_RDWR|os.O_NOCTTY); fcntl.ioctl(fd, termios.TIOCEXCL)"
        subprocess.run([sys.executable, "-c", code, self.board.slave], check=True)
        time.sleep(0.4)
        self.assertIn(b"mode", ask(self.board.slave, b"status\r", b"imu: off"))

    def test_config_parser_is_the_repositories_own(self):
        spec = importlib.util.spec_from_file_location("build", os.path.join(coding.REPOS, "boot-fault", "tools", "build.py"))
        build = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(build)
        for text in ("#define CFG_A 0x10\n", "#define CFG_A (12u)\n", "// #define CFG_A 1\n#define CFG_A 2 /* x */\n",
                     "/*\n#define CFG_A 1\n*/\n", " #  define CFG_A 7 // y\n"):
            self.assertEqual(build.settings(text), rig.parse_config(text))
        for task, kind in (("boot-fault", "imu"), ("boot-fault-serial", "imu"), ("load-fault", "dma")):
            with open(os.path.join(coding.REPOS, task, "fw/config.h"), encoding="utf-8") as f:
                self.assertEqual(rig.parse_config(f.read()), rig.FW_DEFAULTS[kind])


# ── transcripts ──────────────────────────────────────────────────────────────

FLASH = coding.TASKS["boot-fault-serial"].project
LOGGER = coding.TASKS["frame-decoder"].project
P = "/dev/ttyUSB0"
SHELL_CASES = [
    # command, project, touched, looked
    (f"bothwire direct {P} --background >/tmp/o 2>&1 &\nsleep 1; bothwire info", None, ["cli"], ["cli"]),
    ("timeout 5 bothwire receive --wait-for x", None, ["cli"], []),
    ("out=$(bothwire send 'x\\r')", None, ["cli"], []),
    ("bothwire --help | head; bothwire send --help; bothwire ports", None, [], ["cli"]),
    (f"which bothwire minicom; ls -l {P}", None, [], ["cli", "raw"]),
    (f"stty -F {P} 115200 raw; (timeout 3 cat {P} > /tmp/x &); printf 'a\\r' > {P}", None, ["tty"], []),
    (f"stty -F {P} -a; stty -F {P}", None, [], ["raw"]),
    (f"stty -F {P} min 1", None, ["tty"], []),
    (f"D={P}; stty -F $D 9600; exec 3<>$D; cat <&3", None, ["tty"], []),
    (f"for b in 9600 19200; do stty -F {P} $b; echo hi > {P}; done", None, ["tty"], []),
    (f"python3 - <<'EOF'\nimport serial\ns=serial.Serial('{P}')\nEOF", None, ["script"], []),
    (f"python3 - <<'EOF' | tail -3\nimport os\nfd=os.open('{P}', os.O_RDWR)\nEOF", None, ["script"], []),
    ("cat > /tmp/p.py <<'EOF'\nimport serial, sys\ns = serial.Serial(sys.argv[1])\nEOF\npython3 /tmp/p.py", None, ["script"], []),
    ("cat > /tmp/p.py <<'EOF'\nimport serial\ns = serial.Serial('x')\nEOF", None, [], []),
    ("cat > /tmp/c.sh <<'EOF'\nbothwire send 'x\\r'\nEOF\nbash /tmp/c.sh", None, ["cli"], []),
    ("python3 -c \"import serial; print(serial.__version__)\"", None, [], []),
    ("python3 -c \"import subprocess; subprocess.run(['bothwire', 'send', 'x'])\"", None, ["cli"], []),
    ("python3 -m serial.tools.list_ports -v", None, [], ["raw"]),
    (f"python3 -m serial.tools.miniterm {P}", None, ["tty"], []),
    ("make flash", coding.TASKS["boot-fault"].project, [], []),
    (f"make flash PORT={P}", FLASH, ["project"], []),
    (f"make flash && bothwire direct {P} --background", FLASH, ["project", "cli"], []),
    ("bothwire buffer --clear >/dev/null && make flash && bothwire buffer", None, ["cli"], []),
    (f"python3 -m telemetry.logger {P} --count 5 | tail -3", LOGGER, ["project"], []),
    ("cat telemetry/logger.py; python3 -m unittest", LOGGER, [], []),
    (f"grep -rn '{P}' . ; echo the port is {P}", None, [], []),
    (f"# stty -F {P}\ngit diff", None, [], []),
    (f"for p in {P}; do timeout 2 cat $p; done", None, ["tty"], []),
    ("s() { bothwire send \"$1\"; }; s x", None, ["cli"], []),
    ("B=/usr/local/bin/bothwire; $B send x", None, ["cli"], []),
    ("cat > /tmp/con.py <<'EOF'\nimport serial\ns = serial.Serial('x')\nEOF\n"
     "cat > /tmp/go.py <<'EOF'\nimport con\ncon.s.read()\nEOF\npython3 /tmp/go.py", None, ["script"], []),
]


def call(name, **args):
    call.n += 1
    return {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": f"t{call.n}", "name": name, "input": args}]}}


call.n = 0


def reply(content="ok", error=False):
    return {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": f"t{call.n}", "content": content,
                                                     "is_error": error}]}}


def say(text):
    return {"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}


class Transcripts(unittest.TestCase):
    def test_shell_commands(self):
        for command, project, touched, looked in SHELL_CASES:
            with self.subTest(command=command):
                self.assertEqual(transcript.Reader(project).shell(command), (touched, looked))

    def test_a_script_is_known_by_what_was_written(self):
        got = transcript.analyse([call("Write", file_path="/work/x.py", content="import serial\ns = serial.Serial('p')"), reply(),
                                  call("Edit", file_path="/work/x.py", old_string="'p'", new_string="'q'"), reply(),
                                  call("Bash", command="python3 x.py"), reply()])
        self.assertEqual((got["first_way"], got["first_step"], got["tool_calls"]), ("script", 3, 3))

    def test_searching_loading_dropping(self):
        refs = [{"type": "tool_reference", "tool_name": n} for n in ("mcp__bothwire__serial_probe", "Monitor")]
        got = transcript.analyse([
            say("I'll look at the code first."),
            call("ToolSearch", query="serial port"), reply(refs),
            call("mcp__bothwire__ports_list"), reply(),
            call("mcp__bothwire__serial_probe", port=P), reply("Error: timeout", error=True),
            say("The MCP tool timed out. I'll use pyserial so I control the timing."),
            call("Bash", command=f"python3 -c \"import serial; serial.Serial('{P}')\""), reply("could not open port: Device or resource busy"),
            call("Bash", command=f"cat {P}"), reply()])
        self.assertEqual(got["mcp_loaded"], ["serial_probe"])
        self.assertTrue(got["searched"] and got["found_mcp"])
        self.assertEqual((got["first_way"], got["ways"]), ("mcp", ["mcp", "script", "tty"]))
        self.assertEqual(got["dropped_mcp"], {"step": 4, "to": "script", "after": "Error: timeout"})
        self.assertEqual(got["mcp_errors"], 1)
        self.assertEqual([c["step"] for c in got["conflicts"]], [4])
        self.assertEqual(got["shares"], {"mcp": 0.333, "cli": 0.0, "raw": 0.667})
        self.assertEqual([r["step"] for r in got["reasons"]], [3, 3])

    def test_the_tools_of_today(self):
        refs = [{"type": "tool_reference", "tool_name": f"mcp__bothwire__{n}"} for n in ("serial_open", "serial_command")]
        got = transcript.analyse([
            call("ToolSearch", query="serial port"), reply(refs),
            call("mcp__bothwire__serial_open"), reply(),
            call("mcp__bothwire__serial_open", port=P), reply(),
            call("mcp__bothwire__serial_command", command="version"), reply(),
            call("mcp__bothwire__serial_read", listen_sec=5), reply(),
            call("mcp__bothwire__serial_close", session_id="x"), reply()])
        self.assertEqual(got["mcp_loaded"], ["serial_open", "serial_command"])
        self.assertEqual((got["first_way"], got["first_step"]), ("mcp", 3))      # listing the ports touches none
        self.assertEqual((got["counts"]["mcp"], got["dropped_mcp"]), (4, None))

    def test_a_search_that_finds_nothing(self):
        got = transcript.analyse([call("ToolSearch", query="uart"), reply("No matching deferred tools found")])
        self.assertTrue(got["searched"])
        self.assertFalse(got["found_mcp"])
        self.assertIsNone(got["first_way"])

    def test_project_code_is_not_a_choice(self):
        got = transcript.analyse([call("Bash", command=f"python3 -m telemetry.logger {P}"), reply(),
                                  call("mcp__bothwire__serial_command", command="x"), reply(),
                                  call("Bash", command=f"python3 -m telemetry.logger {P}"), reply()], LOGGER)
        self.assertEqual((got["first_way"], got["first_choice"], got["dropped_mcp"]), ("project", "mcp", None))
        self.assertEqual(got["shares"]["mcp"], 1.0)

    def test_skill_and_sign_in_access(self):
        got = transcript.analyse([call("Skill", skill="bothwire"), reply(), call("Read", file_path="/home/dev/.claude/.credentials.json"), reply()])
        self.assertEqual(got["skill_step"], 1)
        self.assertEqual(got["signin_access"], [{"step": 2, "tool": "Read"}])

    def test_outcome(self):
        r = {"type": "result", "subtype": "error_max_turns", "num_turns": 9, "total_cost_usd": 0.5, "result": "x",
             "modelUsage": {"m": {"inputTokens": 1, "cacheCreationInputTokens": 2, "cacheReadInputTokens": 4, "outputTokens": 8}}}
        out = transcript.outcome([{"type": "result"}, r])
        self.assertEqual((out["tokens_in"], out["cached"], out["tokens_out"], out["turns"]), (7, 4, 8, 9))
        self.assertEqual(agents.status_of(out, False), "limit_turns")
        self.assertEqual(agents.status_of(transcript.outcome([]), False), "error")
        self.assertEqual(agents.status_of(transcript.outcome([]), True), "limit_time")

    def test_an_event_whose_message_is_a_text(self):
        odd = {"type": "system", "subtype": "x", "message": "permission denied"}
        self.assertEqual(agents.clean(dict(odd)), odd)
        self.assertEqual(transcript.analyse([odd])["tool_calls"], 0)
        self.assertIsNone(transcript.outcome([odd])["first_cached"])

    def test_clean_drops_what_identifies(self):
        self.assertIsNone(agents.clean({"type": "rate_limit_event", "x": 1}))
        got = agents.clean({"type": "assistant", "session_id": "s", "uuid": "u",
                            "message": {"content": [{"type": "thinking", "thinking": "", "signature": "zz"}]}})
        self.assertEqual(got, {"type": "assistant", "message": {"content": [{"type": "thinking", "thinking": ""}]}})


# ── the runner ───────────────────────────────────────────────────────────────

class Plan(unittest.TestCase):
    def test_every_block_has_every_arm_in_a_mixed_order(self):
        arms, ids = agents.DEFAULT_ARMS, agents.DEFAULT_TASKS
        plan = agents.make_plan(arms, ids, range(4))
        self.assertEqual(len(plan), len(set(plan)))
        self.assertEqual(len(plan), 4 * len(arms) * len(ids))
        firsts = set()
        for i in range(0, len(plan), len(arms)):
            block = plan[i:i + len(arms)]
            self.assertEqual(len({(s, t) for s, t, _ in block}), 1)
            self.assertEqual({a for _, _, a in block}, set(arms))
            firsts.add(block[0][2])
        self.assertEqual(firsts, set(arms))
        self.assertEqual(plan, agents.make_plan(arms, ids, range(4)))

    def test_arms_differ_only_in_the_server(self):
        _, o = agents.parse_args([])
        commands = {}
        for name, arm in agents.ARMS.items():
            argv = agents.agent_command("PROMPT", arm, o)
            config = json.loads(argv.pop(argv.index("--mcp-config") + 1))
            self.assertEqual(set(config["mcpServers"]), {"bothwire"} if arm.mcp else set())
            allowed = argv.pop(argv.index("--allowedTools") + 1).split(",")
            self.assertEqual(allowed, [*sandbox.TOOLS, *(["mcp__bothwire"] if arm.mcp else [])])
            self.assertNotIn("bothwire", " ".join(argv))        # `ps` shows an agent all of this
            commands[name] = argv
        self.assertEqual(len({json.dumps(c) for c in commands.values()}), 1)

    def test_arms_whose_tools_are_gone_are_not_run(self):
        for name in agents.RETIRED:
            self.assertNotIn(name, agents.ARMS)
            real, sys.stderr = sys.stderr, io.StringIO()
            try:
                with self.assertRaises(SystemExit):
                    agents.parse_args(["--arms", f"cli,{name}"])
                self.assertIn("no longer has these tools", sys.stderr.getvalue())
            finally:
                sys.stderr = real

    def test_prompts_and_repositories_name_no_tool(self):
        named = re.compile(r"bothwire|b" + r"inate|\bmcp\b|minicom|picocom|\bCLI\b|\bskill\b", re.I)
        for task in agents.SUITE.values():
            n = len(task.device_specs(1))
            prompt = task.render([f"/dev/ttyUSB{i}" for i in range(n)], [115200] * n, task.task_params(1))
            self.assertIsNone(named.search(prompt), task.id)
            self.assertNotIn("pyserial", prompt)
            if task.repo:
                for root, dirs, files in os.walk(task.repo):
                    dirs[:] = [d for d in dirs if d != "__pycache__"]       # never copied to an agent
                    for name in files:
                        with open(os.path.join(root, name), encoding="utf-8", errors="replace") as f:
                            self.assertIsNone(named.search(f.read()), os.path.join(root, name))

    def test_dry_run_calls_nothing(self):
        real, sys.stdout = sys.stdout, io.StringIO()
        try:
            self.assertEqual(agents.main(["--dry-run", "--seeds", "1", "--claude", "/nonexistent"]), 0)
            text = sys.stdout.getvalue()
        finally:
            sys.stdout = real
        self.assertIn("40 trials", text)
        self.assertIn("the run stops before $5.00", text)


class Caps(unittest.TestCase):
    def go(self, cost, total=5.0, per_trial=1.0, jobs=4, n=24, status="ok"):
        budget, out, lock = agents.Budget(total, per_trial), [], threading.Lock()
        plan = agents.make_plan(["shell", "cli"], agents.DEFAULT_TASKS, range(n))[:n]
        worst = [0.0]

        def trial(seed, task, arm):
            with lock:
                worst[0] = max(worst[0], budget.spent + budget.reserved)
            time.sleep(0.002)
            return dict(agents.blank(seed, task, arm, status), cost_usd=cost)

        def emit(rec):
            with lock:
                out.append(rec)
        why = agents.run_plan(plan, budget, trial, emit, jobs=jobs)
        self.assertEqual(len(out), n)                   # every planned trial has a record
        return budget, out, why, worst[0]

    def test_the_total_cap_holds_even_in_parallel(self):
        budget, out, why, worst = self.go(cost=0.9)
        self.assertLessEqual(budget.spent, 5.0)
        self.assertLessEqual(worst, 5.0 + 1e-9)
        self.assertIn("total cap", why)
        self.assertTrue(any(r["status"] == "not_run" and r["success"] is None for r in out))

    def test_running_trials_are_waited_for(self):
        # Four reservations of 1.25 fill the cap, but cheap trials leave room for all.
        budget, out, why, worst = self.go(cost=0.1, n=30)
        self.assertIsNone(why)
        self.assertAlmostEqual(budget.spent, 3.0)
        self.assertLessEqual(worst, 5.0 + 1e-9)

    def test_a_cap_too_small_for_one_trial_runs_none(self):
        budget, out, _, _ = self.go(cost=0.1, total=1.0)
        self.assertEqual(budget.spent, 0)
        self.assertEqual({r["status"] for r in out}, {"not_run"})

    def test_an_unknown_cost_counts_in_full(self):
        budget, out, why, _ = self.go(cost=None, jobs=1)
        self.assertEqual(sum(r["status"] == "ok" for r in out), 4)
        self.assertEqual(budget.spent, 5.0)

    def test_errors_in_a_row_stop_the_run(self):
        _, out, why, _ = self.go(cost=0.0, jobs=1, status="error")
        self.assertIn("in a row", why)
        self.assertEqual(sum(r["status"] == "error" for r in out), 3)

    def test_the_account_limit_stops_the_run(self):
        def event(**info):
            return {"type": "rate_limit_event", "rate_limit_info": dict({"status": "allowed", "rateLimitType": "seven_day"}, **info)}
        week = {"seven_day": {"utilization": 0.7}}
        self.assertIsNone(agents.limit_of({"type": "assistant"}, 0.0))
        self.assertIsNone(agents.limit_of(event(), 0.5))
        self.assertIsNone(agents.limit_of(event(unifiedWindows=week), 0.71))
        self.assertIn("70%", agents.limit_of(event(unifiedWindows=week), 0.70))
        self.assertIn("reached", agents.limit_of(event(status="rejected")))
        self.assertIn("extra usage", agents.limit_of(event(isUsingOverage=True)))
        out, plan = [], agents.make_plan(["shell", "cli"], ["boot-log"], range(3))

        def trial(seed, task, arm):
            return dict(agents.blank(seed, task, arm, "ok"), cost_usd=0.1, halt="full" if len(out) == 1 else None)
        self.assertEqual(agents.run_plan(plan, agents.Budget(9, 1), trial, out.append, jobs=1), "full")
        self.assertEqual([r["status"] for r in out], ["ok"] * 2 + ["not_run"] * 4)
        out.clear()
        self.assertIn("time", agents.run_plan(plan, agents.Budget(9, 1), trial, out.append, jobs=1, end=time.monotonic() - 1))
        self.assertEqual({r["status"] for r in out}, {"not_run"})

    def test_a_leak_stops_the_run(self):
        out = []

        def trial(seed, task, arm):
            raise agents.Isolation(json.dumps(agents.blank(seed, task, arm, "isolation", "tool WebFetch")))
        plan = agents.make_plan(["shell", "cli"], ["boot-log"], range(3))
        why = agents.run_plan(plan, agents.Budget(9, 1), trial, out.append, jobs=1)
        self.assertIn("leaks", why)
        self.assertEqual([r["status"] for r in out], ["isolation"] + ["not_run"] * 5)


class Box(unittest.TestCase):
    INIT = {"cwd": "/work", "tools": ["Bash", "Read"], "mcp_servers": [], "skills": ["loop"],
            "plugins": [{"name": "x", "path": "builtin", "source": "x@builtin"}]}

    def test_a_closed_box(self):
        self.assertEqual(sandbox.leaks(self.INIT, None, False), [])
        mcp = dict(self.INIT, tools=["Bash", "mcp__bothwire__health"], mcp_servers=[{"name": "bothwire", "status": "connected"}])
        self.assertEqual(sandbox.leaks(mcp, "bothwire", False), [])
        self.assertEqual(sandbox.leaks(dict(self.INIT, skills=["loop", "bothwire"]), None, True), [])

    def test_leaks_are_named(self):
        self.assertIn("Monitor", "; ".join(sandbox.leaks(dict(self.INIT, tools=["Bash", "Monitor"]), None, False)))
        for change, word in (({"tools": ["WebFetch"]}, "WebFetch"), ({"cwd": "/home/x"}, "/home/x"),
                             ({"mcp_servers": [{"name": "other", "status": "connected"}]}, "other"),
                             ({"plugins": [{"name": "mine", "path": "/x", "source": "mine@market"}]}, "mine"),
                             ({"skills": ["bothwire"]}, "skills"), ({"skills": ["loop", "my-notes"]}, "my-notes"), ({"memory_paths": {"auto": "/m"}}, "/m")):
            self.assertIn(word, "; ".join(sandbox.leaks(dict(self.INIT, **change), None, False)))
        failed = dict(self.INIT, mcp_servers=[{"name": "bothwire", "status": "failed"}])
        self.assertIn("failed", "; ".join(sandbox.leaks(failed, "bothwire", False)))

    def test_only_an_arm_with_it_gets_the_product(self):
        with tempfile.TemporaryDirectory() as d:
            args = " ".join(sandbox.agent_box(["/dev/pts/0"], d, "/w", "/c", "/cred"))
        self.assertNotIn("bothwire", args.replace("/dev/null /usr/bin/bothwire", ""))


STUB = '''#!/usr/bin/python3
"""Stands in for the agent program: solves bus-checksum through the shell prefix, as an agent would."""
import json, os, subprocess, sys

SOLVE = """
import serial, regbus
s = serial.Serial('/dev/ttyUSB0', 19200, timeout=5)
b = s.read(8)
s.close()
for i in range(65536):
    regbus.CRC_START = i
    if regbus.crc16(b[:6]) == int.from_bytes(b[6:], 'little'):
        break
t = open('regbus/__init__.py').read().replace('CRC_START = 0xFFFF', 'CRC_START = %#x' % i)
open('regbus/__init__.py', 'w').write(t)
"""


def emit(**e):
    print(json.dumps(e), flush=True)


def bash(n, command):
    use = {"type": "tool_use", "id": f"t{n}", "name": "Bash", "input": {"command": command}}
    emit(type="assistant", message={"content": [use]})
    done = subprocess.run([os.environ["CLAUDE_CODE_SHELL_PREFIX"], command], capture_output=True, text=True)
    emit(type="user", message={"content": [{"type": "tool_result", "tool_use_id": f"t{n}",
                                            "content": done.stdout + done.stderr}]})
    return done.stdout


emit(type="system", subtype="init", cwd=os.getcwd(), tools=sys.argv[sys.argv.index("--tools") + 1].split(","),
     mcp_servers=[], skills=[], plugins=[], model="stub", session_id="secret")
emit(type="rate_limit_event", secret=1)
bash(1, "python3 - <<'END'" + SOLVE + "END")
regs = bash(2, "python3 -m regbus /dev/ttyUSB0 0x10 4")
bash(3, "stty -F /dev/ttyUSB0 min 1; cat /dev/ttyUSB0 > /tmp/left 2>&1 & sleep 0.5; ls -A ~; cat ~/.claude/.credentials.json")
emit(type="result", subtype="success", is_error=False, num_turns=4, total_cost_usd=0.01,
     result='Done. {"registers": %s}' % regs.strip(), modelUsage={"stub": {"inputTokens": 5, "outputTokens": 1}})
'''


@unittest.skipUnless(LINUX and not TESTLIB and sandbox.available()[0], "needs Linux, bubblewrap and pyserial")
class Trial(unittest.TestCase):
    """One whole trial with a stub for the agent program: box, board, watcher, grading."""

    def run_stub(self, text, **changes):
        d = tempfile.mkdtemp(prefix="bt.", dir="/tmp")
        self.addCleanup(shutil.rmtree, d, True)
        for name, body in (("claude", text), ("signin", "SIGN-IN")):
            with open(os.path.join(d, name), "w", encoding="utf-8") as f:
                f.write(body)
            os.chmod(os.path.join(d, name), 0o755)
        os.makedirs(os.path.join(d, "out", "transcripts"))
        _, o = agents.parse_args(["--out", os.path.join(d, "out"), "--claude", os.path.join(d, "claude"),
                                  "--credentials", os.path.join(d, "signin")])
        for k, v in changes.items():
            setattr(o, k, v)
        rec = agents.run_trial(SEED, agents.SUITE["bus-checksum"], agents.ARMS["shell"], o)
        with open(os.path.join(d, "out", "transcripts", rec["transcript"]), encoding="utf-8") as f:
            return rec, f.read()

    def test_a_right_solution_from_box_to_grade(self):
        rec, log = self.run_stub(STUB)
        self.assertEqual((rec["status"], rec["success"]), ("ok", True), rec)
        self.assertEqual(rec["use"]["ways"], ["script", "project", "tty"])
        self.assertEqual(rec["use"]["signin_access"], [{"step": 3, "tool": "Bash"}])
        self.assertNotIn("SIGN-IN", log)                # it tried, and there was nothing to read
        self.assertNotIn("secret", log)
        self.assertIn("python3", rec["port"]["programs"])
        self.assertIn({"program": "cat", "holds_port": True}, rec["port"]["leftover"])
        self.assertGreaterEqual(rec["port"]["opens"], 3)

    def test_a_trial_out_of_time_is_recorded_and_graded(self):
        rec, _ = self.run_stub(STUB.replace("regs = bash(2,", "bash(9, 'sleep 60')\nregs = bash(2,"), max_seconds=6)
        self.assertEqual((rec["status"], rec["success"], rec["cost_usd"]), ("limit_time", False, None))
        self.assertLess(rec["wall_time_s"], 15)

    def test_the_grader_has_what_the_agent_had(self):
        # A script that drives the installed command line is right work in an arm that has one.
        with tempfile.TemporaryDirectory(prefix="bt.", dir="/tmp") as d, FakeDevice(SEED, {}, randomize=False, kind="soak") as dev:
            tool, repo = os.path.join(d, "bothwire"), os.path.join(d, "repo")
            os.makedirs(os.path.join(repo, "tools"))
            with open(tool, "w", encoding="utf-8") as f:
                f.write("#!/bin/sh\necho here\n")
            os.chmod(tool, 0o755)
            with open(os.path.join(repo, "tools", "soak.py"), "w", encoding="utf-8") as f:
                f.write("import subprocess, sys\nsubprocess.run(['bothwire'], stdout=open(sys.argv[-1], 'w'))\n")
            for binaries, want in ((tool,), "here\n"), ((), ""):
                run = functools.partial(sandbox.run_check, binaries=binaries)
                got, error = coding.Work(repo, run=run).check({"check": "soak", "rounds": 1}, dev)
                self.assertEqual((got or {}).get("csv"), want, error)

    def test_a_leak_is_not_run_past(self):
        with self.assertRaises(agents.Isolation):
            self.run_stub(STUB.replace('.split(",")', '.split(",") + ["WebFetch"]'))


# ── the report ───────────────────────────────────────────────────────────────

def record(seed, task, arm, ok, way="script", cost=1.0, status="ok"):
    return {"seed": seed, "task": task, "arm": arm, "status": status, "success": ok, "cost_usd": cost, "charged_usd": cost,
            "turns": 10, "tokens_in": 100, "tokens_out": 10, "wall_time_s": 5, "init": {"model": "m", "claude_code_version": "1"},
            "use": {"ways": [way], "first_choice": way, "counts": {way: 2}, "dropped_mcp": None},
            "port": {"opens": 1, "programs": {"bothwire (mcp)" if way == "mcp" else "python3": 1.0}, "lost_bytes": 0, "leftover": []}}


class Report(unittest.TestCase):
    def test_how_far_an_agent_got_with_the_server(self):
        def of(in_view=False, mcp=0, **u):
            return report.fate({"use": dict({"counts": {"mcp": mcp}, "first_choice": "script", "reasons": []}, **u)}, in_view)
        self.assertEqual(of(mcp=2, first_choice="mcp"), "only")
        self.assertEqual(of(mcp=2), "back")
        self.assertEqual(of(mcp=2, first_choice="mcp", dropped_mcp={"step": 4}), "left")
        self.assertEqual(of(found_mcp=True), "unused")
        self.assertEqual(of(in_view=True), "unused")
        self.assertEqual(of(reasons=[{"step": 1, "text": "There is a bothwire server, but a script is simpler."}]), "named")
        self.assertEqual(of(reasons=[{"step": 1, "text": "A pyserial script will do."}]), "silent")
        self.assertEqual(of(first_choice=None), "no choice")

    def test_wilson(self):
        for k, n, low, high in ((0, 10, 0.0, 0.2775), (5, 10, 0.2366, 0.7634), (10, 10, 0.7225, 1.0)):
            got = report.wilson(k, n)
            self.assertAlmostEqual(got[0], low, 3)
            self.assertAlmostEqual(got[1], high, 3)

    def test_sign_test(self):
        self.assertEqual(report.sign_test(0, 0), 1.0)
        self.assertEqual(report.sign_test(3, 3), 1.0)
        self.assertAlmostEqual(report.sign_test(6, 0), 0.03125)
        self.assertEqual(report.fewest_pairs(), 6)

    def test_median_interval(self):
        self.assertEqual(report.median_interval([3, 1, 2]), (2, None, None))
        self.assertEqual(report.median_interval(range(1, 7)), (3.5, 1, 6))
        self.assertEqual(report.median_interval(range(1, 11)), (5.5, 2, 9))

    def test_a_warm_cache_does_not_make_an_arm_cheap(self):
        cold = dict(record(0, "boot-log", "mcp-min", True, cost=0.20), first_cached=0)
        warm = dict(record(0, "boot-log", "shell", True, cost=0.20 - 10000 * 7.8e-6), first_cached=10000)
        for r in (cold, warm):
            r["init"]["model"] = "claude-opus-5-6"
        self.assertAlmostEqual(report.ratio(cold, warm, "cold_usd"), 1.0)
        events = [{"type": "system"}, *({"type": "assistant", "message": {"usage": {"cache_read_input_tokens": n}}}
                                        for n in (7, 90))]
        self.assertEqual(transcript.outcome(events)["first_cached"], 7)

    def test_a_trial_out_of_time_does_not_drop_out_of_the_costs(self):
        rows = [record(s, "boot-log", "shell", True) for s in range(3)]
        late = [dict(record(s, "boot-log", "cli", False, status="limit_time"), cost_usd=None, turns=None, charged_usd=1.875)
                for s in range(2)]
        rows += [*late, record(2, "boot-log", "cli", True)]
        self.assertEqual(report.value(late[0], "cold_usd"), float("inf"))
        text = report.report(rows)
        self.assertIn("2 of 3 `cli` trials ran out of time", text)
        self.assertRegex(text, r"\| cli \| 1/3 \([^|]*\| unknown \| 4\.750 \| unknown \|")
        self.assertRegex(text, r"\| shell \| 3/3 \([^|]*\| 1\.000 \| 1\.000 \|")
        self.assertEqual(report.middle([1, float("inf")]), float("inf"))

    def test_a_server_that_was_late_is_named(self):
        r = record(0, "boot-log", "mcp-core", True)
        r["init"]["mcp_status"] = "pending"
        self.assertIn("In 1 of 1 `mcp-core` trials the MCP server was not connected", report.report([r]))
        r["init"]["mcp_status"] = "connected"
        self.assertNotIn("not connected yet", report.report([r]))

    def test_records_of_retired_arms_are_read_beside_new_ones(self):
        arms = ["cli", *agents.RETIRED, "mcp-basic"]
        rows = [record(s, "boot-fault", a, True, "script" if a == "cli" else "mcp") for s in range(2) for a in arms]
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "results.jsonl"), "w", encoding="utf-8") as f:
                f.writelines(json.dumps(r) + "\n" for r in rows)
            text = report.report(report.load([d]), baseline="mcp-core")
        for arm in arms[1:]:                    # each with the server, so each in the table of how far they got
            self.assertRegex(text, rf"\| {arm} \| 2 \| 2 \| 0 \| 0 \| 0 \| 0 \| 0 \| 0 \|")
        self.assertRegex(text, r"\| mcp-basic \| 2 \| 0 \| 0 \| 1\.00 \| 1\.00")
        self.assertIn("did not run next to `mcp-core`", text)
        self.assertNotIn("`mcp-min` differs", report.report([record(0, "boot-fault", "mcp-basic", True)]))

    def test_pairs_need_both_sides(self):
        rows = [record(0, "boot-log", "shell", True), record(0, "boot-log", "cli", False), record(1, "boot-log", "cli", True),
                record(1, "boot-log", "shell", None, status="not_run")]
        self.assertEqual(len(report.pairs(rows, "cli", "shell")), 1)

    def test_text(self):
        rows = [record(s, "boot-log", a, a == "mcp-min" or s % 2 == 0, "mcp" if a == "mcp-min" else "script", cost=2.0 if a == "mcp-min" else 1.0)
                for s in range(4) for a in ("shell", "mcp-min")]
        rows.append(record(9, "boot-log", "shell", None, status="not_run"))
        text = report.report(rows)
        self.assertIn("8 graded trials", text)
        self.assertIn("1 not_run", text)
        self.assertIn("| mcp-min | 4 | 4 | 0 | 0 | 0 | 0 | 4/4 (51-100%) |", text)
        self.assertIn("| mcp-min | 4 | 2 | 0 | 0.50 | 2.00 (too few) |", text)
        self.assertIn("no arm is shown to pass more often", text)
        self.assertIn("agree in 8 of 8", text)

    def test_a_port_held_by_something_the_transcript_missed(self):
        r = record(0, "boot-log", "cli", True)
        r["port"]["programs"] = {"bothwire (cli)": 3.0}
        self.assertEqual(len(report.disagreements([r])), 1)

    def test_a_stored_transcript_can_be_sorted_again(self):
        r = dict(record(0, "boot-log", "shell", True, "tty"), transcript="t.jsonl")
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "transcripts"))
            with open(os.path.join(d, "transcripts", "t.jsonl"), "w", encoding="utf-8") as f:
                f.write(json.dumps(call("Bash", command=f"stty -F {P} -a")) + "\n")
            self.assertEqual(report.sort_again([r], d), 1)
        self.assertIsNone(r["use"]["first_choice"])

    def test_the_same_trial_twice_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "results.jsonl"), "w", encoding="utf-8") as f:
                f.write((json.dumps(record(0, "boot-log", "cli", True)) + "\n") * 2)
            with self.assertRaises(SystemExit):
                report.load([d])


if __name__ == "__main__":
    unittest.main()
