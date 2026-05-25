#!/usr/bin/env python3
"""Create a virtual serial port for E2E tests.

Opens a pseudo-terminal pair and symlinks the slave side to a stable path
(argv[1], default /tmp/binate-e2e-tty) so the app can open it like a real
serial device. Holds the master open and drains it so writes never block,
and keeps running until terminated. The harness sets BINATE_EXTRA_PORTS to
the symlink path so it appears in the app's port list.

No external dependencies (stdlib only) and no privileges required.
"""
import os
import pty
import select
import signal
import sys

link = sys.argv[1] if len(sys.argv) > 1 else "/tmp/binate-e2e-tty"

master, slave = pty.openpty()
slave_name = os.ttyname(slave)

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

# Drain the master so the app's writes (if any) never fill the buffer.
while True:
    r, _, _ = select.select([master], [], [], 1.0)
    if master in r:
        try:
            if not os.read(master, 4096):
                break
        except OSError:
            break
