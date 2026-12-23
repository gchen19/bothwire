"""Reference solver through the `bothwire` CLI (gh #320).

Passes every task on 20 seeds against a debug build of `bothwire`, and runs on 5
seeds in the gating CI step after `cargo test`. A failure here is a CLI bug or
a bug in this file, not the oracle's: reference-raw passes the same tasks.

It runs the same playbook as reference-raw (solvers/playbook.py) over a link
whose bytes go through Bothwire instead of termios:

  open      bothwire direct <port> --baud N --background --standalone
            (BOTHWIRE_SOCKET_DIR points at a private temp dir, gh #262, so the
            trial's session is isolated from any other Bothwire on the host;
            the `Session: <id>` line on stdout names it)
  write     bothwire send --hex "<bytes>" --session <id>
  read      bothwire hex dump --json --session <id>   (rx entries, binary-safe;
            the text receive buffer would mangle hexdump bytes)
  set_baud  bothwire config update --baud N --session <id>   (find-baud; reopening
            the pty is not an option: TIOCEXCL clears only on the last close,
            and the fake device keeps its slave open, gh #219)
  break     bothwire break --session <id>

`bothwire receive --wait-for` would be the idiomatic way to wait for a prompt, but
the playbook decides completion itself (the prompt is unknown until found, and
log lines must be removed first), so the link only polls.

Without a bothwire binary (PATH, or `run.py --bothwire PATH`) every trial reports
`skipped`, not failed.
"""
import json
import os
import shutil
import subprocess
import tempfile
import time

from . import Solver, SolverSkipped
from . import playbook
from .shell import Shell


def find_bothwire(path=None):
    cand = path or shutil.which("bothwire")
    if cand and os.path.isfile(cand) and os.access(cand, os.X_OK):
        return os.path.abspath(cand)
    return None


class CliError(RuntimeError):
    pass


class CliLink:
    def __init__(self, bothwire, port, baud, sockdir, start_timeout=15.0):
        self.bothwire = bothwire
        self.env = dict(os.environ, BOTHWIRE_SOCKET_DIR=sockdir)
        self.consumed = 0
        self.calls = 0
        args = [bothwire, "direct", port, "--baud", str(baud or 115200), "--background", "--standalone"]
        self.proc = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     stdin=subprocess.DEVNULL, env=self.env, text=True)
        self.session = None
        deadline = time.monotonic() + start_timeout
        while time.monotonic() < deadline:
            line = self.proc.stdout.readline()
            if not line:
                break
            if line.startswith("Session:"):
                self.session = line.split(":", 1)[1].strip()
                break
        if not self.session:
            err = ""
            if self.proc.poll() is not None:
                err = self.proc.stderr.read()
            self.close()
            raise CliError(f"bothwire direct did not report a session: {err.strip()}")

    def cli(self, *args, timeout=15.0):
        self.calls += 1
        r = subprocess.run([self.bothwire, *args, "--session", self.session], env=self.env,
                           capture_output=True, text=True, timeout=timeout)
        if r.returncode != 0:
            raise CliError(f"bothwire {' '.join(args)}: {r.stderr.strip() or r.stdout.strip()}")
        return r.stdout

    def write(self, data):
        if data:
            self.cli("send", "--hex", " ".join(f"{b:02X}" for b in data))

    def _rx_stream(self):
        resp = json.loads(self.cli("hex", "dump", "--json"))
        out = bytearray()
        for e in resp.get("entries", []):
            if str(e.get("direction", "")).lower() not in ("rx", "received", "in"):
                continue
            out += bytes.fromhex(e.get("hex", ""))
        return bytes(out)

    def read(self, timeout):
        deadline = time.monotonic() + max(timeout, 0.0)
        while True:
            stream = self._rx_stream()
            if len(stream) > self.consumed:
                new = stream[self.consumed:]
                self.consumed = len(stream)
                return new
            if time.monotonic() >= deadline:
                return b""
            time.sleep(min(0.05, max(0.0, deadline - time.monotonic())))

    def set_baud(self, rate):
        self.cli("config", "update", "--baud", str(rate))

    def send_break(self):
        self.cli("break")

    def close(self):
        proc = getattr(self, "proc", None)
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()


class ReferenceCli(Solver):
    name = "reference-cli"
    arm = "reference"

    def available(self):
        if find_bothwire(self.options.get("bothwire")):
            return True, ""
        return False, "no bothwire binary on PATH (pass --bothwire PATH); reference-cli needs a built bothwire"

    def solve(self, task, ports, baud, prompt_text):
        bothwire = find_bothwire(self.options.get("bothwire"))
        if not bothwire:
            raise SolverSkipped(self.available()[1])
        sockdir = tempfile.mkdtemp(prefix="bnc.", dir="/tmp")
        links, shells = [], []
        try:
            for i, (port, rate) in enumerate(zip(ports, baud)):
                link = CliLink(bothwire, port, rate, sockdir)
                links.append(link)
                shells.append(Shell(link, name=f"port{i}"))
            return playbook.solve(task, shells)
        finally:
            self.meta["retries"] = sum(s.retries for s in shells)
            self.meta["tool_calls"] = sum(link.calls for link in links)
            self.meta["notes"] = {"commands": sum(s.commands for s in shells)}
            for link in links:
                link.close()
            shutil.rmtree(sockdir, ignore_errors=True)
