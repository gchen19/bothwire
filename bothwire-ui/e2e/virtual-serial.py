#!/usr/bin/env python3
"""Create a virtual serial port for E2E tests, optionally with a talking device.

Opens a pseudo-terminal pair and symlinks the slave side to a stable path
(argv[1], default /tmp/bothwire-e2e-tty) so the app can open it like a real
serial device. Holds the master open and drains it so writes never block,
and keeps running until terminated. The harness sets BOTHWIRE_EXTRA_PORTS to
the symlink path so it appears in the app's port list.

With `--scenario FILE` the same process also *writes* to the master, so the
port behaves like a device that transmits (gh #281). Without it, behaviour is
byte-for-byte what it always was — the pool in scripts/e2e.sh relies on that.

Playback lives here rather than in a second process because the master fd has
exactly one owner; a separate writer would need it passed across a process
boundary for no benefit.

    virtual-serial.py /tmp/tty --scenario ../scenarios/nmea.scn
    virtual-serial.py /tmp/tty --scenario ../scenarios/chatty.scn --rate 9600

Scenario format (see scenarios/README.md):
    # comment          ignored
    @rate 4800         bytes/sec, pacing writes; overridden by --rate
    @repeat            loop back to this point at EOF
    @delay 250         sleep milliseconds
    >text              emit text + CRLF
    @hex 01 03 ..      emit raw bytes

No external dependencies (stdlib only) and no privileges required.
"""
import argparse
import os
import pty
import select
import signal
import sys
import threading
import time

parser = argparse.ArgumentParser(add_help=True)
parser.add_argument("link", nargs="?", default="/tmp/bothwire-e2e-tty")
parser.add_argument("--scenario", help="scenario file to play into the port")
parser.add_argument("--rate", type=int, help="bytes/sec, overriding the scenario's @rate")
parser.add_argument("--no-repeat", action="store_true", help="play once and stop")
args = parser.parse_args()

link = args.link

master, slave = pty.openpty()
slave_name = os.ttyname(slave)

# Put the pty in raw mode. A fresh pty is canonical with input/output post-
# processing on, which rewrites bytes: ICRNL turns a written 0x0D into 0x0A, and
# canonical mode holds data until a newline. That is invisible for text, and
# corrupts binary — a Modbus RTU frame containing 0x0D or 0x0A would arrive
# altered, and CRC validation would fail for a reason that looks like the
# scenario's fault (gh #281). Bothwire itself sets raw mode when it opens the
# port, so this only matters for the writer side and for anything else reading
# the port, but getting it wrong here would waste someone's afternoon.
try:
    import termios, tty
    tty.setraw(master)
    tty.setraw(slave)
except Exception as exc:  # pragma: no cover - platform without termios
    print(f"could not set raw mode: {exc}", file=sys.stderr)

# Point the stable link at the freshly created slave device.
try:
    if os.path.islink(link) or os.path.exists(link):
        os.remove(link)
except OSError:
    pass
os.symlink(slave_name, link)
print(f"virtual serial port ready: {link} -> {slave_name}", flush=True)


def cleanup(*_):
    try:
        os.remove(link)
    except OSError:
        pass
    os._exit(0)


signal.signal(signal.SIGTERM, cleanup)
signal.signal(signal.SIGINT, cleanup)

def parse_scenario(path):
    """Return (steps, rate, repeat_at). Steps are ("bytes", b) or ("delay", ms)."""
    steps, rate, repeat_at = [], 9600, None
    for raw in open(path, encoding="utf-8").read().splitlines():
        line = raw.rstrip("\n")
        if not line or line.lstrip().startswith("#"):
            continue
        if line.startswith("@rate "):
            rate = int(line[6:].strip())
        elif line.startswith("@delay "):
            steps.append(("delay", int(line[7:].strip())))
        elif line.startswith("@hex "):
            steps.append(("bytes", bytes(int(x, 16) for x in line[5:].split())))
        elif line == "@repeat":
            repeat_at = len(steps)
        elif line.startswith(">"):
            # CRLF: what a serial device actually terminates lines with, and what
            # the decoders' framing expects.
            steps.append(("bytes", line[1:].encode("utf-8") + b"\r\n"))
        else:
            print(f"scenario: ignoring unrecognised line: {line!r}", file=sys.stderr)
    return steps, rate, repeat_at


def play(fd, path, rate_override, once):
    steps, rate, repeat_at = parse_scenario(path)
    if rate_override:
        rate = rate_override
    if not steps:
        print(f"scenario {path} has no steps", file=sys.stderr)
        return
    print(f"playing {path}: {len(steps)} steps at {rate} B/s"
          + ("" if repeat_at is None or once else f", repeating from step {repeat_at}"),
          flush=True)
    i = 0
    while True:
        if i >= len(steps):
            if once or repeat_at is None:
                return
            i = repeat_at
            continue
        kind, value = steps[i]
        i += 1
        if kind == "delay":
            time.sleep(value / 1000.0)
            continue
        try:
            os.write(fd, value)
        except OSError:
            return  # the other side went away
        # Pace to the requested rate. Writing a pty is instant, so without this
        # a "4800 baud" GPS would deliver a day of sentences in a millisecond.
        if rate > 0:
            time.sleep(len(value) / rate)


if args.scenario:
    threading.Thread(
        target=play,
        args=(master, args.scenario, args.rate, args.no_repeat),
        daemon=True,
    ).start()

# Drain the master so the app's writes (if any) never fill the buffer.
while True:
    r, _, _ = select.select([master], [], [], 1.0)
    if master in r:
        try:
            if not os.read(master, 4096):
                break
        except OSError:
            break
