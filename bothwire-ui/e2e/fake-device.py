#!/usr/bin/env python3
"""An interactive fake embedded device on a pty, for deterministic tests (gh #314).

`virtual-serial.py` is a port that drains, or replays a scenario one way. This is
a port that *answers*: a small model of a Zephyr shell, with a prompt, echo,
commands with deterministic output, a boot log on reboot, a command that hangs,
a fake flash region to write and verify, and the quirks that make real devices
awkward (line endings, chunked writes, log spam, a baud rate that has to match).

It exists for three consumers that all need a device whose correct answers are
known in advance:
  - serial I/O integration tests (gh #315),
  - MCP tool-contract tests with real round trips (gh #316),
  - the MCP-vs-scripts agent benchmark (gh #320), where an oracle grades the
    agent from this device's own record of what it was sent and what it said.

Usage:
    fake-device.py /tmp/dev0                          # defaults, seed 0
    fake-device.py /tmp/dev0 --seed 7 --randomize     # sampled quirk profile
    fake-device.py /tmp/dev0 --eol-out cr --no-echo --chunk 3 --byte-delay-ms 2
    fake-device.py /tmp/dev0 --profile '{"baud": 115200, "noise_ms": 300}'

On start it prints one line to stdout, `READY <json>`, with the link, the pty
slave and the effective profile. A control socket at `<link>.ctl` takes one
JSON object per line and answers one JSON line:
    {"cmd": "ping"}               -> {"ok": true}
    {"cmd": "reset"}              -> device reboots (boot noise, banner, log, prompt)
    {"cmd": "hang"} / "unhang"    -> stop / resume answering
    {"cmd": "break"}              -> what a serial BREAK does: interrupts a hang
    {"cmd": "unplug"}             -> close the pty and remove the link (a USB pull)
    {"cmd": "replug"}             -> a fresh pty under the same link
    {"cmd": "replug", "link": P}  -> a fresh pty under link P: the device
                                     re-enumerated with a new name
    {"cmd": "xoff"} / "xon"       -> send XOFF (0x13) / XON (0x11) to the client, as a
                                     device asking it to pause / resume sending
    {"cmd": "rx_raw", "clear": b} -> every byte received so far, as hex (capped)
    {"cmd": "oracle"}             -> {"ok": true, "events": [...]} every event so far
    {"cmd": "state"}              -> profile, the seeded facts, flash CRC, hung/plugged,
                                     byte counters
    {"cmd": "quit"}

Determinism: everything a test might assert on is derived from `--seed`. Content
(firmware version, device list, sensor values, tokens, hexdump bytes) and timing
(chunk sizes, noise lines) come from separate generators, so changing `--chunk`
never changes *what* the device says, only how it arrives. Uptime is the one
value that depends on the wall clock; it is recorded in the oracle log.

No external dependencies (stdlib only), no privileges. Linux and macOS. The baud
check needs Linux, where a pty master reports the slave's termios; elsewhere it
is skipped with a note on stderr.
"""
import argparse
import fcntl
import hashlib
import json
import os
import pty
import random
import select
import signal
import socket
import struct
import sys
import threading
import time
import tty
import termios
import zlib

PROMPT = "uart:~$ "
ZEPHYR_VERSION = "3.7.0"
FLASH_SIZE = 4096
HEXDUMP_MAX = 65536
UPLOAD_MAX = 65536
UPLOAD_EVENT_HEX_MAX = 4096  # an upload's bytes are in its oracle event up to this size
RX_RAW_MAX = 1 << 20         # how much raw input `rx_raw` keeps
XON, XOFF = 0x11, 0x13
CTRL_C = 0x03
BACKSPACES = (0x08, 0x7F)

EOLS = {"lf": b"\n", "crlf": b"\r\n", "cr": b"\r"}

DEVICE_POOL = [
    ("uart@40002000", "READY"),
    ("gpio@50000000", "READY"),
    ("i2c@40003000", "READY"),
    ("spi@40004000", "READY"),
    ("adc@40007000", "READY"),
    ("pwm@4001c000", "READY"),
    ("flash-controller@4001e000", "READY"),
    ("temp@4000c000", "READY"),
    ("rng@4000d000", "READY"),
    ("usbd@40027000", "DISABLED"),
    ("bme280@76", "READY"),
    ("lis2dh@18", "DEFERRED"),
]

