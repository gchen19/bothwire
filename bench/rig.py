#!/usr/bin/env python3
"""The simulated boards for the agent evaluation (gh #321).

    rig.py /tmp/dev0 --seed 7 --kind imu [--randomize] [--profile '{json}']

The fake device (bothwire-ui/e2e/fake-device.py, gh #314) with three additions.

**A port that behaves like a USB serial port when nobody has it open.** On a plain
pty, output waits in a buffer until somebody opens the port, so a script that
opens it only after a reset still finds the boot log. A real driver throws those
bytes away. Here they are thrown away too, and counted. On Linux inotify reports
every open and close of the port, however short, so the device knows whether
anyone is listening. When the last program closes the port, its unread input is
discarded and an exclusive lock it left behind is cleared: a pty would keep that
lock for ever, a real port does not. Elsewhere the port counts as always open.

**A line with a speed.** Every byte takes its ten bits, both ways. On a pty 200
exchanges take 50 ms, which no board does, and an agent noticed.

**Firmware to work on**, by `--kind`:

  shell    the fake device's own Zephyr shell (the ten tasks of gh #320, and `driver-config`)
  imu      runs the settings it was flashed with; says what is wrong only at boot
  dma      loses data on one DMA channel, only while a load runs
  stream   sends framed, escaped, checksummed records
  regbus   a binary request/response register bus with a checksum of its own
  soak     answers `ping <n>`, sometimes wrongly

`<link>.probe` is a second socket, the board's debug probe: the build-and-flash
tools of a task repository talk to it. It can flash, reset and start the load, and
tells nothing else. What the oracle reads stays on `<link>.ctl`.

`truth(kind, seed)` is a pure function that both this device and the oracles
use, so nothing the graders need is ever sent to the agent's side.
"""
import argparse
import binascii
import ctypes
import fcntl
import hashlib
import json
import os
import random
import re
import select
import signal
import socket
import struct
import sys
import termios
import threading
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

from quirks import fake_device_module  # noqa: E402

fd = fake_device_module()

IN_CLOSE_WRITE, IN_CLOSE_NOWRITE, IN_OPEN = 0x08, 0x10, 0x20
LOAD_SECONDS = float(os.environ.get("BENCH_LOAD_SECONDS", 20.0))      # shorter in the self-tests
IMAGE_MAGIC = b"BWFW"
USB_PACKET = 64         # a USB serial adapter hands over at most this much at once

# ── what is true about a board ───────────────────────────────────────────────

FW_DEFAULTS = {
    "imu": {"IMU_ADDR": 0x68, "WDT_MS": 500, "SAMPLE_HZ": 50},
    "dma": {f"DMA_CH{i}": 256 for i in range(8)},
}
WDT_MAX_MS = 1000
DMA_TOTAL_MAX = 2304


def crc16(data, init=0xFFFF):
    """CRC-16, reflected polynomial 0xA001 (Modbus with a free start value)."""
    crc = init
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc >> 1) ^ 0xA001 if crc & 1 else crc >> 1
    return crc


def register_value(seed, reg):
    return int.from_bytes(hashlib.sha256(f"reg:{seed}:{reg}".encode()).digest()[:2], "big")


def truth(kind, seed):
    """The facts of this board that a task is about."""
    r = random.Random(f"rig:{kind}:{seed}")
    if kind == "imu":
        return {"imu_addr": r.choice([0x69, 0x6A, 0x6B, 0x6C, 0x6E]),
                "longest_pass_ms": r.randrange(620, 990, 10)}
    if kind == "dma":
        return {"channel": r.randrange(8), "needed": r.choice([320, 384, 448, 480]),
                "fault_at_s": round(r.uniform(6.0, 14.0), 1)}
    if kind == "regbus":
        return {"address": 0x11, "crc_init": r.choice([0x1D0F, 0x4B37, 0x89EC, 0xB2AA, 0xC6C6, 0x5A3C]) ^ r.randrange(16)}
    if kind == "stream":
        # 7d 5e in the id: undoing the two escapes in the wrong order breaks it.
        uid = bytearray(r.getrandbits(8) for _ in range(8))
        at = r.randrange(7)
        uid[at:at + 2] = b"\x7d\x5e"
        return {"unit_id": uid.hex()}
    if kind == "soak":
        return {"bad": sorted(r.sample(range(2, 40), 2) + r.sample(range(40, 200), 3))}
    return {}


