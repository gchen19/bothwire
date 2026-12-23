#!/usr/bin/env python3
"""Self-test for e2e/fake-device.py (gh #314).

Drives the fake device through a real pty, the way Bothwire, pyserial or the
benchmark's agents will, and checks what it says against what its seed says it
should say. Stdlib only; run it directly:

    python3 bothwire-ui/e2e/test_fake_device.py -v

The device is the foundation for the serial I/O suite (gh #315), the MCP
contract tests (gh #316) and the agent benchmark (gh #320), so a wrong answer
here would quietly become a wrong grade there.
"""
import hashlib
import json
import os
import random
import socket
import subprocess
import sys
import tempfile
import termios
import time
import tty
import unittest
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
DEVICE = os.path.join(HERE, "fake-device.py")
IS_LINUX = sys.platform.startswith("linux")


class FakeDevice:
    """Spawn the device, open its link as a client, talk to its control socket."""

    def __init__(self, *args, baud=115200):
        self.dir = tempfile.mkdtemp(prefix="fdev.", dir="/tmp")
        self.link = os.path.join(self.dir, "dev")
        self.proc = subprocess.Popen(
            [sys.executable, "-I", DEVICE, self.link, *args],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        line = self.proc.stdout.readline()
        if not line.startswith("READY "):
            self.proc.kill()
            raise RuntimeError(f"device did not start: {line!r} {self.proc.stderr.read()}")
        self.info = json.loads(line[6:])
        self.fd = None
        self.open(baud)

    def open(self, baud=115200):
        self.fd = os.open(self.link, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        tty.setraw(self.fd)
        attrs = termios.tcgetattr(self.fd)
        speed = getattr(termios, f"B{baud}")
        attrs[4] = attrs[5] = speed
        termios.tcsetattr(self.fd, termios.TCSANOW, attrs)

    def close_client(self):
        if self.fd is not None:
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.fd = None

    def send(self, data):
        if isinstance(data, str):
            data = data.encode()
        os.write(self.fd, data)

    def read_until(self, marker, timeout=3.0):
        if isinstance(marker, str):
            marker = marker.encode()
        buf = b""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                chunk = os.read(self.fd, 4096)
                if chunk:
                    buf += chunk
                    if marker in buf:
                        return buf
                    continue
            except BlockingIOError:
                pass
            except OSError:
                break
            time.sleep(0.005)
        raise AssertionError(f"timed out waiting for {marker!r}; got {buf!r}")

    def read_for(self, seconds):
        buf = b""
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            try:
                chunk = os.read(self.fd, 4096)
                if chunk:
                    buf += chunk
                    continue
            except BlockingIOError:
                pass
            except OSError:
                break
            time.sleep(0.005)
        return buf

    def control(self, cmd, **fields):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(self.link + ".ctl")
        with s, s.makefile("rwb") as f:
            f.write((json.dumps({"cmd": cmd, **fields}) + "\n").encode())
            f.flush()
            return json.loads(f.readline())

    def command(self, cmd, eol="\r\n", prompt=None):
        prompt = prompt or self.info["profile"]["prompt"]
        self.send(cmd + eol)
        return self.read_until(prompt)

    def stop(self):
        self.close_client()
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        for stream in (self.proc.stdout, self.proc.stderr):
            stream.close()


def hung_up(fd, timeout=1.0):
    """True once a read on fd reports hang-up: EOF, or an error that isn't 'no data yet'.

    Linux returns EOF on a pty slave whose master closed; other systems raise
    EIO. Both are what a real USB-serial unplug looks like to a reader. A
    BlockingIOError is neither: it only means nothing has arrived.
    """
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if os.read(fd, 1) == b"":
                return True
        except BlockingIOError:
            pass
        except OSError:
            return True
        time.sleep(0.01)
    return False


class DeviceCase(unittest.TestCase):
    def spawn(self, *args, **kw):
        dev = FakeDevice(*args, **kw)
        self.addCleanup(dev.stop)
        return dev


class ShellBehaviour(DeviceCase):
    def test_answers_version_from_its_seed(self):
        dev = self.spawn("--seed", "3")
        facts = dev.control("state")["facts"]
        out = dev.command("version")
        self.assertIn(f"fw {facts['fw_version']} build {facts['build']}".encode(), out)
        self.assertTrue(out.endswith(b"uart:~$ "))

    def test_echoes_typed_characters_by_default_and_not_with_no_echo(self):
        dev = self.spawn()
        self.assertTrue(dev.command("kernel version").startswith(b"kernel version\r\n"))
        quiet = self.spawn("--no-echo")
        self.assertTrue(quiet.command("kernel version").startswith(b"Zephyr version"))

    def test_device_list_and_sensors_match_the_seeded_facts(self):
        dev = self.spawn("--seed", "11", "--no-echo")
        facts = dev.control("state")["facts"]
        out = dev.command("device list").decode()
        for d in facts["devices"]:
            self.assertIn(f"- {d['name']} ({d['status']})", out)
        out = dev.command("sensor get 5").decode()
        self.assertIn(f"sensor 5: temp={facts['sensors']['5']:.2f} C", out)

    def test_unknown_command_says_so_and_returns_to_the_prompt(self):
        dev = self.spawn("--no-echo")
        self.assertIn(b"frobnicate: command not found\r\nuart:~$ ", dev.command("frobnicate"))

    def test_backspace_edits_the_line(self):
        dev = self.spawn("--no-echo")
        self.assertIn(b"Zephyr version", dev.command("kernel versiox\x7fn"))

    def test_same_seed_same_facts_different_seed_different_facts(self):
        a = self.spawn("--seed", "42").control("state")["facts"]
        b = self.spawn("--seed", "42").control("state")["facts"]
        c = self.spawn("--seed", "43").control("state")["facts"]
        self.assertEqual(a, b)
        self.assertNotEqual(a, c)


class LineEndings(DeviceCase):
    def test_eol_out_is_what_the_device_terminates_lines_with(self):
        for mode, eol in (("lf", b"\n"), ("cr", b"\r"), ("crlf", b"\r\n")):
            with self.subTest(mode=mode):
                dev = self.spawn("--no-echo", "--eol-out", mode)
                self.assertIn(b"Zephyr version 3.7.0" + eol + b"uart:~$ ",
                              dev.command("kernel version"))

    def test_eol_in_cr_ignores_a_bare_lf(self):
        dev = self.spawn("--no-echo", "--eol-in", "cr")
        dev.send("kernel version\n")
        self.assertNotIn(b"Zephyr", dev.read_for(0.4))
        self.assertIn(b"Zephyr", dev.command("", eol="\r"))

    def test_eol_in_lf_ignores_a_bare_cr(self):
        dev = self.spawn("--no-echo", "--eol-in", "lf")
        dev.send("kernel version\r")
        self.assertNotIn(b"Zephyr", dev.read_for(0.4))
        self.assertIn(b"Zephyr", dev.command("", eol="\n"))

    def test_eol_in_any_treats_crlf_as_one_terminator(self):
        dev = self.spawn("--no-echo")
        out = dev.command("kernel version", eol="\r\n")
        time.sleep(0.2)
        # A second prompt would mean the LF ran an empty line.
        self.assertEqual(out.count(b"uart:~$ ") + dev.read_for(0.2).count(b"uart:~$ "), 1)


class BinaryAndChunking(DeviceCase):
    def test_hexdump_is_binary_safe_and_matches_the_oracle_hash(self):
        dev = self.spawn("--seed", "9", "--no-echo")
        out = dev.command("hexdump 4096")
        begin = out.index(b"BEGIN 4096\r\n") + len(b"BEGIN 4096\r\n")
        data = out[begin:begin + 4096]
        self.assertEqual(out[begin + 4096:begin + 4096 + 7], b"\r\nEND\r\n")
        events = [e for e in dev.control("oracle")["events"] if e.get("cmd") == "hexdump 4096"]
        self.assertEqual(hashlib.sha256(data).hexdigest(), events[-1]["sha256"])
        # Every byte value shows up in 4 KiB of SHA-256 output; this is the
        # point of the test: 0x0D, 0x0A, 0x11, 0x13 arrive unaltered.
        self.assertGreaterEqual(len(set(data)), 250)

    def test_chunking_changes_how_bytes_arrive_but_not_what_they_are(self):
        whole = self.spawn("--seed", "5", "--no-echo").command("hexdump 2048")
        chunked = self.spawn("--seed", "5", "--no-echo", "--chunk", "3",
                             "--byte-delay-ms", "0").command("hexdump 2048", prompt="END\r\nuart:~$ ")
        self.assertEqual(whole, chunked)


class UploadFlowControlAndCounters(DeviceCase):
    """The hooks the serial I/O suite (gh #315) grades from."""

    def test_upload_takes_every_byte_value_verbatim(self):
        dev = self.spawn("--no-echo")
        payload = bytes(range(256))  # 0x03, 0x0D, 0x0A, 0x7F, 0x11, 0x13 included
        self.assertIn(b"READY 256", dev.command("upload 256", eol="\r\n", prompt="READY 256\r\n"))
        dev.send(payload)
        digest = hashlib.sha256(payload).hexdigest()
        self.assertIn(f"GOT 256 sha256 {digest}".encode(), dev.read_until("uart:~$ "))
        ups = [e for e in dev.control("oracle")["events"] if e["event"] == "upload"]
        self.assertEqual(ups, [dict(ups[0], length=256, sha256=digest, data=payload.hex())])
        # Back to the shell afterwards: the upload swallowed nothing extra.
        self.assertIn(b"Zephyr", dev.command("kernel version"))

    def test_upload_in_cr_mode_keeps_a_leading_lf_as_data(self):
        dev = self.spawn("--no-echo", "--eol-in", "cr")
        dev.command("upload 2", eol="\r", prompt="READY 2\r\n")
        dev.send(b"\n\x00")
        out = dev.read_until("uart:~$ ")
        self.assertIn(hashlib.sha256(b"\n\x00").hexdigest().encode(), out)

    def test_xoff_and_xon_reach_the_client_and_input_while_paused_is_counted(self):
        dev = self.spawn("--no-echo")
        self.assertTrue(dev.control("xoff")["ok"])
        self.assertEqual(dev.read_until(b"\x13"), b"\x13")
        dev.send("abc")
        deadline = time.monotonic() + 2
        while dev.control("state")["rx_while_xoff"] < 3 and time.monotonic() < deadline:
            time.sleep(0.01)
        state = dev.control("state")
        self.assertTrue(state["xoff"])
        self.assertEqual(state["rx_while_xoff"], 3)
        self.assertTrue(dev.control("xon")["ok"])
        self.assertEqual(dev.read_until(b"\x11"), b"\x11")
        self.assertFalse(dev.control("state")["xoff"])
        kinds = [e["event"] for e in dev.control("oracle")["events"]]
        self.assertLess(kinds.index("xoff"), kinds.index("xon"))

    def test_rx_raw_is_the_wire_bytes_and_the_counters_agree(self):
        dev = self.spawn("--no-echo")
        out = dev.command("kernel version", eol="\r\n")
        raw = dev.control("rx_raw", clear=True)
        self.assertEqual(bytes.fromhex(raw["hex"]), b"kernel version\r\n")
        self.assertEqual(dev.control("rx_raw")["length"], 0)
        state = dev.control("state")
        self.assertEqual(state["rx_bytes"], len(b"kernel version\r\n"))
        self.assertEqual(state["tx_bytes"], len(out))


class Flash(DeviceCase):
    def test_write_read_and_crc(self):
        dev = self.spawn("--no-echo")
        payload = bytes(range(32))
        self.assertIn(b"wrote 32 bytes at 0x00000100", dev.command(f"flash write 0x100 {payload.hex()}"))
        self.assertIn(payload.hex().encode(), dev.command("flash read 0x100 32"))
        image = bytearray(b"\xff" * 4096)
        image[0x100:0x120] = payload
        self.assertIn(f"crc32 0x{zlib.crc32(bytes(image)):08x}".encode(), dev.command("flash crc"))
        self.assertEqual(dev.control("state")["flash_crc32"], f"0x{zlib.crc32(bytes(image)):08x}")

    def test_out_of_range_write_is_an_error_not_a_crash(self):
        dev = self.spawn("--no-echo")
        self.assertIn(b"flash: error", dev.command("flash write 0xfff 0102"))
        self.assertIn(b"Zephyr", dev.command("kernel version"))


class ResetHangAndUnplug(DeviceCase):
    def test_reboot_prints_banner_and_boot_log_then_the_prompt(self):
        dev = self.spawn("--seed", "2", "--no-echo")
        facts = dev.control("state")["facts"]
        dev.send("reboot\r")
        out = dev.read_until("app: shell ready")
        if not out.endswith(b"uart:~$ "):
            out += dev.read_until("uart:~$ ")
        self.assertIn(b"*** Booting Zephyr OS build v3.7.0 ***", out)
        self.assertIn(f"fw {facts['fw_version']}".encode(), out)

    def test_control_reset_with_boot_noise_puts_garbage_before_the_banner(self):
        dev = self.spawn("--no-echo", "--boot-noise", "32")
        self.assertTrue(dev.control("reset")["ok"])
        out = dev.read_until("uart:~$ ")
        self.assertGreaterEqual(out.index(b"*** Booting"), 32)

    def test_hang_ignores_input_until_ctrl_c(self):
        dev = self.spawn("--no-echo")
        dev.send("hang\r")
        time.sleep(0.1)
        dev.send("kernel version\r")
        self.assertNotIn(b"Zephyr", dev.read_for(0.4))
        dev.send(b"\x03")
        dev.read_until("uart:~$ ")
        self.assertIn(b"Zephyr", dev.command("kernel version"))
        kinds = [e["event"] for e in dev.control("oracle")["events"]]
        self.assertIn("rx_ignored", kinds)
        self.assertIn("unhang", kinds)

    def test_start_hung_and_break_recovers(self):
        dev = self.spawn("--no-echo", "--start-hung")
        dev.send("kernel version\r")
        self.assertNotIn(b"Zephyr", dev.read_for(0.3))
        dev.control("break")
        dev.read_until("uart:~$ ")
        self.assertIn(b"Zephyr", dev.command("kernel version"))

    def test_unplug_gives_the_client_an_error_and_replug_brings_the_link_back(self):
        dev = self.spawn("--no-echo")
        dev.control("unplug")
        self.assertFalse(os.path.exists(dev.link))
        self.assertTrue(hung_up(dev.fd), "the client never saw the hang-up")
        dev.close_client()
        dev.control("replug")
        self.assertTrue(os.path.exists(dev.link))
        dev.open()
        self.assertIn(b"Zephyr", dev.command("kernel version"))

    def test_replug_can_bring_the_device_back_under_another_name(self):
        dev = self.spawn("--no-echo")
        dev.control("unplug")
        dev.close_client()
        old, new = dev.link, dev.link + "-moved"
        dev.control("replug", link=new)
        self.assertFalse(os.path.exists(old))
        self.assertEqual(dev.control("state")["link"], new)
        dev.link = new
        dev.open()
        self.assertIn(b"Zephyr", dev.command("kernel version"))


class Noise(DeviceCase):
    def test_noise_lines_arrive_between_commands_and_log_off_stops_them(self):
        dev = self.spawn("--no-echo", "--noise-ms", "50")
        self.assertIn(b"<inf>", dev.read_for(0.4))
        dev.command("log off")
        dev.read_for(0.1)
        self.assertNotIn(b"tick", dev.read_for(0.3))


@unittest.skipUnless(IS_LINUX, "the baud check reads the slave's termios through the master (Linux)")
class Baud(DeviceCase):
    def test_matching_baud_talks_and_mismatched_baud_is_garbage(self):
        dev = self.spawn("--no-echo", "--baud", "115200", baud=115200)
        self.assertIn(b"Zephyr", dev.command("kernel version"))
        wrong = self.spawn("--no-echo", "--baud", "115200", baud=9600)
        wrong.send("kernel version\r")
        self.assertNotIn(b"Zephyr", wrong.read_for(0.4))
        kinds = [e["event"] for e in wrong.control("oracle")["events"]]
        self.assertIn("rx_garbled", kinds)


    def test_a_rate_set_through_termios2_counts_as_matching(self):
        """serialport-rs, which Bothwire uses, sets every baud via TCSETS2/BOTHER."""
        import fcntl
        import struct
        dev = self.spawn("--no-echo", "--baud", "115200", baud=9600)
        fmt = struct.Struct("=IIIIB19sII")
        tcgets2, tcsets2, cbaud, bother = 0x802C542A, 0x402C542B, 0o010017, 0o010000
        raw = bytearray(fcntl.ioctl(dev.fd, tcgets2, bytes(fmt.size)))
        fields = list(fmt.unpack(raw))
        fields[2] = (fields[2] & ~cbaud) | bother   # c_cflag
        fields[-2] = fields[-1] = 115200            # c_ispeed, c_ospeed
        fcntl.ioctl(dev.fd, tcsets2, fmt.pack(*fields))
        self.assertIn(b"Zephyr", dev.command("kernel version"))


class RandomizedProfiles(DeviceCase):
    """Every sampled profile must still be a usable device, or the benchmark
    would grade agents on a device nobody could talk to."""

    def test_twenty_sampled_profiles_all_answer(self):
        for seed in range(20):
            with self.subTest(seed=seed):
                dev = FakeDevice("--seed", str(seed), "--randomize", baud=115200)
                try:
                    p = dev.info["profile"]
                    if p["baud"] and IS_LINUX:
                        dev.close_client()
                        dev.open(p["baud"])
                    eol = {"any": "\r\n", "cr": "\r", "lf": "\n", "crlf": "\r\n"}[p["eol_in"]]
                    self.assertFalse(dev.control("bogus")["ok"])
                    # Noise can land after the prompt, so wait for the answer itself.
                    out = dev.command("kernel version", eol=eol, prompt="Zephyr version 3.7.0")
                    self.assertIn(b"Zephyr version 3.7.0", out)
                finally:
                    dev.stop()

    def test_sampled_profiles_are_reproducible(self):
        a = FakeDevice("--seed", "77", "--randomize")
        b = FakeDevice("--seed", "77", "--randomize")
        try:
            self.assertEqual(a.info["profile"], b.info["profile"])
        finally:
            a.stop()
            b.stop()


if __name__ == "__main__":
    random.seed(0)
    unittest.main()