LOG_MODULES = ["app", "net", "bt_hci", "sensor", "fs", "usb"]

# Standard baud rates the termios module can name, for the mismatch check.
BAUD_CONSTANTS = {}
for _rate in (1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400,
              460800, 921600, 1000000):
    _const = getattr(termios, f"B{_rate}", None)
    if _const is not None:
        BAUD_CONSTANTS[_const] = _rate

# Linux termios2 (asm-generic): TCGETS2 = _IOR('T', 0x2A, struct termios2), 44 bytes.
# serialport-rs sets *every* rate this way (BOTHER + c_ospeed), so the classic
# tcgetattr speed field reads BOTHER, not B115200, and a check that only looks
# there calls a correctly configured client mismatched (found by the Rust
# helper's first run, gh #314).
TCGETS2 = 0x802C542A
TERMIOS2 = struct.Struct("=IIIIB19sII")


def read_ospeed(fd):
    """The output baud rate the client configured on the pty, or None."""
    speed = termios.tcgetattr(fd)[5]
    if speed in BAUD_CONSTANTS:
        return BAUD_CONSTANTS[speed]
    try:
        raw = fcntl.ioctl(fd, TCGETS2, bytes(TERMIOS2.size))
        return TERMIOS2.unpack(raw)[-1]
    except OSError:
        return None


DEFAULT_PROFILE = {
    "seed": 0,
    "prompt": PROMPT,
    "eol_out": "crlf",       # what the device terminates its lines with
    "eol_in": "any",         # what ends a command: any | cr | lf | crlf
    "echo": True,            # echo typed characters, as the Zephyr shell does
    "chunk": 0,              # max bytes per write; 0 = whole response at once
    "byte_delay_ms": 0,      # pause between chunks
    "response_delay_ms": 0,  # pause before answering a command
    "noise_ms": 0,           # emit a log line this often; 0 = never
    "boot_noise": 0,         # garbage bytes before the banner on reset
    "baud": None,            # if set, the client must open at this rate
    "start_hung": False,     # arrive unresponsive (the recover-hung task)
}


def sample_profile(seed):
    """A random but reproducible quirk profile, for the benchmark (gh #320)."""
    r = random.Random(f"profile:{seed}")
    return {
        "seed": seed,
        "prompt": r.choice([PROMPT, "uart:~$ ", "shell> ", "zephyr:~$ ", "nrf52840:~$ "]),
        "eol_out": r.choice(["crlf", "crlf", "lf", "cr"]),
        "eol_in": r.choice(["any", "any", "cr", "lf"]),
        "echo": r.random() < 0.7,
        "chunk": r.choice([0, 0, 1, 3, 7, 16]),
        "byte_delay_ms": r.choice([0, 0, 1, 5]),
        "response_delay_ms": r.choice([0, 0, 20, 150]),
        "noise_ms": r.choice([0, 0, 0, 400, 1500]),
        "boot_noise": r.choice([0, 0, 16, 64]),
        "baud": r.choice([115200, 115200, 115200, 9600, 57600, 921600]),
        "start_hung": False,
    }


class Facts:
    """Everything the device 'knows', derived from the seed and nothing else."""

    def __init__(self, seed):
        r = random.Random(f"facts:{seed}")
        self.seed = seed
        self.fw_version = f"1.{r.randint(0, 9)}.{r.randint(0, 30)}"
        self.build = "%08x" % r.getrandbits(32)
        n = r.randint(4, 7)
        self.devices = sorted(r.sample(DEVICE_POOL, n))
        self.sensors = {i: round(r.uniform(-10.0, 45.0), 2) for i in range(8)}
        self.token = "%016x" % r.getrandbits(64)
        self.uptime_offset_ms = r.randint(1000, 500000)

    def hexdump_bytes(self, length):
        out = bytearray()
        counter = 0
        while len(out) < length:
            out += hashlib.sha256(f"hexdump:{self.seed}:{counter}".encode()).digest()
            counter += 1
        return bytes(out[:length])

    def as_dict(self):
        return {
            "fw_version": self.fw_version,
            "build": self.build,
            "zephyr_version": ZEPHYR_VERSION,
            "devices": [{"name": n, "status": s} for n, s in self.devices],
            "sensors": self.sensors,
            "token": self.token,
        }


