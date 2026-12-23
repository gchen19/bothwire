"""A careful Zephyr-shell client over any byte link (gh #320).

This is what a firmware engineer who has been bitten by every quirk writes:
nothing about the device is assumed beyond "it is a line-oriented shell".

  - Prompt and echo are discovered by sending empty lines until two answers
    agree. The answer to an empty line is the echoed line ending (if the shell
    echoes) followed by the prompt.
  - Output line endings (CRLF, LF or CR) are read from that echo, or from the
    end of the first command's output when the shell does not echo.
  - Input lines end in CRLF: a CR-terminated shell drops the LF, an
    LF-terminated one drops the CR, and an "either" shell treats the pair as
    one terminator. If even that gets no answer the shell is sent Ctrl-C (a
    stuck command) and the other endings are tried.
  - Chunked or slow output: a command is complete when its output, with log
    lines removed, ends in the prompt -- never "when the read went quiet".
  - Log spam: complete Zephyr log lines (`[timestamp] <inf> module: ...`) are
    removed wherever they land, including in the middle of the echo.
  - Binary output is framed from the raw bytes, never from decoded text.

The link only has to provide write(bytes), read(timeout) -> bytes (b"" when
nothing arrived), set_baud(rate) and close(). reference_raw.py gives it a
termios pty; reference_cli.py gives it the `bothwire` CLI.
"""
import re
import time

LOG_LINE = re.compile(rb"\[[0-9:.,]+\] <(?:inf|wrn|err|dbg)> [^\r\n]*(?:\r\n|\r|\n)")
PARTIAL_LOG = re.compile(rb"\[[0-9:.,]*(?:\][^\r\n]*)?\Z")
EOLS = (b"\r\n", b"\n", b"\r")
CTRL_C = b"\x03"


class ShellError(RuntimeError):
    pass


def clean(buf):
    """Remove complete log lines from a byte stream."""
    return LOG_LINE.sub(b"", buf)


def tail_pending(buf):
    """True if the stream ends inside a log line that has not finished arriving."""
    c = clean(buf)
    cut = max(c.rfind(b"\r"), c.rfind(b"\n"))
    return bool(PARTIAL_LOG.search(c[cut + 1:]))


def settled_view(buf):
    """The log-free content, without a log line that is still arriving."""
    c = clean(buf)
    cut = max(c.rfind(b"\r"), c.rfind(b"\n"))
    m = PARTIAL_LOG.search(c, cut + 1)
    return c[:m.start()] if m else c


def printable(buf):
    return all(32 <= b < 127 or b in (9, 10, 13) for b in buf)


class Response:
    def __init__(self, cmd, raw, text, lines):
        self.cmd, self.raw, self.text, self.lines = cmd, raw, text, lines

    def find(self, pattern, flags=0):
        for ln in self.lines:
            m = re.search(pattern, ln, flags)
            if m:
                return m
        return None

    def __repr__(self):
        return f"Response({self.cmd!r}, lines={self.lines!r})"


