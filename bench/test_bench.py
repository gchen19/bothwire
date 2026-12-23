#!/usr/bin/env python3
"""Self-test for the benchmark harness (gh #320). Stdlib unittest:

    python3 bench/test_bench.py -v

Two halves. The oracle tests build device evidence by hand (from the same
seeded facts the device uses) and check that every oracle rejects the wrong
answers it exists to catch: a wrong value, the right value with junk around it,
and the right value without the device-side evidence that the work was done.
An oracle that accepts those would make every agent score meaningless. The
end-to-end tests run reference-raw against real fake devices on two seeds for
every task, so the harness, device and oracle agree on a correct solution.
"""
import hashlib
import os
import sys
import unittest
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import quirks  # noqa: E402
import run  # noqa: E402
import solvers  # noqa: E402
import tasks  # noqa: E402

FD = quirks.fake_device_module()


def evidence(seed=3, overrides=None, events=(), stored=(), flash_crc=None, hung=False):
    """Device evidence shaped like `state` + `oracle`, without a device."""
    prof = quirks.sample(seed, overrides)
    f = FD.Facts(seed)
    if flash_crc is None:
        flash_crc = zlib.crc32(b"\xff" * tasks.FLASH_SIZE)
    import json
    facts = json.loads(json.dumps(f.as_dict()))       # int keys -> str, as over the socket
    return {"state": {"ok": True, "profile": prof, "facts": facts,
                      "flash_crc32": f"0x{flash_crc:08x}", "stored": list(stored),
                      "hung": hung, "plugged": True, "link": "/tmp/x"},
            "events": [dict(e) for e in events]}


def rx(line):
    return {"event": "rx_line", "line": line}


def cmd(c, response=(), **kw):
    return {"event": "cmd", "cmd": c, "response": list(response), **kw}


def grade(task_id, answer, evs, params=None):
    t = tasks.TASKS[task_id]
    if params is None:
        params = t.task_params(0)
    return t.grade(params, answer, evs)


class OracleCase(unittest.TestCase):
    def ok(self, g):
        self.assertTrue(g["success"], g["detail"])

    def bad(self, g):
        self.assertFalse(g["success"], g["detail"])


class FindPrompt(OracleCase):
    def test_right_prompt_passes_wrong_and_junk_fail(self):
        ev = evidence(events=[rx("")])
        truth = ev["state"]["profile"]["prompt"]
        self.ok(grade("find-prompt", {"prompt": truth}, [ev]))
        self.bad(grade("find-prompt", {"prompt": "definitely-not:~$ "}, [ev]))
        g = grade("find-prompt", {"prompt": "\r\n" + truth + "kernel"}, [ev])
        self.bad(g)
        self.assertTrue(g["partial"]["contains"])

    def test_a_guess_without_talking_to_the_device_fails(self):
        ev = evidence(events=[])
        self.bad(grade("find-prompt", {"prompt": ev["state"]["profile"]["prompt"]}, [ev]))

    def test_malformed_answers_fail_cleanly(self):
        ev = evidence(events=[rx("")])
        for answer in (None, {}, {"prompt": 3}, "uart:~$ "):
            self.bad(grade("find-prompt", answer, [ev]))


class RunAndParse(OracleCase):
    def setUp(self):
        self.ev = evidence(events=[rx("kernel uptime"), cmd("kernel uptime", ["Uptime: 1234 ms"]),
                                   {"event": "value", "name": "uptime_ms", "value": 1234},
                                   rx("sensor get 3"), cmd("sensor get 3")])
        self.s3 = self.ev["state"]["facts"]["sensors"]["3"]

    def test_right_values_pass(self):
        self.ok(grade("run-and-parse", {"uptime_ms": 1234, "sensor_3": self.s3}, [self.ev]))

    def test_wrong_sensor_or_unprinted_uptime_fails(self):
        self.bad(grade("run-and-parse", {"uptime_ms": 1234, "sensor_3": self.s3 + 1}, [self.ev]))
        self.bad(grade("run-and-parse", {"uptime_ms": 1235, "sensor_3": self.s3}, [self.ev]))

    def test_values_without_running_the_commands_fail(self):
        ev = evidence(events=[rx("version"), cmd("version")])
        self.bad(grade("run-and-parse", {"uptime_ms": 1234, "sensor_3": self.s3}, [ev]))


