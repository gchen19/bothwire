"""Reference solver on the raw pty: os + termios + tty only (gh #320).

This stands in for the "pyserial" reference solver that #320 asks for. The
harness is stdlib-only and pyserial is not installed (and must not be), so this
does exactly what a careful pyserial script does -- open the port, set raw 8N1
at a rate, write bytes, read with a timeout, send Ctrl-C -- with termios
directly. #321's arm B (an agent with Bash + Python) will have real pyserial
preinstalled; this solver only proves that every task is solvable through a
plain serial port and that the oracle grades a correct solution as correct.

It is robust to every quirk the fake device samples: output line endings,
input line endings, echo, chunked and slow output, log spam (also mid-echo),
boot noise, response delays, a baud search for find-baud, Ctrl-C for a hung
shell, and binary framing (BEGIN n / n raw bytes / END) read from raw bytes.
See shell.py for how.
"""
import os
import select
import termios
import tty

from . import Solver
from . import playbook
from .shell import Shell


class LinkClosed(OSError):
    pass


class RawLink:
    """A serial port opened the way pyserial opens one: raw, 8N1, non-blocking."""

    def __init__(self, path, baud=None):
        self.path = path
        self.fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        tty.setraw(self.fd)
        if baud:
            self.set_baud(baud)

    def set_baud(self, baud):
        speed = getattr(termios, f"B{baud}", None)
        if speed is None:
            raise ValueError(f"termios has no B{baud}")
        attrs = termios.tcgetattr(self.fd)
        attrs[4] = attrs[5] = speed
        termios.tcsetattr(self.fd, termios.TCSANOW, attrs)

    def write(self, data):
        view = memoryview(data)
        while view:
            try:
                n = os.write(self.fd, view)
                view = view[n:]
            except BlockingIOError:
                select.select([], [self.fd], [], 0.05)

    def read(self, timeout):
        r, _, _ = select.select([self.fd], [], [], timeout)
        if not r:
            return b""
        try:
            data = os.read(self.fd, 65536)
        except BlockingIOError:
            return b""
        if data == b"":
            raise LinkClosed(f"{self.path}: hung up")
        return data

    def send_break(self):
        termios.tcsendbreak(self.fd, 0)

    def close(self):
        if self.fd is not None:
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.fd = None


class ReferenceRaw(Solver):
    name = "reference-raw"
    arm = "reference"

    def solve(self, task, ports, baud, prompt_text):
        links, shells = [], []
        try:
            for i, (port, rate) in enumerate(zip(ports, baud)):
                link = RawLink(port, rate)
                links.append(link)
                shells.append(Shell(link, name=f"port{i}"))
            return playbook.solve(task, shells)
        finally:
            self.meta["retries"] = sum(s.retries for s in shells)
            self.meta["notes"] = {"commands": sum(s.commands for s in shells)}
            for link in links:
                link.close()
