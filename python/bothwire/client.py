"""Bothwire Python scripting client.

Communicates with a running Bothwire session over a local IPC channel using
newline-delimited JSON: a Unix domain socket on macOS/Linux, and a named pipe
(``\\\\.\\pipe\\bothwire-*``) on Windows. The Bothwire server picks the transport;
the client mirrors it based on the address in ``BOTHWIRE_SOCKET``. All serial
data flows through Bothwire's terminal view, so hex view, logging, and TX/RX
counters all work.

Pure stdlib — no dependencies beyond socket and json. Python 3.8+.
"""

import json
import os
import socket
import sys
import time

_IS_WINDOWS = sys.platform == "win32"


class _PipeConnection:
    """Adapts a Windows named-pipe file handle to the small subset of the
    socket API that the rest of this client uses (``sendall`` / ``recv`` /
    ``close``).

    Named pipes opened in byte mode behave like a duplex stream: ``read(n)``
    returns up to ``n`` bytes as soon as some are available (matching
    ``socket.recv``), and an empty read signals EOF.
    """

    def __init__(self, handle):
        self._f = handle

    def sendall(self, data):
        self._f.write(data)
        self._f.flush()

    def recv(self, bufsize):
        return self._f.read(bufsize)

    def close(self):
        self._f.close()


def _connect_pipe(pipe_path, timeout=10.0):
    """Open a Windows named pipe, retrying briefly while the server's pipe
    instance is busy or not yet created (ERROR_PIPE_BUSY / ERROR_FILE_NOT_FOUND).

    Returns an unbuffered binary file handle (read+write).
    """
    deadline = time.time() + timeout
    while True:
        try:
            return open(pipe_path, "r+b", buffering=0)
        except OSError as e:
            # 231 = ERROR_PIPE_BUSY, 2 = ERROR_FILE_NOT_FOUND (server hasn't
            # bound the pipe yet). Retry until the timeout elapses.
            if getattr(e, "winerror", None) in (231, 2) and time.time() < deadline:
                time.sleep(0.05)
                continue
            raise


class BothwireError(Exception):
    """Base class for all Bothwire errors.

    Raised itself when the session refuses a command, with the session's message.
    """
    pass


class TimeoutError(BothwireError):
    """Raised when wait_for / wait_for_regex times out."""

    def __init__(self, message="Timed out waiting for pattern", buffer=""):
        super().__init__(message)
        self.buffer = buffer


class DisconnectedError(BothwireError):
    """Raised when the connection to the session is lost, as when it closes."""
    pass