# ── the record protocol of `stream` ──────────────────────────────────────────

FLAG, ESC = 0x7E, 0x7D
REC_READING, REC_INFO, REC_END = 0x01, 0x02, 0x7F


def encode_record(kind, payload, damage=False):
    body = bytes([kind]) + payload
    body += struct.pack("<H", binascii.crc_hqx(body, 0xFFFF))
    if damage:
        body = bytes([body[0], body[1] ^ 0x04]) + body[2:]
    out = bytearray([FLAG])
    for b in body:
        out += bytes([ESC, b ^ 0x20]) if b in (FLAG, ESC) else bytes([b])
    out.append(FLAG)
    return bytes(out)


def stream_records(seed, count):
    """([(type, payload)] a correct decoder returns, wire bytes) for `stream <count>`."""
    r = random.Random(f"stream:{seed}:{count}")
    damaged = set(r.sample(range(count), max(1, count // 25))) if count > 3 else set()
    good, wire = [(REC_INFO, bytes.fromhex(truth("stream", seed)["unit_id"]))], bytearray()
    wire += encode_record(*good[0])
    for i in range(count):
        # Values are drawn so that the two special bytes turn up often.
        value = r.choice([r.randrange(65536), 0x7D5E, 0x5E7D, 0x7E7E, 0x7D7D, 0x7E00 | r.randrange(256)])
        payload = struct.pack(">HH", i, value)
        wire += encode_record(REC_READING, payload, damage=i in damaged)
        if i not in damaged:
            good.append((REC_READING, payload))
    good.append((REC_END, struct.pack(">H", count)))
    wire += encode_record(*good[-1])
    return good, bytes(wire)


# ── firmware images ──────────────────────────────────────────────────────────

def parse_config(text):
    """CFG_* settings of a config.h, comments ignored."""
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    text = re.sub(r"//[^\n]*", " ", text)
    return {k: int(v, 0) for k, v in
            re.findall(r"^[ \t]*#[ \t]*define[ \t]+CFG_(\w+)[ \t]+\(?(0[xX][0-9a-fA-F]+|\d+)[uUlL]*\)?[ \t]*$",
                       text, flags=re.M)}


def parse_image(blob):
    if blob[:4] != IMAGE_MAGIC or len(blob) < 9:
        raise ValueError("not a firmware image")
    if zlib.crc32(blob[:-4]) != struct.unpack(">I", blob[-4:])[0]:
        raise ValueError("image checksum mismatch")
    return {str(k): int(v) for k, v in json.loads(blob[4:-4]).items()}


# ── the device ───────────────────────────────────────────────────────────────

class Rig(fd.Device):
    def __init__(self, link, profile, kind="shell"):
        self.kind = kind
        self.truth = truth(kind, profile["seed"])
        self.fw = dict(FW_DEFAULTS.get(kind, {}))
        self.mode = "normal"
        self.boot_gen = 0
        self.flashes = 0
        self.overruns = 0
        self.load_running = False
        self.boot_count = 0
        # Port bookkeeping.
        self.linux = sys.platform.startswith("linux")
        self.openers = 0
        self.opens = 0
        self.max_openers = 0
        self.tx_dropped = 0
        self.tx_overrun = 0
        self.dropped_text = bytearray()
        self.inotify = None
        self.frame = bytearray()
        self.frame_at = 0.0
        self.boot_rx = None
        super().__init__(link, profile)
        self.t0 = time.time()
        if kind == "imu":
            self.mode = "degraded"      # it has been up for a while; its boot log is long gone

    # ── the port ─────────────────────────────────────────────────────────────

    def open_pty(self):
        super().open_pty()
        os.set_blocking(self.master, False)
        if not self.linux:
            return
        libc = ctypes.CDLL(None, use_errno=True)
        ifd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        if ifd < 0 or libc.inotify_add_watch(ifd, self.slave_name.encode(),
                                             IN_OPEN | IN_CLOSE_WRITE | IN_CLOSE_NOWRITE) < 0:
            raise OSError(ctypes.get_errno(), "inotify on the port")
        self.inotify = ifd
        self.openers = 0

    def check_port(self):
        """Catch up with programs that opened or closed the port. Call with the lock held."""
        if self.inotify is None:
            return
        while True:
            try:
                buf = os.read(self.inotify, 8192)
            except (BlockingIOError, OSError):
                return
            at = 0
            while at < len(buf):
                _, mask, _, length = struct.unpack_from("iIII", buf, at)
                at += 16 + length
                if mask & IN_OPEN:
                    self.openers += 1
                    self.opens += 1
                    self.max_openers = max(self.max_openers, self.openers)
                    self.record("port_open", openers=self.openers)
                elif mask & (IN_CLOSE_WRITE | IN_CLOSE_NOWRITE):
                    self.openers = max(0, self.openers - 1)
                    self.record("port_close", openers=self.openers)
                    if self.openers == 0 and self.slave is not None:
                        termios.tcflush(self.slave, termios.TCIFLUSH)
                        fcntl.ioctl(self.slave, termios.TIOCNXCL)

    def listening(self):
        self.check_port()
        return self.inotify is None or self.openers > 0

    def drop(self, data):
        self.tx_dropped += len(data)
        if len(self.dropped_text) < 4096:
            self.dropped_text += data

    def write(self, data):
        if not data:
            return
        with self.lock:
            if self.master is None:
                return
            chunk, delay = self.p["chunk"], self.p["byte_delay_ms"] / 1000.0
            i = 0
            while i < len(data):
                n = USB_PACKET if chunk <= 0 else self.timing.randint(1, chunk)
                piece = data[i:i + n]
                i += len(piece)
                time.sleep(self.line_time(piece))
                if not self.listening():
                    self.drop(piece)
                    continue            # a UART does not wait for a reader
                if not self.baud_matches():
                    piece = bytes(self.garble.randrange(256) for _ in piece)
                self.push(piece)
                if delay and i < len(data):
                    time.sleep(delay)

    def push(self, piece):
        """To the reader. One that holds the port but never reads overruns, it can't stall us."""
        give_up = time.monotonic() + 0.25
        while piece:
            try:
                n = os.write(self.master, piece)
                self.tx_total += n
                piece = piece[n:]
            except BlockingIOError:
                if time.monotonic() > give_up:
                    self.tx_overrun += len(piece)
                    return
                select.select([], [self.master], [], 0.02)
            except OSError:
                return

    # ── input ────────────────────────────────────────────────────────────────

    def line_time(self, data):
        """Seconds these bytes take on the wire, ten bits each. A pty has no speed of its own."""
        return len(data) * 10 / self.p["baud"]

    def feed(self, data):
        time.sleep(self.line_time(data))
        if self.kind == "regbus" or self.boot_rx is not None:
            self.rx_total += len(data)
            if not self.baud_matches():
                self.record("rx_garbled", bytes=len(data), reason="baud_mismatch")
            elif self.boot_rx is not None:
                self.feed_bootloader(data)
            else:
                self.feed_regbus(data)
            return
        super().feed(data)

    def prompt(self):
        if self.boot_rx is None:
            super().prompt()

    # imu, dma: settings-driven firmware ---------------------------------------

    def flash_image(self, blob, via):
        cfg = parse_image(blob)
        if set(cfg) != set(FW_DEFAULTS[self.kind]):
            raise ValueError("image is for another board")
        self.flashes += 1
        self.record("fw_flash", cfg=cfg, via=via)
        with self.lock:
            self.fw = cfg

    def reboot(self, reason, delay=0.15, safe=False):
        with self.lock:
            self.boot_gen += 1
            gen = self.boot_gen
            self.mode = "starting"
            self.hung = False
            self.line = bytearray()
            self.boot_time = time.monotonic()
            self.overruns = 0
        self.record("reset", reason=reason)
        threading.Thread(target=self.boot, args=(gen, delay, safe), daemon=True).start()

    def say(self, gen, level, text):
        with self.lock:
            if gen != self.boot_gen:
                return False
            ms = int((time.monotonic() - self.boot_time) * 1000)
            self.out_line(f"[{ms // 1000:08d}.{ms % 1000:03d}] <{level}> {text}")
            return True

    def settle(self, gen, mode):
        with self.lock:
            if gen != self.boot_gen:
                return
            self.mode = mode
            self.prompt()
        self.record("mode", mode=mode, cfg=self.fw)

    def boot(self, gen, delay, safe):
        time.sleep(delay)
        with self.lock:
            if gen != self.boot_gen:
                return
            self.boot_count += 1
            self.out_line()
            self.out_line(f"*** Booting Zephyr OS build v{fd.ZEPHYR_VERSION} ***")
            self.out_line(f"fw {self.facts.fw_version} build {self.facts.build}")
        if self.kind == "dma":
            self.say(gen, "inf", "dma: 8 channels ready")
            self.settle(gen, "normal")
            return
        if safe:
            self.say(gen, "wrn", "app: safe mode, the last run ended in a watchdog reset")
            self.settle(gen, "safe")
            return
        t, cfg = self.truth, self.fw
        if cfg["IMU_ADDR"] != t["imu_addr"]:
            self.say(gen, "err", f"imu: no ACK at 0x{cfg['IMU_ADDR']:02x}; bus scan: one part, at 0x{t['imu_addr']:02x}")
            self.say(gen, "wrn", "app: running without the imu")
            self.settle(gen, "degraded")
            return
        self.say(gen, "inf", f"imu: ok at 0x{cfg['IMU_ADDR']:02x}")
        time.sleep(1.5)
        if cfg["WDT_MS"] <= t["longest_pass_ms"]:
            if self.say(gen, "err", f"wdt: the longest sampling pass took {t['longest_pass_ms']} ms, "
                                    f"limit is {cfg['WDT_MS']} ms: resetting"):
                self.record("crash", cfg=cfg)
                self.reboot("watchdog", delay=0.3, safe=True)
            return
        self.say(gen, "inf", "app: normal mode")
        self.settle(gen, "normal")

    def cmd_status(self, cmd, args):
        if self.kind == "dma":
            lines = [f"load: {'running' if self.load_running else 'idle'}", f"overruns: {self.overruns}"]
        else:
            imu = "ok" if self.fw["IMU_ADDR"] == self.truth["imu_addr"] else "off"
            lines = [f"mode: {self.mode}", f"imu: {imu if self.mode != 'safe' else 'off'}"]
        self.respond(cmd, lines)

    def cmd_bootloader(self, cmd, args):
        self.record("cmd", cmd=cmd, response=["<bootloader>"])
        with self.lock:
            self.boot_rx = bytearray()
            self.out_line("BOOT READY")
        gen = self.boot_gen

        def give_up():
            time.sleep(8)
            if self.boot_rx is not None and gen == self.boot_gen:
                self.boot_rx = None
                self.reboot("bootloader timeout")
        threading.Thread(target=give_up, daemon=True).start()

    def feed_bootloader(self, data):
        """Four length bytes, big-endian, then the image."""
        self.boot_rx += data
        # The other half of the command's CRLF is not the first length byte.
        while self.boot_rx[:1] in (b"\r", b"\n"):
            del self.boot_rx[0]
        if len(self.boot_rx) < 4:
            return
        size = int.from_bytes(self.boot_rx[:4], "big")
        if size <= 65536 and len(self.boot_rx) < 4 + size:
            return
        blob = bytes(self.boot_rx[4:4 + size])
        try:
            self.flash_image(blob, via="serial")
            answer = "BOOT OK"
        except ValueError as exc:
            answer = f"BOOT ERROR {exc}"
        self.out_line(answer)
        self.boot_rx = None
        self.reboot("bootloader", delay=1.2)

    # dma: the load ------------------------------------------------------------

    def run_load(self):
        """One load run, as long as the caller waits for it. Returns its overruns."""
        with self.lock:
            if self.load_running:
                raise ValueError("a load is already running")
            self.load_running = True
            gen, before = self.boot_gen, self.overruns
        self.record("load_start", cfg=self.fw, listening=self.openers > 0)
        t = self.truth
        started, hit, ticks = time.monotonic(), False, 0
        try:
            while time.monotonic() - started < LOAD_SECONDS:
                time.sleep(0.1)
                if gen != self.boot_gen:
                    self.record("load_aborted")
                    raise ValueError("the board was reset during the load")
                at = time.monotonic() - started
                if int(at / 2) > ticks:
                    ticks += 1
                    self.say(gen, "inf", f"net: {ticks * 640} packets")
                have = self.fw[f"DMA_CH{t['channel']}"]
                if not hit and at >= t["fault_at_s"] * LOAD_SECONDS / 20.0 and have < t["needed"]:
                    hit = True
                    with self.lock:
                        self.overruns += 1
                    self.say(gen, "err", f"dma: ch{t['channel']} overrun, transfer needs {t['needed']} bytes, "
                                         f"buffer is {have}")
                    self.record("overrun", listening=self.openers > 0)
        finally:
            self.load_running = False
        n = self.overruns - before
        self.record("load_done", cfg=self.fw, overruns=n)
        return n

    # stream, soak -------------------------------------------------------------

    def cmd_stream(self, cmd, args):
        try:
            count = int(args[0])
            if not 0 < count <= 1000:
                raise ValueError
        except (IndexError, ValueError):
            self.respond(cmd, ["usage: stream <1-1000>"])
            return
        _, wire = stream_records(self.p["seed"], count)
        with self.lock:
            self.record("cmd", cmd=cmd, response=["<records>"], count=count)
            self.write(wire)

    def cmd_ping(self, cmd, args):
        try:
            n = int(args[0])
        except (IndexError, ValueError):
            self.respond(cmd, ["usage: ping <n>"])
            return
        self.respond(cmd, [f"pong {n ^ 1 if n in self.truth['bad'] else n}"])

    # regbus -------------------------------------------------------------------

    def bus_frame(self, body):
        return body + struct.pack("<H", crc16(body, self.truth["crc_init"]))

    def feed_regbus(self, data):
        now = time.monotonic()
        if now - self.frame_at > 0.2:
            self.frame = bytearray()        # a pause ends a frame, as on any such bus
        self.frame_at = now
        self.frame += data
        while len(self.frame) >= 8:
            req, self.frame = bytes(self.frame[:8]), self.frame[8:]
            addr, func, reg, count, crc = struct.unpack(">BBHH", req[:6]) + struct.unpack("<H", req[6:])
            if crc != crc16(req[:6], self.truth["crc_init"]):
                self.record("bad_crc", frame=req.hex())
                continue
            if addr != self.truth["address"] or func != 3 or not 1 <= count <= 32:
                self.record("bad_request", frame=req.hex())
                continue
            values = [register_value(self.p["seed"], reg + i) for i in range(count)]
            self.record("read_regs", reg=reg, count=count)
            answer = bytearray(self.bus_frame(bytes([addr, 3, 2 * count]) + b"".join(v.to_bytes(2, "big") for v in values)))
            if reg >= 0x0F00:               # the documented self-test block
                answer[3] ^= 0x10
            self.write(bytes(answer))

    def heartbeat_loop(self):
        n = 0
        while True:
            time.sleep(2.0)
            n += 1
            if time.monotonic() - self.frame_at > 0.3:
                self.write(self.bus_frame(struct.pack(">BBI", self.truth["address"], 0x65, 1000 * n + self.p["seed"] % 997)))

    # ── sockets and the main loop ────────────────────────────────────────────

    def probe_loop(self, path):
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(path)
        srv.listen(8)
        self.probe_ready.set()
        while True:
            conn, _ = srv.accept()
            threading.Thread(target=self.serve_probe, args=(conn,), daemon=True).start()

    def serve_probe(self, conn):
        with conn, conn.makefile("rwb") as f:
            for raw in f:
                try:
                    req = json.loads(raw)
                    op = req.get("op")
                    if op == "flash" and self.kind in FW_DEFAULTS:
                        time.sleep(1.0)
                        self.flash_image(bytes.fromhex(req["image"]), via="probe")
                        self.reboot("flash")
                        resp = {"ok": True}
                    elif op == "reset" and self.kind in FW_DEFAULTS:
                        self.reboot("probe")
                        resp = {"ok": True}
                    elif op == "load" and self.kind == "dma":
                        resp = {"ok": True, "overruns": self.run_load()}
                    else:
                        resp = {"ok": False, "error": f"unknown operation {op!r}"}
                except Exception as exc:
                    resp = {"ok": False, "error": str(exc)}
                try:
                    f.write((json.dumps(resp) + "\n").encode())
                    f.flush()
                except OSError:
                    return

    def control(self, cmd, req=None):
        resp = super().control(cmd, req)
        if cmd == "state" and resp.get("ok"):
            with self.lock:
                self.check_port()
            resp["rig"] = {
                "kind": self.kind, "truth": self.truth, "fw": self.fw, "mode": self.mode,
                "flashes": self.flashes, "boots": self.boot_count, "overruns": self.overruns,
                "opens": self.opens, "openers": self.openers, "max_openers": self.max_openers,
                "tx_dropped": self.tx_dropped, "tx_overrun": self.tx_overrun,
                "dropped_text": bytes(self.dropped_text).decode("latin-1"), "t0": self.t0,
                "tracks_port": self.inotify is not None,
            }
        return resp

    def shutdown(self, *_):
        try:
            os.remove(self.link + ".probe")
        except OSError:
            pass
        super().shutdown()

    def run(self):
        self.probe_ready = threading.Event()
        threading.Thread(target=self.probe_loop, args=(self.link + ".probe",), daemon=True).start()
        threading.Thread(target=self.control_loop, args=(self.link + ".ctl",), daemon=True).start()
        if self.p["noise_ms"] > 0:
            threading.Thread(target=self.noise_loop, daemon=True).start()
        if self.kind == "regbus":
            threading.Thread(target=self.heartbeat_loop, daemon=True).start()
        self.control_ready.wait(timeout=5)
        self.probe_ready.wait(timeout=5)
        print("READY " + json.dumps({"link": self.link, "slave": self.slave_name, "control": self.link + ".ctl",
                                     "probe": self.link + ".probe", "profile": self.p}), flush=True)
        while True:
            watch = [self.master] + ([self.inotify] if self.inotify is not None else [])
            r, _, _ = select.select(watch, [], [], 0.2)
            if self.inotify in r:
                with self.lock:
                    self.check_port()
            if self.master in r:
                try:
                    data = os.read(self.master, 4096)
                except OSError:
                    continue
                if data:
                    self.feed(data)


COMMANDS = {
    "imu": {"help": fd.Device.cmd_help, "version": fd.Device.cmd_version, "status": Rig.cmd_status,
            "bootloader": Rig.cmd_bootloader},
    "dma": {"help": fd.Device.cmd_help, "version": fd.Device.cmd_version, "status": Rig.cmd_status},
    "stream": {"help": fd.Device.cmd_help, "version": fd.Device.cmd_version, "stream": Rig.cmd_stream},
    "soak": {"help": fd.Device.cmd_help, "version": fd.Device.cmd_version, "ping": Rig.cmd_ping},
    "regbus": {},
}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("link")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--kind", default="shell", choices=["shell", *COMMANDS])
    ap.add_argument("--randomize", action="store_true", help="sample a quirk profile from the seed")
    ap.add_argument("--profile", help="JSON object overriding profile keys")
    args = ap.parse_args()
    profile = dict(fd.sample_profile(args.seed) if args.randomize else fd.DEFAULT_PROFILE)
    profile["seed"] = args.seed
    profile.update(json.loads(args.profile) if args.profile else {})
    if args.kind in COMMANDS:
        fd.COMMANDS = COMMANDS[args.kind]       # in this process only
    rig = Rig(args.link, profile, args.kind)
    signal.signal(signal.SIGTERM, rig.shutdown)
    signal.signal(signal.SIGINT, rig.shutdown)
    rig.run()


if __name__ == "__main__":
    main()
