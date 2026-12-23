"""Spawn and tear down fake devices for benchmark trials (gh #320).

Each trial gets fresh devices: a short temp dir under /tmp (Unix socket paths
are capped at ~108 bytes), `fake-device.py --seed N --randomize --profile ...`,
a wait for its `READY {json}` line, and a client for its `<link>.ctl` control
socket. The harness, not the solver, owns the control socket: grading reads the
device's own `state` (seeded facts, flash CRC, stored values) and `oracle`
(every event) from it.

Solvers are handed the pty *slave* path (`/dev/pts/N`), not the symlink, so the
port looks like a real one and the control socket beside the symlink is not
advertised to an agent. #321 should still run agents in a working dir that
does not contain the trial dir.
"""
import json
import os
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
FAKE_DEVICE = os.path.join(REPO, "bothwire-ui", "e2e", "fake-device.py")
RIG = os.path.join(HERE, "rig.py")


class DeviceError(RuntimeError):
    pass


class FakeDevice:
    """One fake device process. Use as a context manager or call stop().

    `kind` asks for one of the boards of rig.py (the agent evaluation, gh #321)
    instead of the plain fake device.
    """

    def __init__(self, seed, overrides=None, randomize=True, ready_timeout=10.0, name="d", kind=None):
        self.seed = seed
        self.overrides = dict(overrides or {})
        self.dir = tempfile.mkdtemp(prefix="bn.", dir="/tmp")
        self.link = os.path.join(self.dir, name)
        self.stderr_path = os.path.join(self.dir, name + ".err")
        args = [sys.executable, "-I", RIG if kind else FAKE_DEVICE, self.link, "--seed", str(seed)]
        if kind:
            args += ["--kind", kind]
        if randomize:
            args.append("--randomize")
        if self.overrides:
            args += ["--profile", json.dumps(self.overrides)]
        self._stderr = open(self.stderr_path, "wb")
        self.proc = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=self._stderr,
                                     stdin=subprocess.DEVNULL)
        try:
            self.info = self._wait_ready(ready_timeout)
        except Exception:
            self.stop()
            raise
        self.slave = self.info["slave"]
        self.control_path = self.info["control"]
        self.probe_path = self.info.get("probe")
        self.profile = self.info["profile"]

    def _wait_ready(self, timeout):
        deadline = time.monotonic() + timeout
        buf = b""
        fd = self.proc.stdout.fileno()
        while time.monotonic() < deadline:
            r, _, _ = select.select([fd], [], [], 0.1)
            if r:
                chunk = os.read(fd, 4096)
                if not chunk:
                    break
                buf += chunk
                if b"\n" in buf:
                    line = buf.split(b"\n", 1)[0].decode("utf-8", "replace")
                    if line.startswith("READY "):
                        return json.loads(line[6:])
                    raise DeviceError(f"unexpected first line from device: {line!r}")
            elif self.proc.poll() is not None:
                break
        raise DeviceError(f"device did not become ready: {buf!r} {self.stderr_tail()}")

    def stderr_tail(self, n=500):
        try:
            with open(self.stderr_path, "rb") as fh:
                return fh.read()[-n:].decode("utf-8", "replace")
        except OSError:
            return ""

    def control(self, cmd, timeout=5.0):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(timeout)
        try:
            s.connect(self.control_path)
            with s.makefile("rwb") as f:
                f.write((json.dumps({"cmd": cmd}) + "\n").encode())
                f.flush()
                line = f.readline()
        finally:
            s.close()
        if not line:
            raise DeviceError(f"control {cmd!r}: no answer")
        resp = json.loads(line)
        if not resp.get("ok"):
            raise DeviceError(f"control {cmd!r}: {resp.get('error')}")
        return resp

    def state(self):
        return self.control("state")

    def events(self):
        return self.control("oracle")["events"]

    def evidence(self):
        """What the oracle grades from: the device's own record, read once."""
        st = self.state()
        return {"state": st, "events": self.events()}

    def stop(self):
        proc = getattr(self, "proc", None)
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=3)
        if proc is not None and proc.stdout:
            proc.stdout.close()
        if getattr(self, "_stderr", None):
            self._stderr.close()
        shutil.rmtree(self.dir, ignore_errors=True)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stop()