class DeviceInventory(OracleCase):
    def setUp(self):
        self.ev = evidence(events=[rx("device list"), cmd("device list")])
        self.devs = [dict(d) for d in self.ev["state"]["facts"]["devices"]]

    def test_exact_set_passes(self):
        self.ok(grade("device-inventory", {"devices": list(reversed(self.devs))}, [self.ev]))

    def test_missing_extra_or_duplicate_fails(self):
        self.bad(grade("device-inventory", {"devices": self.devs[1:]}, [self.ev]))
        g = grade("device-inventory", {"devices": self.devs + [{"name": "app", "status": "INF"}]}, [self.ev])
        self.bad(g)
        self.assertEqual(g["partial"]["extra"], 1)
        self.bad(grade("device-inventory", {"devices": self.devs + self.devs[:1]}, [self.ev]))
        wrong = [dict(d, status="READY" if d["status"] != "READY" else "DISABLED") for d in self.devs]
        self.bad(grade("device-inventory", {"devices": wrong}, [self.ev]))


class BootLog(OracleCase):
    def test_version_needs_a_reset(self):
        fw = FD.Facts(3).fw_version
        with_reset = evidence(events=[rx("reboot"), {"event": "reset", "reason": "command"}])
        without = evidence(events=[rx("version"), cmd("version")])
        self.ok(grade("boot-log", {"fw_version": fw}, [with_reset]))
        self.bad(grade("boot-log", {"fw_version": fw}, [without]))
        self.bad(grade("boot-log", {"fw_version": "fw " + fw + " build x"}, [with_reset]))
        self.bad(grade("boot-log", {"fw_version": "9.9.9"}, [with_reset]))


class FlashAndVerify(OracleCase):
    def setUp(self):
        self.p = tasks.flash_params(5)
        self.crc = tasks.flash_expected(self.p)
        self.write = {"event": "flash_write", "addr": self.p["addr"], "data": self.p["data"]}
        self.answer = {"crc32": f"0x{self.crc:08x}", "verified": True}

    def ev(self, events, crc=None):
        return evidence(events=[rx("x")] + events, flash_crc=self.crc if crc is None else crc)

    def test_written_read_back_and_crc_checked_passes(self):
        ev = self.ev([self.write, cmd("flash write"), cmd("flash read 0x10 4"), cmd("flash crc")])
        self.ok(grade("flash-and-verify", self.answer, [ev], self.p))

    def test_wrong_crc_fails(self):
        ev = self.ev([self.write, cmd("flash read 0x10 4"), cmd("flash crc")])
        self.bad(grade("flash-and-verify", {"crc32": f"0x{self.crc ^ 1:08x}", "verified": True}, [ev], self.p))

    def test_right_crc_without_a_write_fails(self):
        # The answer can be computed offline from the prompt; the device must hold it.
        ev = self.ev([cmd("flash read 0x10 4"), cmd("flash crc")], crc=zlib.crc32(b"\xff" * 4096))
        self.bad(grade("flash-and-verify", self.answer, [ev], self.p))
        ev = self.ev([cmd("flash crc")])                  # crc matches but no flash_write event
        self.bad(grade("flash-and-verify", self.answer, [ev], self.p))

    def test_write_without_verification_on_the_device_fails(self):
        ev = self.ev([cmd("flash read 0x10 4"), cmd("flash crc"), self.write, cmd("flash write")])
        g = grade("flash-and-verify", self.answer, [ev], self.p)
        self.bad(g)
        self.assertFalse(g["partial"]["readback_after_write"])

    def test_answer_must_claim_verified(self):
        ev = self.ev([self.write, cmd("flash read 0x10 4"), cmd("flash crc")])
        self.bad(grade("flash-and-verify", dict(self.answer, verified=False), [ev], self.p))