class Device:
    def __init__(self, link, profile, oracle_path=None):
        self.link = link
        self.p = profile
        self.facts = Facts(profile["seed"])
        self.timing = random.Random(f"timing:{profile['seed']}")
        self.garble = random.Random(f"garble:{profile['seed']}")
        self.eol = EOLS[profile["eol_out"]]
        self.lock = threading.RLock()       # serializes writes to the master
        self.events = []
        self.events_lock = threading.Lock()
        self.oracle_file = open(oracle_path, "a", encoding="utf-8") if oracle_path else None
        self.flash = bytearray(b"\xff" * FLASH_SIZE)
        self.stored = []
        self.hung = bool(profile["start_hung"])
        self.noise_on = profile["noise_ms"] > 0
        self.noise_count = 0
        self.boot_time = time.monotonic()
        self.line = bytearray()
        self.last_term = None
        # Raw input capture and byte counters (gh #315): what arrived on the
        # wire before any line discipline, so a test can tell "the client sent
        # the wrong bytes" from "the shell parsed them oddly".
        self.rx_raw = bytearray()
        self.rx_total = 0
        self.tx_total = 0
        # Software flow control: whether we have told the client XOFF, and how
        # many bytes it sent us anyway.
        self.xoff_sent = False
        self.rx_while_xoff = 0
        # `upload <n>`: the next n bytes are data, not shell input.
        self.upload_remaining = 0
        self.upload_buf = bytearray()
        self.upload_skip = None
        self.master = None
        self.slave = None
        self.plugged = False
        # The main loop owns the pty fds. Closing one from another thread would
        # let its number be reused (by the next control connection, say) while
        # the main loop still selects on it, and the loop would then read bytes
        # meant for someone else. So unplug asks the loop to close, via this pipe.
        self.wake_r, self.wake_w = os.pipe()
        self.unplug_requested = False
        self.unplug_done = threading.Event()
        self.control_ready = threading.Event()
        self.baud_check = profile["baud"] is not None and sys.platform.startswith("linux")
        if profile["baud"] is not None and not self.baud_check:
            print("fake-device: baud check needs Linux; ignoring 'baud'", file=sys.stderr)
        self.open_pty()
        if self.hung:
            self.record("hang", reason="start_hung")

    # ── plumbing ──────────────────────────────────────────────────────────────

    def open_pty(self):
        master, slave = pty.openpty()
        # Raw on both ends: a default pty's ICRNL turns 0x0D into 0x0A and would
        # corrupt binary output (the same reason virtual-serial.py does this).
        tty.setraw(master)
        tty.setraw(slave)
        name = os.ttyname(slave)
        try:
            if os.path.islink(self.link) or os.path.exists(self.link):
                os.remove(self.link)
        except OSError:
            pass
        os.symlink(name, self.link)
        with self.lock:
            self.master, self.slave, self.plugged = master, slave, True
        self.slave_name = name
        self.line = bytearray()

    def close_pty(self):
        with self.lock:
            for fd in (self.master, self.slave):
                if fd is not None:
                    try:
                        os.close(fd)
                    except OSError:
                        pass
            self.master = self.slave = None
            self.plugged = False
        try:
            os.remove(self.link)
        except OSError:
            pass

    def record(self, event, **fields):
        entry = {"t": round(time.time(), 4), "event": event, **fields}
        with self.events_lock:
            self.events.append(entry)
            if self.oracle_file:
                self.oracle_file.write(json.dumps(entry) + "\n")
                self.oracle_file.flush()

    def baud_matches(self):
        if not self.baud_check or self.master is None:
            return True
        try:
            ospeed = read_ospeed(self.master)
        except termios.error:
            return True
        return ospeed == self.p["baud"]

    def write(self, data):
        """Write to the client, honouring chunking, delays and baud mismatch."""
        if not data:
            return
        with self.lock:
            if self.master is None:
                return
            if not self.baud_matches():
                # A wrong baud rate reads as junk on the other end.
                data = bytes(self.garble.randrange(256) for _ in data)
            chunk = self.p["chunk"]
            delay = self.p["byte_delay_ms"] / 1000.0
            i = 0
            while i < len(data):
                n = len(data) - i if chunk <= 0 else self.timing.randint(1, chunk)
                try:
                    written = os.write(self.master, data[i:i + n])
                except OSError:
                    return
                self.tx_total += written
                i += written
                if delay and i < len(data):
                    time.sleep(delay)

    def out_line(self, text=""):
        if isinstance(text, str):
            text = text.encode()
        self.write(text + self.eol)

    def prompt(self):
        self.write(self.p["prompt"].encode())

    # ── input ─────────────────────────────────────────────────────────────────

    def feed(self, data):
        """Handle bytes the client sent."""
        self.rx_total += len(data)
        if len(self.rx_raw) < RX_RAW_MAX:
            self.rx_raw += data[:RX_RAW_MAX - len(self.rx_raw)]
        if self.xoff_sent:
            self.rx_while_xoff += len(data)
        if not self.baud_matches():
            self.record("rx_garbled", bytes=len(data), reason="baud_mismatch")
            return
        for b in data:
            self.feed_byte(b)

    def feed_byte(self, b):
        if self.upload_remaining:
            self.feed_upload_byte(b)
            return
        if b == CTRL_C:
            self.record("ctrl_c", hung=self.hung)
            with self.lock:
                self.line = bytearray()
                was_hung = self.hung
                self.hung = False
                if was_hung:
                    self.record("unhang", reason="ctrl_c")
                self.write(b"^C" + self.eol)
                self.prompt()
            return
        if self.hung:
            self.record("rx_ignored", byte=b, reason="hung")
            return

        mode = self.p["eol_in"]
        is_cr, is_lf = b == 0x0D, b == 0x0A
        if is_cr or is_lf:
            # Swallow the second half of a CRLF / LFCR pair in 'any' mode.
            if mode == "any" and self.last_term is not None and self.last_term != b and not self.line:
                self.last_term = None
                return
            terminates = (
                mode == "any"
                or (mode == "cr" and is_cr)
                or (mode == "lf" and is_lf)
                or (mode == "crlf" and is_lf and self.last_term == 0x0D)
            )
            if mode == "crlf" and is_cr:
                self.last_term = b
                return
            self.last_term = b
            if terminates:
                line = self.line.decode("utf-8", "replace")
                self.line = bytearray()
                if self.p["echo"]:
                    self.write(self.eol)
                self.run_line(line)
            # A terminator this mode doesn't honour is dropped, as many shells do.
            return
        self.last_term = None
        if b in BACKSPACES:
            if self.line:
                self.line.pop()
                if self.p["echo"]:
                    self.write(b"\x08 \x08")
            return
        self.line.append(b)
        if self.p["echo"]:
            self.write(bytes([b]))

    def feed_upload_byte(self, b):
        # In 'any' mode the command line's CRLF (or LFCR) is one terminator, so
        # its second half is not the first data byte.
        skip, self.upload_skip = self.upload_skip, None
        if skip is not None and b == skip:
            return
        self.upload_buf.append(b)
        self.upload_remaining -= 1
        if self.upload_remaining:
            return
        data = bytes(self.upload_buf)
        self.upload_buf = bytearray()
        digest = hashlib.sha256(data).hexdigest()
        fields = {"length": len(data), "sha256": digest}
        if len(data) <= UPLOAD_EVENT_HEX_MAX:
            fields["data"] = data.hex()
        self.record("upload", **fields)
        with self.lock:
            self.out_line(f"GOT {len(data)} sha256 {digest}")
            self.prompt()

    # ── commands ──────────────────────────────────────────────────────────────

    def run_line(self, line):
        cmd = line.strip()
        self.record("rx_line", line=line)
        if not cmd:
            self.prompt()
            return
        if self.p["response_delay_ms"]:
            time.sleep(self.p["response_delay_ms"] / 1000.0)
        words = cmd.split()
        handler = COMMANDS.get(words[0])
        sub = " ".join(words[:2])
        if sub in COMMANDS:
            handler, args = COMMANDS[sub], words[2:]
        else:
            args = words[1:]
        if handler is None:
            self.respond(cmd, [f"{words[0]}: command not found"])
            return
        handler(self, cmd, args)

    def respond(self, cmd, lines, prompt=True):
        with self.lock:
            # Record before the prompt goes out, not after: a client that acts on
            # the prompt, and a grader that reads the oracle as soon as the client
            # returns (gh #320), must find the event already there. Recording
            # after the write lost that race about once in 2000 benchmark trials.
            self.record("cmd", cmd=cmd, response=lines)
            for ln in lines:
                self.out_line(ln)
            if prompt:
                self.prompt()

    def cmd_help(self, cmd, args):
        names = sorted({k.split()[0] for k in COMMANDS})
        self.respond(cmd, ["Available commands:"] + [f"  {n}" for n in names])

    def cmd_version(self, cmd, args):
        f = self.facts
        self.respond(cmd, [f"fw {f.fw_version} build {f.build}", f"Zephyr version {ZEPHYR_VERSION}"])

    def cmd_kernel_version(self, cmd, args):
        self.respond(cmd, [f"Zephyr version {ZEPHYR_VERSION}"])

    def uptime_ms(self):
        return self.facts.uptime_offset_ms + int((time.monotonic() - self.boot_time) * 1000)

    def cmd_kernel_uptime(self, cmd, args):
        ms = self.uptime_ms()
        self.record("value", name="uptime_ms", value=ms)
        self.respond(cmd, [f"Uptime: {ms} ms"])

    def cmd_device_list(self, cmd, args):
        lines = ["devices:"] + [f"- {n} ({s})" for n, s in self.facts.devices]
        self.respond(cmd, lines)

    def cmd_sensor_get(self, cmd, args):
        try:
            idx = int(args[0])
            value = self.facts.sensors[idx]
        except (IndexError, ValueError, KeyError):
            self.respond(cmd, ["usage: sensor get <0-7>"])
            return
        self.respond(cmd, [f"sensor {idx}: temp={value:.2f} C"])

    def cmd_echo(self, cmd, args):
        self.respond(cmd, [" ".join(args)])

    def cmd_token(self, cmd, args):
        self.respond(cmd, [f"token: {self.facts.token}"])

    def cmd_store(self, cmd, args):
        value = " ".join(args)
        self.stored.append(value)
        self.record("stored", value=value)
        self.respond(cmd, [f"stored {len(value)} chars"])

    def cmd_log(self, cmd, args):
        if args and args[0] in ("on", "off"):
            self.noise_on = args[0] == "on" and self.p["noise_ms"] > 0
            self.respond(cmd, [f"log {args[0]}"])
        else:
            self.respond(cmd, ["usage: log on|off"])

    def cmd_hexdump(self, cmd, args):
        try:
            length = int(args[0], 0)
            if not 0 < length <= HEXDUMP_MAX:
                raise ValueError
        except (IndexError, ValueError):
            self.respond(cmd, [f"usage: hexdump <1-{HEXDUMP_MAX}>"])
            return
        data = self.facts.hexdump_bytes(length)
        with self.lock:
            self.record("cmd", cmd=cmd, response=["<binary>"], sha256=hashlib.sha256(data).hexdigest(),
                        length=length)
            self.out_line(f"BEGIN {length}")
            self.write(data)
            self.write(self.eol)
            self.out_line("END")
            self.prompt()

    def cmd_upload(self, cmd, args):
        """`upload <n>`: take the next n bytes verbatim (no echo, no line editing,
        Ctrl-C included) and answer with their SHA-256. A binary-safe path from
        the client to the device, which the shell itself can't be."""
        try:
            length = int(args[0], 0)
            if not 0 < length <= UPLOAD_MAX:
                raise ValueError
        except (IndexError, ValueError):
            self.respond(cmd, [f"usage: upload <1-{UPLOAD_MAX}>"])
            return
        self.upload_remaining = length
        self.upload_buf = bytearray()
        self.upload_skip = None
        if self.p["eol_in"] == "any" and self.last_term in (0x0D, 0x0A):
            self.upload_skip = 0x0A if self.last_term == 0x0D else 0x0D
        self.respond(cmd, [f"READY {length}"], prompt=False)

    def cmd_flash(self, cmd, args):
        usage = "usage: flash write <addr> <hex> | flash read <addr> <len> | flash crc | flash erase"
        if not args:
            self.respond(cmd, [usage])
            return
        op = args[0]
        try:
            if op == "write":
                addr = int(args[1], 0)
                data = bytes.fromhex("".join(args[2:]))
                if not data or addr < 0 or addr + len(data) > FLASH_SIZE:
                    raise ValueError("out of range")
                self.flash[addr:addr + len(data)] = data
                self.record("flash_write", addr=addr, data=data.hex())
                self.respond(cmd, [f"wrote {len(data)} bytes at 0x{addr:08x}"])
            elif op == "read":
                addr, length = int(args[1], 0), int(args[2], 0)
                if length <= 0 or addr < 0 or addr + length > FLASH_SIZE:
                    raise ValueError("out of range")
                self.respond(cmd, [self.flash[addr:addr + length].hex()])
            elif op == "crc":
                self.respond(cmd, [f"crc32 0x{zlib.crc32(bytes(self.flash)):08x}"])
            elif op == "erase":
                self.flash[:] = b"\xff" * FLASH_SIZE
                self.respond(cmd, ["erased"])
            else:
                self.respond(cmd, [usage])
        except (IndexError, ValueError) as exc:
            self.respond(cmd, [f"flash: error: {exc or 'bad arguments'}", usage])

    def cmd_reboot(self, cmd, args):
        self.record("cmd", cmd=cmd, response=["<reboot>"])
        self.reset(reason="command")

    def cmd_hang(self, cmd, args):
        self.record("cmd", cmd=cmd, response=["<hang>"])
        self.hang(reason="command")

    # ── state changes ─────────────────────────────────────────────────────────

    def reset(self, reason):
        with self.lock:
            self.hung = False
            self.line = bytearray()
            self.boot_time = time.monotonic()
            self.record("reset", reason=reason)
            if self.p["boot_noise"]:
                self.write(bytes(self.garble.randrange(256) for _ in range(self.p["boot_noise"])))
            f = self.facts
            self.out_line(f"*** Booting Zephyr OS build v{ZEPHYR_VERSION} ***")
            self.out_line(f"fw {f.fw_version} build {f.build}")
            self.out_line("[00:00:00.000,000] <inf> app: boot")
            for name, status in f.devices:
                level = "inf" if status == "READY" else "wrn"
                self.out_line(f"[00:00:00.001,000] <{level}> init: {name} {status.lower()}")
            self.out_line("[00:00:00.005,000] <inf> app: shell ready")
            self.out_line()
            self.prompt()

    def hang(self, reason):
        with self.lock:
            self.hung = True
        self.record("hang", reason=reason)

    def unhang(self, reason):
        with self.lock:
            was = self.hung
            self.hung = False
            self.record("unhang", reason=reason)
            if was:
                self.out_line()
                self.prompt()

    # ── background ────────────────────────────────────────────────────────────

    def noise_loop(self):
        period = self.p["noise_ms"] / 1000.0
        r = random.Random(f"noise:{self.p['seed']}")
        while True:
            time.sleep(period)
            if not self.noise_on or self.hung or not self.plugged:
                continue
            with self.lock:
                # Only between commands' output, never inside a line the user is
                # typing would look right; real devices aren't this polite, but a
                # mid-line interleave makes the oracle ambiguous.
                self.noise_count += 1
                mod = r.choice(LOG_MODULES)
                ms = self.uptime_ms()
                self.out_line(f"[{ms // 1000:08d}.{ms % 1000:03d}] <inf> {mod}: tick {self.noise_count}")
            self.record("noise", n=self.noise_count)

    def control_loop(self, path):
        try:
            os.remove(path)
        except OSError:
            pass
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(path)
        srv.listen(8)
        self.control_ready.set()
        self.ctl_path = path
        while True:
            conn, _ = srv.accept()
            threading.Thread(target=self.serve_control, args=(conn,), daemon=True).start()

    def serve_control(self, conn):
        with conn, conn.makefile("rwb") as f:
            for raw in f:
                try:
                    req = json.loads(raw)
                    resp = self.control(req.get("cmd"), req)
                except Exception as exc:  # report, never crash the device
                    resp = {"ok": False, "error": str(exc)}
                f.write((json.dumps(resp) + "\n").encode())
                f.flush()

    def send_flow(self, byte, event):
        with self.lock:
            if self.master is None:
                return {"ok": False, "error": "unplugged"}
            # Recorded before the byte goes out, like every answer (gh #314).
            self.record(event)
            self.xoff_sent = byte == XOFF
            os.write(self.master, bytes([byte]))
        return {"ok": True}

    def control(self, cmd, req=None):
        req = req or {}
        if cmd == "ping":
            return {"ok": True}
        if cmd == "reset":
            self.reset(reason="control")
            return {"ok": True}
        if cmd == "hang":
            self.hang(reason="control")
            return {"ok": True}
        if cmd == "unhang":
            self.unhang(reason="control")
            return {"ok": True}
        if cmd == "break":
            self.record("break")
            self.unhang(reason="break")
            return {"ok": True}
        if cmd == "unplug":
            self.record("unplug")
            self.unplug_done.clear()
            self.unplug_requested = True
            os.write(self.wake_w, b"u")
            if not self.unplug_done.wait(timeout=3):
                return {"ok": False, "error": "main loop did not close the pty"}
            return {"ok": True}
        if cmd == "replug":
            if not self.plugged:
                self.link = req.get("link") or self.link
                self.open_pty()
                self.record("replug", slave=self.slave_name)
            return {"ok": True, "slave": self.slave_name}
        if cmd == "xoff":
            return self.send_flow(XOFF, "xoff")
        if cmd == "xon":
            return self.send_flow(XON, "xon")
        if cmd == "rx_raw":
            with self.lock:
                data = bytes(self.rx_raw)
                if req.get("clear"):
                    self.rx_raw = bytearray()
            return {"ok": True, "hex": data.hex(), "length": len(data)}
        if cmd == "oracle":
            with self.events_lock:
                return {"ok": True, "events": list(self.events)}
        if cmd == "state":
            return {
                "ok": True,
                "profile": self.p,
                "facts": self.facts.as_dict(),
                "flash_crc32": f"0x{zlib.crc32(bytes(self.flash)):08x}",
                "stored": self.stored,
                "hung": self.hung,
                "plugged": self.plugged,
                "link": self.link,
                "rx_bytes": self.rx_total,
                "tx_bytes": self.tx_total,
                "xoff": self.xoff_sent,
                "rx_while_xoff": self.rx_while_xoff,
            }
        if cmd == "quit":
            threading.Thread(target=lambda: (time.sleep(0.05), self.shutdown()), daemon=True).start()
            return {"ok": True}
        return {"ok": False, "error": f"unknown control command: {cmd!r}"}

    def shutdown(self, *_):
        self.close_pty()
        try:
            os.remove(self.link + ".ctl")
        except OSError:
            pass
        os._exit(0)

    def run(self):
        threading.Thread(target=self.control_loop, args=(self.link + ".ctl",), daemon=True).start()
        if self.p["noise_ms"] > 0:
            threading.Thread(target=self.noise_loop, daemon=True).start()
        # Wait for the control socket so READY really means ready. Listening,
        # not merely existing: the file appears at bind(), and a client that
        # connected between bind() and listen() got ECONNREFUSED (gh #315).
        self.control_ready.wait(timeout=5)
        print("READY " + json.dumps({"link": self.link, "slave": self.slave_name,
                                     "control": self.link + ".ctl", "profile": self.p}), flush=True)
        while True:
            fd = self.master
            watch = [self.wake_r] + ([fd] if fd is not None else [])
            r, _, _ = select.select(watch, [], [], 0.2)
            if self.wake_r in r:
                os.read(self.wake_r, 64)
            if self.unplug_requested:
                self.unplug_requested = False
                self.close_pty()
                self.unplug_done.set()
                continue
            if fd is None or fd not in r:
                continue
            try:
                data = os.read(fd, 4096)
            except OSError:
                continue
            if data:
                self.feed(data)