class Shell:
    def __init__(self, link, name=""):
        self.link = link
        self.name = name
        self.prompt = None
        self.echo = None
        self.eol = None
        self.tx_eol = b"\r\n"
        self.commands = 0
        self.retries = 0
        self.log = []                     # (direction, bytes) for debugging

    # ── low-level reads ──────────────────────────────────────────────────────

    def _read(self, timeout):
        data = self.link.read(timeout)
        if data:
            self.log.append(("rx", data))
        return data

    def _write(self, data):
        self.log.append(("tx", data))
        self.link.write(data)

    def drain(self, quiet=0.04, max_s=1.0):
        """Discard pending output, stopping on a line boundary, never mid log line."""
        buf = b""
        start = last = time.monotonic()
        while time.monotonic() - start < max_s:
            d = self._read(0.01)
            now = time.monotonic()
            if d:
                buf += d
                last = now
                continue
            if now - last >= quiet and not tail_pending(buf):
                break
        return buf

    def read_settled(self, quiet=0.15, max_s=1.5):
        """Read until the log-free content has not changed for `quiet` seconds.

        A log line still arriving is left out of the comparison (it changes the
        content twice: when it starts and when it is complete and removed), so
        a device that logs more often than `quiet` still settles. Before
        returning, any log line in flight is read to its end.
        """
        buf = b""
        start = last = time.monotonic()
        seen = b""
        while time.monotonic() - start < max_s:
            d = self._read(0.02)
            now = time.monotonic()
            if d:
                buf += d
                v = settled_view(buf)
                if v != seen:
                    seen = v
                    last = now
                continue
            if now - last >= quiet:
                break
        end = time.monotonic() + 1.0
        while tail_pending(buf) and time.monotonic() < end:
            buf += self._read(0.02)
        return buf

    # ── discovery ────────────────────────────────────────────────────────────

    def interrupt(self):
        self.retries += 1
        self._write(CTRL_C)
        return self.read_settled(0.15, 1.0)

    def sync(self, attempts=9):
        """Find the prompt, echo and (if echoed) the output line ending."""
        answers = []
        endings = [b"\r\n", b"\r", b"\n"]
        fails = 0
        for _ in range(attempts):
            # CRLF first; another ending only after three silent tries.
            self.tx_eol = endings[min(fails // 3, len(endings) - 1)]
            self.drain()
            self._write(self.tx_eol)
            out = clean(self.read_settled(0.15, 1.0))
            if not out.strip():
                fails += 1
                if fails % 3 == 2:
                    self.interrupt()        # a stuck command ignores lines until Ctrl-C
                answers = []
                continue
            answers.append(out)
            if len(answers) >= 2 and answers[-1] == answers[-2]:
                break
        else:
            raise ShellError(f"{self.name}: no stable prompt after {attempts} attempts")
        s = answers[-1]
        cut = max(s.rfind(b"\r"), s.rfind(b"\n"))
        prompt, head = s[cut + 1:], s[:cut + 1]
        if not prompt.strip():
            raise ShellError(f"{self.name}: empty prompt in {s!r}")
        self.prompt = prompt
        self.echo = bool(head)
        if self.echo:
            self.eol = next((e for e in EOLS if head.endswith(e)), head[-1:])
        return prompt

    # ── commands ─────────────────────────────────────────────────────────────

    def command(self, cmd, timeout=10.0, done=None):
        """Run one command; return its output lines (echo, prompt and logs removed)."""
        if self.prompt is None:
            self.sync()
        data = cmd.encode()
        self.drain()
        self._write(data + self.tx_eol)
        self.commands += 1
        buf = b""
        deadline = time.monotonic() + timeout
        while True:
            d = self._read(0.02)
            if d:
                buf += d
            c = clean(buf)
            if c.endswith(self.prompt) and (done is None or done(buf, c)) \
                    and (not self.echo or data in c):
                break
            if time.monotonic() > deadline:
                raise ShellError(f"{self.name}: `{cmd}` timed out; got {buf[-300:]!r}")
        return self._parse(cmd, buf, clean(buf))

    def _parse(self, cmd, raw, c):
        data = cmd.encode()
        text = c[:-len(self.prompt)]
        if self.echo:
            i = text.find(data)
            if i >= 0:
                text = text[i + len(data):]
            for e in ((self.eol,) if self.eol else EOLS):
                if text.startswith(e):
                    text = text[len(e):]
                    break
        if self.eol is None:
            self.eol = next((e for e in EOLS if text.endswith(e)), None)
        eol = self.eol or b"\n"
        parts = text.split(eol)
        if parts and parts[-1] == b"":
            parts.pop()
        lines = [p.decode("utf-8", "replace") for p in parts]
        return Response(cmd, raw, text, lines)

    def binary(self, cmd, length, timeout=30.0):
        """Run a command framed as `BEGIN n` <n raw bytes> `END`; return the bytes."""
        tag = f"BEGIN {length}".encode()

        def framed(raw, c):
            return self._frame(raw, tag, length) is not None

        resp = self.command(cmd, timeout=timeout, done=framed)
        data = self._frame(resp.raw, tag, length)
        if data is None:
            raise ShellError(f"{self.name}: no BEGIN/END frame in {resp.raw[-200:]!r}")
        return data

    @staticmethod
    def _frame(raw, tag, length):
        i = raw.find(tag)
        if i < 0:
            return None
        after = i + len(tag)
        # Which ending follows BEGIN is checked against the END that must sit
        # exactly `length` bytes later, so a CR line ending followed by a 0x0A
        # data byte cannot be mistaken for CRLF.
        for e in EOLS:
            start = after + len(e)
            if raw[after:start] == e and raw[start + length:start + length + len(e) + 3] == e + b"END":
                return raw[start:start + length]
        return None