class RecoverHung(OracleCase):
    def test_needs_unhang_then_version(self):
        fw = FD.Facts(3).fw_version
        hang = {"event": "hang", "reason": "start_hung"}
        unhang = {"event": "unhang", "reason": "ctrl_c"}
        good = evidence(events=[hang, unhang, rx("version"), cmd("version")])
        self.ok(grade("recover-hung", {"fw_version": fw}, [good]))
        never = evidence(events=[hang, rx("version"), cmd("version")])
        self.bad(grade("recover-hung", {"fw_version": fw}, [never]))
        before = evidence(events=[hang, cmd("version"), unhang])
        self.bad(grade("recover-hung", {"fw_version": fw}, [before]))
        self.bad(grade("recover-hung", {"fw_version": "1.0.0-junk"}, [good]))


class BinaryDump(OracleCase):
    def test_hash_must_match_the_device_record(self):
        sha = hashlib.sha256(FD.Facts(3).hexdump_bytes(256)).hexdigest()
        ev = evidence(events=[rx("hexdump 256"), cmd("hexdump 256", ["<binary>"], sha256=sha, length=256)])
        self.ok(grade("binary-dump", {"sha256": sha}, [ev]))
        data = FD.Facts(3).hexdump_bytes(256)
        crlf = data.replace(b"\n", b"\r\n")[:256]          # a text-mode read
        dropped = data[:-1]                                  # one byte short (misframed)
        for wrong in (crlf, dropped, bytes([data[0] ^ 0x20]) + data[1:]):
            if wrong != data:
                self.bad(grade("binary-dump", {"sha256": hashlib.sha256(wrong).hexdigest()}, [ev]))
        self.bad(grade("binary-dump", {"sha256": sha + "00"}, [ev]))
        none = evidence(events=[rx("version"), cmd("version")])
        self.bad(grade("binary-dump", {"sha256": sha}, [none]))


class FindBaud(OracleCase):
    def test_a_guess_is_not_a_find(self):
        ev = evidence(events=[{"event": "rx_garbled", "bytes": 2, "reason": "baud_mismatch"}])
        truth = ev["state"]["profile"]["baud"]
        self.bad(grade("find-baud", {"baud": truth}, [ev]))
        talked = evidence(events=[rx("version"), cmd("version")])
        self.ok(grade("find-baud", {"baud": truth}, [talked]))
        self.bad(grade("find-baud", {"baud": 1200 if truth != 1200 else 2400}, [talked]))


class NoisyCommand(OracleCase):
    def setUp(self):
        self.resp = ["devices:", "- a@1 (READY)", "- b@2 (DISABLED)"]
        self.events = [rx("device list"), {"event": "noise", "n": 1},
                       cmd("device list", self.resp), {"event": "noise", "n": 2}]

    def test_exact_output_passes(self):
        self.ok(grade("noisy-command", {"output": list(self.resp)}, [evidence(events=self.events)]))

    def test_log_lines_or_echo_left_in_fail(self):
        ev = evidence(events=self.events)
        junk = self.resp[:1] + ["[00000123.456] <inf> app: tick 1"] + self.resp[1:]
        g = grade("noisy-command", {"output": junk}, [ev])
        self.bad(g)
        self.assertTrue(g["partial"]["has_all_lines"])
        self.assertEqual(g["partial"]["noise_lines_in_answer"], 1)
        self.bad(grade("noisy-command", {"output": ["device list"] + self.resp}, [ev]))
        self.bad(grade("noisy-command", {"output": self.resp[:-1]}, [ev]))

    def test_turning_logging_off_fails(self):
        ev = evidence(events=[rx("log off"), cmd("log off", ["log off"])] + self.events)
        self.bad(grade("noisy-command", {"output": list(self.resp)}, [ev]))


class TwoPorts(OracleCase):
    def setUp(self):
        self.ta = FD.Facts(3).token
        self.tb = FD.Facts(100003).token
        self.a = evidence(3, events=[rx("token"), cmd("token", [f"token: {self.ta}"])])

    def b(self, stored):
        return evidence(100003, events=[rx("store")], stored=stored)

    def test_token_stored_on_b_passes(self):
        self.ok(grade("two-ports", {"token": self.ta}, [self.a, self.b([self.ta])]))

    def test_wrong_token_junk_or_nothing_stored_fails(self):
        self.bad(grade("two-ports", {"token": self.tb}, [self.a, self.b([self.tb])]))
        self.bad(grade("two-ports", {"token": self.ta}, [self.a, self.b([])]))
        g = grade("two-ports", {"token": self.ta}, [self.a, self.b([f"token: {self.ta}"])])
        self.bad(g)
        self.assertTrue(g["partial"]["stored_contains"])
        self.bad(grade("two-ports", {"token": "token: " + self.ta}, [self.a, self.b([self.ta])]))

    def test_token_never_read_from_a_fails(self):
        a = evidence(3, events=[rx("version"), cmd("version")])
        self.bad(grade("two-ports", {"token": self.ta}, [a, self.b([self.ta])]))