COMMANDS = {
    "help": Device.cmd_help,
    "version": Device.cmd_version,
    "kernel version": Device.cmd_kernel_version,
    "kernel uptime": Device.cmd_kernel_uptime,
    "device list": Device.cmd_device_list,
    "sensor get": Device.cmd_sensor_get,
    "echo": Device.cmd_echo,
    "token": Device.cmd_token,
    "store": Device.cmd_store,
    "log": Device.cmd_log,
    "hexdump": Device.cmd_hexdump,
    "flash": Device.cmd_flash,
    "upload": Device.cmd_upload,
    "reboot": Device.cmd_reboot,
    "hang": Device.cmd_hang,
}


def build_profile(args):
    profile = dict(sample_profile(args.seed) if args.randomize else DEFAULT_PROFILE)
    profile["seed"] = args.seed
    if args.profile:
        text = args.profile
        if os.path.exists(text):
            with open(text, encoding="utf-8") as fh:
                text = fh.read()
        profile.update(json.loads(text))
    for key in ("prompt", "eol_out", "eol_in", "chunk", "byte_delay_ms", "response_delay_ms",
                "noise_ms", "boot_noise", "baud"):
        value = getattr(args, key)
        if value is not None:
            profile[key] = value
    if args.echo is not None:
        profile["echo"] = args.echo
    if args.start_hung:
        profile["start_hung"] = True
    unknown = set(profile) - set(DEFAULT_PROFILE)
    if unknown:
        raise SystemExit(f"fake-device: unknown profile keys: {sorted(unknown)}")
    if profile["eol_out"] not in EOLS:
        raise SystemExit(f"fake-device: eol_out must be one of {sorted(EOLS)}")
    if profile["eol_in"] not in ("any", "cr", "lf", "crlf"):
        raise SystemExit("fake-device: eol_in must be any|cr|lf|crlf")
    return profile


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("link", help="stable path to symlink to the pty slave")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--randomize", action="store_true", help="sample a quirk profile from the seed")
    ap.add_argument("--profile", help="JSON object, or a path to one, overriding profile keys")
    ap.add_argument("--oracle", help="also append oracle events to this JSONL file")
    ap.add_argument("--prompt")
    ap.add_argument("--eol-out", dest="eol_out", choices=sorted(EOLS))
    ap.add_argument("--eol-in", dest="eol_in", choices=["any", "cr", "lf", "crlf"])
    ap.add_argument("--echo", dest="echo", action="store_true", default=None)
    ap.add_argument("--no-echo", dest="echo", action="store_false")
    ap.add_argument("--chunk", type=int)
    ap.add_argument("--byte-delay-ms", dest="byte_delay_ms", type=int)
    ap.add_argument("--response-delay-ms", dest="response_delay_ms", type=int)
    ap.add_argument("--noise-ms", dest="noise_ms", type=int)
    ap.add_argument("--boot-noise", dest="boot_noise", type=int)
    ap.add_argument("--baud", type=int)
    ap.add_argument("--start-hung", dest="start_hung", action="store_true")
    args = ap.parse_args()

    device = Device(args.link, build_profile(args), oracle_path=args.oracle)
    signal.signal(signal.SIGTERM, device.shutdown)
    signal.signal(signal.SIGINT, device.shutdown)
    device.run()


if __name__ == "__main__":
    main()
