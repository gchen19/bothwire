"""MacTerm Python scripting client.

Communicates with a running MacTerm session over a Unix domain socket
using newline-delimited JSON. All serial data flows through MacTerm's
terminal view, so hex view, logging, and TX/RX counters all work.

Pure stdlib — no dependencies beyond socket and json. Python 3.8+.
"""

import json
import os
import socket
import time


class MacTermError(Exception):
    """Base class for all MacTerm errors."""
    pass


class TimeoutError(MacTermError):
    """Raised when wait_for / wait_for_regex times out."""

    def __init__(self, message="Timed out waiting for pattern", buffer=""):
        super().__init__(message)
        self.buffer = buffer


class DisconnectedError(MacTermError):
    """Raised when the serial port disconnects or MacTerm closes."""
    pass


class MacTerm:
    """Client for automating serial interactions through MacTerm.

    Connects to a running MacTerm serial session via a Unix domain socket.
    The socket path is read from the MACTERM_SOCKET environment variable
    (set automatically when MacTerm launches a script).

    Example:
        from macterm import MacTerm

        ser = MacTerm()
        ser.send("AT\\r\\n")
        ser.wait_for("OK", timeout=5)
        ser.close()
    """

    def __init__(self, socket_path=None):
        """Connect to a MacTerm session.

        Args:
            socket_path: Path to the Unix domain socket. If None, reads
                from the MACTERM_SOCKET environment variable.

        Raises:
            MacTermError: If the socket path is not set or connection fails.
        """
        if socket_path is None:
            socket_path = os.environ.get("MACTERM_SOCKET")
        if not socket_path:
            raise MacTermError(
                "MACTERM_SOCKET environment variable not set. "
                "Run this script from MacTerm's Run Script button, or set "
                "MACTERM_SOCKET=/tmp/macterm-<session-id>.sock"
            )

        self._socket_path = socket_path
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            self._sock.connect(socket_path)
        except (FileNotFoundError, ConnectionRefusedError) as e:
            raise MacTermError(f"Cannot connect to MacTerm at {socket_path}: {e}")

        self._recv_buf = b""

    def close(self):
        """Close the connection to MacTerm."""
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
        self.send_hex(hex_str)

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
        resp = self._command({"cmd": "wait_for", "pattern": pattern, "timeout": timeout})
        if not resp.get("ok"):
            raise TimeoutError(
                f"Timed out waiting for '{pattern}' after {timeout}s",
                buffer=resp.get("buffer", "")
            )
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
        resp = self._command({"cmd": "wait_for_regex", "pattern": pattern, "timeout": timeout})
        if not resp.get("ok"):
            raise TimeoutError(
                f"Timed out waiting for regex '{pattern}' after {timeout}s",
                buffer=resp.get("buffer", "")
            )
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

        Like send_and_expect but also logs the result to MacTerm's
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
        """Pause script execution and show a message in MacTerm UI.

        The script blocks until the user clicks Continue or Abort in MacTerm.

        Args:
            message: Message to display in the breakpoint dialog.
        """
        self._command({"cmd": "breakpoint", "message": message})

    def log(self, message, level="info"):
        """Log a message to MacTerm's script output panel.

        Args:
            message: The message text.
            level: One of "info", "warning", "error", "pass", "fail".
        """
        self._command({"cmd": "log", "message": message, "level": level})

    def sleep(self, seconds):
        """Server-side sleep that respects pause/stop.

        Unlike time.sleep(), this sleep is handled by MacTerm and will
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
            DisconnectedError: If the connection is lost.
        """
        line = json.dumps(cmd_dict) + "\n"
        try:
            self._sock.sendall(line.encode("utf-8"))
        except (BrokenPipeError, OSError) as e:
            raise DisconnectedError(f"Lost connection to MacTerm: {e}")

        # Read response (newline-delimited JSON)
        while b"\n" not in self._recv_buf:
            try:
                chunk = self._sock.recv(65536)
            except (ConnectionResetError, OSError) as e:
                raise DisconnectedError(f"Lost connection to MacTerm: {e}")
            if not chunk:
                raise DisconnectedError("MacTerm closed the connection")
            self._recv_buf += chunk

        line_end = self._recv_buf.index(b"\n")
        response_line = self._recv_buf[:line_end]
        self._recv_buf = self._recv_buf[line_end + 1:]

        try:
            return json.loads(response_line.decode("utf-8"))
        except json.JSONDecodeError as e:
            raise MacTermError(f"Invalid response from MacTerm: {e}")