class Bothwire:
    """Client for automating serial interactions through Bothwire.

    Connects to a running Bothwire serial session via the local IPC channel —
    a Unix domain socket on macOS/Linux, or a named pipe on Windows. The
    address is read from the BOTHWIRE_SOCKET environment variable (set
    automatically when Bothwire launches a script); on Windows that value is the
    ``\\\\.\\pipe\\bothwire-*`` pipe name.

    Example:
        from bothwire import Bothwire

        ser = Bothwire()
        ser.send("AT\\r\\n")
        ser.wait_for("OK", timeout=5)
        ser.close()

    A call that the session refuses, for example because its device is gone,
    raises BothwireError with the session's message (gh #457).
    """

    def __init__(self, socket_path=None, name=None):
        """Connect to a Bothwire session.

        Args:
            socket_path: Address of the IPC channel — a Unix domain socket
                path on macOS/Linux or a ``\\\\.\\pipe\\bothwire-*`` pipe name on
                Windows. If None, reads from the BOTHWIRE_SOCKET environment
                variable.
            name: How this script identifies itself in Bothwire's activity log
                (gh #221). Defaults to the script's filename.

        Raises:
            BothwireError: If the address is not set or connection fails.
        """
        if socket_path is None:
            socket_path = os.environ.get("BOTHWIRE_SOCKET")
        if not socket_path:
            raise BothwireError(
                "BOTHWIRE_SOCKET environment variable not set. "
                "Run this script from Bothwire's Run Script button, or set "
                "BOTHWIRE_SOCKET to the session address "
                "(/tmp/bothwire-<session-id>.sock on Unix, "
                r"\\.\pipe\bothwire-<session-id> on Windows)"
            )

        self._socket_path = socket_path
        self._client_name = name or os.path.basename(sys.argv[0]) or "python-script"
        if _IS_WINDOWS:
            try:
                self._sock = _PipeConnection(_connect_pipe(socket_path))
            except OSError as e:
                raise BothwireError(f"Cannot connect to Bothwire at {socket_path}: {e}")
        else:
            self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                self._sock.connect(socket_path)
            except (FileNotFoundError, ConnectionRefusedError) as e:
                raise BothwireError(f"Cannot connect to Bothwire at {socket_path}: {e}")

        self._recv_buf = b""
        self._say_hello()

    def _say_hello(self):
        """Tell the session who is driving it (gh #221).

        Best-effort: an older Bothwire answers "Unknown command" and the script
        carries on, showing up in the activity log as an anonymous client. The
        point is attribution, never a handshake the caller has to succeed at.
        """
        try:
            self._command(
                {
                    "cmd": "client_hello",
                    "name": self._client_name,
                    "kind": "script",
                    "pid": os.getpid(),
                }
            )
        except BothwireError:
            pass

    def close(self):
        """Close the connection to Bothwire."""
        try:
            self._sock.close()
        except OSError:
            pass

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.close()

    # ── Data Transfer ───────────────────────────────────────────────

    def send(self, text):
        """Send a string to the serial port.

        Args:
            text: String to send (e.g., "AT\\r\\n").
        """
        self._command({"cmd": "send", "data": text})

    def send_hex(self, hex_string):
        """Send raw hex bytes to the serial port.

        Args:
            hex_string: Space-separated hex bytes (e.g., "FF 01 03").
        """
        self._command({"cmd": "send_hex", "data": hex_string})

    def send_bytes(self, data):
        """Send raw bytes to the serial port.

        Args:
            data: bytes object to send.
        """
        hex_str = " ".join(f"{b:02X}" for b in data)
        if hex_str:
            self.send_hex(hex_str)
        else:
            # No bytes are no mistake here, but the session refuses them as hex.
            self.send("")

    # ── Waiting / Pattern Matching ──────────────────────────────────

    def wait_for(self, pattern, timeout=10):
        """Wait for a literal string to appear in received data.

        Args:
            pattern: The literal string to wait for.
            timeout: Seconds to wait before raising TimeoutError.

        Returns:
            The receive buffer contents at the time of match.

        Raises:
            TimeoutError: If the pattern is not found within the timeout.
        """
        resp = self._request({"cmd": "wait_for", "pattern": pattern, "timeout": timeout})
        if resp.get("error") == "timeout":
            raise TimeoutError(
                f"Timed out waiting for '{pattern}' after {timeout}s",
                buffer=resp.get("buffer", "")
            )
        self._check(resp)
        return resp.get("buffer", "")

    def wait_for_regex(self, pattern, timeout=10):
        """Wait for a regex match in received data.

        Args:
            pattern: Regular expression pattern.
            timeout: Seconds to wait before raising TimeoutError.

        Returns:
            Tuple of (matched_text, buffer_contents).

        Raises:
            TimeoutError: If the pattern is not found within the timeout.
        """
        resp = self._request({"cmd": "wait_for_regex", "pattern": pattern, "timeout": timeout})
        if resp.get("error") == "timeout":
            raise TimeoutError(
                f"Timed out waiting for regex '{pattern}' after {timeout}s",
                buffer=resp.get("buffer", "")
            )
        self._check(resp)
        return resp.get("match", ""), resp.get("buffer", "")

    def expect(self, pattern, timeout=10):
        """Alias for wait_for (familiar to pexpect users).

        Args:
            pattern: The literal string to wait for.
            timeout: Seconds to wait before raising TimeoutError.

        Returns:
            The receive buffer contents at the time of match.
        """
        return self.wait_for(pattern, timeout=timeout)

    def send_and_expect(self, text, pattern, timeout=10):
        """Clear buffer, send text, then wait for pattern.

        This is the most common test pattern: send a command and wait
        for the expected response.

        Args:
            text: String to send.
            pattern: Literal string to wait for.
            timeout: Seconds to wait.

        Returns:
            The receive buffer contents at the time of match.
        """
        self.clear_buffer()
        self.send(text)
        return self.wait_for(pattern, timeout=timeout)

    def assert_response(self, text, expected, timeout=10):
        """Send text, wait for expected pattern, and log pass/fail.

        Like send_and_expect but also logs the result to Bothwire's
        script output panel.

        Args:
            text: String to send.
            expected: Literal string to expect in the response.
            timeout: Seconds to wait.

        Returns:
            The receive buffer contents at the time of match.

        Raises:
            TimeoutError: If the expected pattern is not found.
        """
        cmd_label = text.strip()[:40]
        try:
            result = self.send_and_expect(text, expected, timeout=timeout)
            self.log(f"PASS: '{cmd_label}' -> '{expected}'", "pass")
            return result
        except TimeoutError as e:
            self.log(f"FAIL: '{cmd_label}' -> expected '{expected}' not found", "fail")
            raise

    # ── Buffer Access ───────────────────────────────────────────────

    def get_buffer(self, clear=False):
        """Read the receive buffer contents.

        Args:
            clear: If True, clear the buffer after reading.

        Returns:
            Current buffer contents as a string.
        """
        resp = self._command({"cmd": "get_buffer", "clear": clear})
        return resp.get("buffer", "")

    def clear_buffer(self):
        """Clear the receive buffer."""
        self.get_buffer(clear=True)

    # ── Control Signals ─────────────────────────────────────────────

    def send_break(self):
        """Send a serial break signal."""
        self._command({"cmd": "send_break"})

    def set_dtr(self, enabled=True):
        """Set DTR line high or low.

        Args:
            enabled: True for high, False for low.
        """
        self._command({"cmd": "set_dtr", "enabled": enabled})

    def set_rts(self, enabled=True):
        """Set RTS line high or low.

        Args:
            enabled: True for high, False for low.
        """
        self._command({"cmd": "set_rts", "enabled": enabled})

    def modem_status(self):
        """Read modem control line status.

        Returns:
            Dict with keys: cts, dsr, dcd, ri (all bool).
        """
        resp = self._command({"cmd": "modem_status"})
        return {
            "cts": resp.get("cts", False),
            "dsr": resp.get("dsr", False),
            "dcd": resp.get("dcd", False),
            "ri": resp.get("ri", False),
        }

    # ── Script Flow Control ─────────────────────────────────────────

    def breakpoint(self, message="Breakpoint"):
        """Pause script execution and show a message in Bothwire UI.

        The script blocks until the user clicks Continue in the Bothwire app.

        Args:
            message: Message to display in the breakpoint dialog.

        Raises:
            BothwireError: If the session runs without the app, where nobody can
                continue the script, or if the user stops the script here.
        """
        # Ask first: Bothwire 0.1.0 has no answer to a breakpoint there, and the
        # script would wait for ever (gh #433).
        if self._request({"cmd": "ping"}).get("host") == "direct":
            raise BothwireError(
                "breakpoint() needs the Bothwire app, because only its Continue "
                "button can end one. This session runs without the app. Open the "
                "port in the app, or remove the breakpoint."
            )
        self._command({"cmd": "breakpoint", "message": message})

    def log(self, message, level="info"):
        """Log a message to Bothwire's script output panel.

        Without the app, `bothwire direct` prints it, and
        `bothwire follow --script-log` shows it for any session.

        Args:
            message: The message text.
            level: One of "info", "warning", "error", "pass", "fail".
        """
        self._command({"cmd": "log", "message": message, "level": level})

    def sleep(self, seconds):
        """Server-side sleep that respects pause/stop.

        Unlike time.sleep(), this sleep is handled by Bothwire and will
        be interrupted if the user stops the script.

        Args:
            seconds: Number of seconds to sleep.
        """
        self._command({"cmd": "sleep", "seconds": seconds})

    # ── Internal ────────────────────────────────────────────────────

    def _command(self, cmd_dict):
        """Send a JSON command and wait for the response.

        Args:
            cmd_dict: Dictionary to serialize as JSON.

        Returns:
            Parsed JSON response dictionary.

        Raises:
            BothwireError: If the session refuses the command.
            DisconnectedError: If the connection is lost.
        """
        return self._check(self._request(cmd_dict))

    @staticmethod
    def _check(resp):
        """Return the response, or raise the error in it."""
        if not resp.get("ok"):
            raise BothwireError(resp.get("error") or "The session refused the command")
        return resp

    def _request(self, cmd_dict):
        """Like _command, but an error in the response is up to the caller.

        Args:
            cmd_dict: Dictionary to serialize as JSON.

        Returns:
            Parsed JSON response dictionary.

        Raises:
            DisconnectedError: If the connection is lost.
        """
        line = json.dumps(cmd_dict) + "\n"
        try:
            self._sock.sendall(line.encode("utf-8"))
        except (BrokenPipeError, OSError) as e:
            raise DisconnectedError(f"Lost connection to Bothwire: {e}")

        # Read response (newline-delimited JSON)
        while b"\n" not in self._recv_buf:
            try:
                chunk = self._sock.recv(65536)
            except (ConnectionResetError, OSError) as e:
                raise DisconnectedError(f"Lost connection to Bothwire: {e}")
            if not chunk:
                raise DisconnectedError("Bothwire closed the connection")
            self._recv_buf += chunk

        line_end = self._recv_buf.index(b"\n")
        response_line = self._recv_buf[:line_end]
        self._recv_buf = self._recv_buf[line_end + 1:]

        try:
            return json.loads(response_line.decode("utf-8"))
        except json.JSONDecodeError as e:
            raise BothwireError(f"Invalid response from Bothwire: {e}")