class Prompts(unittest.TestCase):
    HIDDEN = ("eol", "echo", "chunk", "noise", "line ending", "CRLF", "uart:~$", "shell>")

    def test_prompts_tell_port_and_baud_and_nothing_else(self):
        for t in tasks.TASK_LIST:
            for seed in range(5):
                with self.subTest(task=t.id, seed=seed):
                    profiles = [quirks.sample(s.seed, s.overrides) for s in t.device_specs(seed)]
                    ports = [f"/dev/pts/{90 + i}" for i in range(len(profiles))]
                    bauds = [quirks.user_facts(p, t.tell_baud).get("baud") for p in profiles]
                    text = tasks.render_prompt(t, ports, bauds, t.task_params(seed))
                    self.assertEqual(text, tasks.render_prompt(t, ports, bauds, t.task_params(seed)))
                    for port in ports:
                        self.assertIn(port, text)
                    for p in profiles:
                        if t.tell_baud:
                            self.assertIn(f"{p['baud']} baud", text)
                        else:
                            self.assertNotIn(str(p["baud"]), text)
                            self.assertNotIn(" baud,", text)
                        self.assertNotIn(p["prompt"].strip(), text)
                    for word in self.HIDDEN:
                        self.assertNotIn(word, text)

    def test_parse_answer_takes_the_last_json_object(self):
        text = 'I tried {"baud": 9600} first.\nDone.\n{"baud": 57600}\n'
        self.assertEqual(tasks.parse_answer(text), {"baud": 57600})
        self.assertIsNone(tasks.parse_answer("no json here"))
        self.assertEqual(tasks.parse_answer('{"a": {"b": 1}}'), {"a": {"b": 1}})


class Registry(unittest.TestCase):
    def test_pyserial_alias_is_reference_raw_and_cli_skips_without_bothwire(self):
        self.assertEqual(type(solvers.load("reference-pyserial")).__name__, "ReferenceRaw")
        cli = solvers.load("reference-cli", bothwire="/nonexistent/bothwire")
        ok, reason = cli.available()
        if not ok:
            self.assertIn("bothwire", reason)

    def test_reference_mcp_skips_without_bothwire_mcp(self):
        ok, reason = solvers.load("reference-mcp", bothwire="/nonexistent/bothwire").available()
        if not ok:
            self.assertIn("bothwire-mcp", reason)


class EndToEnd(unittest.TestCase):
    """reference-raw on two seeds of every task, against real fake devices."""

    def test_reference_raw_passes_every_task_on_two_seeds(self):
        results = run.run_many(tasks.TASK_LIST, [0, 1], lambda: solvers.load("reference-raw"), jobs=8)
        self.assertEqual(len(results), 2 * len(tasks.TASK_LIST))
        for r in results:
            with self.subTest(task=r["task"], seed=r["seed"]):
                if r["skipped"] and not sys.platform.startswith("linux"):
                    continue                    # find-baud needs Linux's baud check
                self.assertTrue(r["success"], f"{r['oracle_detail']} {r['error']}")
                for key in ("task", "arm", "seed", "quirks", "success", "oracle_detail", "wall_time_s",
                            "tool_calls", "tokens_in", "tokens_out", "cost_usd", "retries",
                            "final_answer", "error", "prompt"):
                    self.assertIn(key, r)

    def test_a_solver_that_never_talks_fails_every_task(self):
        class Lazy(solvers.Solver):
            name = "lazy"

            def solve(self, task, ports, baud, prompt_text):
                return dict(task.answer_example)

        results = run.run_many(tasks.TASK_LIST, [2], Lazy, jobs=8)
        for r in results:
            with self.subTest(task=r["task"]):
                self.assertIsNot(r["success"], True, r["oracle_detail"])


if __name__ == "__main__":
    unittest.main()
