# Python Scripting Bridge

Bothwire lets you automate serial interactions with Python scripts. Unlike raw PySerial, your script talks *through* Bothwire — so you see every byte on screen, in the hex view, and in session logs. You can pause, step through, and stop scripts at any time.

## Architecture

```
Python Script (.py)
    ↕ Unix domain socket, newline-delimited JSON
ScriptServer (Swift, per-session)
    ↕ calls send() / reads from receive buffer
SerialConnection (existing POSIX termios)
    ↕
Hardware
```

Each serial session gets a socket at `/tmp/bothwire-{session-id}.sock`. The Python client connects and issues JSON commands. Bothwire executes them through the existing `SerialConnection`, so all data flows through the normal terminal view pipeline.

### Key implementation files

| File | Role |
|------|------|
| `legacy/swift/Binate/Models/ScriptReceiveBuffer.swift` | Accumulates serial RX data for `waitFor` pattern matching (literal + regex) with timeout |
| `legacy/swift/Binate/Models/ScriptServer.swift` | Unix domain socket server, JSON command dispatch, pause gate |
| `legacy/swift/Binate/Models/ScriptEngine.swift` | Python process lifecycle (launch, pause, resume, step, stop) |
| `legacy/swift/Binate/Views/ScriptOutputView.swift` | Script log panel UI (pass/fail/info levels, state indicator) |
| `python/bothwire/` | Python client package (pure stdlib, no dependencies) |

### Design decisions

- The scripting bridge uses **non-exclusive `dataObservers`** (not `dataInterceptor`) so scripts see data alongside the terminal view, hex view, and logging.
- Script sends are dispatched to `@MainActor` because `SerialConnection.bytesSent` is `@Published`.
- XMODEM and scripting are **mutually exclusive** — XMODEM uses `dataInterceptor` which bypasses observers.

## Installation

```bash
cd /path/to/Bothwire/python
pip install -e .
```

This installs the `bothwire` package (pure Python, no dependencies). Requires Python 3.9+.

## Quick Start

```python
from bothwire import Bothwire

ser = Bothwire()  # connects to the active Bothwire session automatically

# Send a command and wait for the response
ser.send("AT\r\n")
response = ser.wait_for("OK", timeout=5)
print(f"Device responded: {response}")

# Use breakpoints to pause and inspect
ser.breakpoint("About to send configuration command")

# Send and assert in one step
ser.assert_response("AT+CSQ\r\n", "+CSQ:", timeout=3)

# Check modem signals
status = ser.modem_status()
print(f"CTS={status['cts']}, DSR={status['dsr']}")

# Log results to the Bothwire script output panel
ser.log("All tests passed!", "pass")
```

## Running a Script

**From Bothwire:** Click the **Run Script** button in the serial session toolbar and select your `.py` file.

**From terminal:** Set the socket path manually:
```bash
BOTHWIRE_SOCKET=/tmp/bothwire-<session-id>.sock python3 my_script.py
```

## Execution Controls

While a script is running, toolbar buttons appear:

| Button | Action |
|--------|--------|
| **Pause** | Pauses before the next command. You can type manually while paused. |
| **Resume** | Continues from a pause or breakpoint. |
| **Step** | Executes one command, then pauses again. Great for debugging scripts. |
| **Stop** | Terminates the script. The serial connection stays open. |

Toggle the **Script Output** panel to see log messages, Python stdout/stderr, and script state.

## API Reference

### Data Transfer

| Method | Description |
|--------|-------------|
| `send(text)` | Send a string to the serial port |
| `send_hex("FF 01 03")` | Send raw hex bytes |
| `send_bytes(b"\xff\x01")` | Send raw bytes |

### Waiting / Pattern Matching

| Method | Description |
|--------|-------------|
| `wait_for("OK", timeout=10)` | Wait for a literal string. Returns buffer contents. Raises `TimeoutError`. |
| `wait_for_regex(r"\d+", timeout=10)` | Wait for a regex match. Returns `(match, buffer)`. |
| `expect("OK", timeout=10)` | Alias for `wait_for` (familiar to pexpect users). |
| `send_and_expect("AT\r\n", "OK")` | Clears buffer, sends, then waits. Common test pattern. |
| `assert_response("AT\r\n", "OK")` | Like `send_and_expect` but also logs pass/fail to the output panel. |

### Buffer Access

| Method | Description |
|--------|-------------|
| `get_buffer(clear=False)` | Read the receive buffer contents |
| `clear_buffer()` | Clear the receive buffer |

### Control Signals

| Method | Description |
|--------|-------------|
| `send_break()` | Send a serial break signal |
| `set_dtr(True/False)` | Set DTR line high or low |
| `set_rts(True/False)` | Set RTS line high or low |
| `modem_status()` | Returns `{"cts": bool, "dsr": bool, "dcd": bool, "ri": bool}` |

### Script Flow Control

| Method | Description |
|--------|-------------|
| `breakpoint("message")` | Pauses script; shows message in Bothwire UI. Blocks until user clicks Continue. |
| `log("message", "info")` | Log to Bothwire script output panel. Levels: `info`, `warning`, `error`, `pass`, `fail`. |
| `sleep(seconds)` | Server-side sleep that respects pause/stop. |

### Exceptions

| Exception | When |
|-----------|------|
| `BothwireError` | Base class for all errors |
| `TimeoutError` | `wait_for` / `wait_for_regex` timed out. Has `.buffer` attribute with data received so far. |
| `DisconnectedError` | Serial port disconnected or Bothwire closed |

## JSON Wire Protocol

For writing clients in other languages, the socket speaks newline-delimited JSON.

### Commands (client -> Bothwire)

```json
{"cmd": "send", "data": "AT\r\n"}
{"cmd": "send_hex", "data": "FF 01 03"}
{"cmd": "wait_for", "pattern": "OK", "timeout": 5.0}
{"cmd": "wait_for_regex", "pattern": "\\d+", "timeout": 5.0}
{"cmd": "breakpoint", "message": "About to erase"}
{"cmd": "send_break"}
{"cmd": "set_dtr", "enabled": true}
{"cmd": "set_rts", "enabled": true}
{"cmd": "modem_status"}
{"cmd": "log", "message": "...", "level": "info"}
{"cmd": "get_buffer", "clear": true}
{"cmd": "read", "cursor": 0, "max_bytes": 4096}
{"cmd": "hex_dump", "cursor": 0, "max_bytes": 2048}
{"cmd": "sleep", "seconds": 0.5}
{"cmd": "session_info"}
{"cmd": "ping"}
{"cmd": "shutdown"}
{"cmd": "client_hello", "name": "my-test.py", "kind": "script", "pid": 4242}
{"cmd": "activity_log", "limit": 50}
```

`wait_for` and `wait_for_regex` take an optional `"new_only": true` (gh #328). Without it a
match anywhere in the receive buffer counts, as the Python client and `bothwire receive
--wait-for` expect. With it, only data past the session's last `send`/`send_hex` and its last
match counts: a prompt left over from the previous command can't end the wait, while a reply
that arrived before the wait was issued still does. Either way the answer's `buffer` is the
whole buffer. The MCP's `serial_receive` and `serial_probe` always send it.

#### Reading exact bytes

The receive buffer keeps the last 4 MiB received (gh #363). `get_buffer` and the waits return it
as text, with replacement characters where the bytes aren't valid UTF-8; `get_buffer` adds
`bytes_lost` when older data has been dropped. For exact bytes, or a piece at a time, use
`read`:

- `cursor` is a position in everything the session has received, in bytes; omit it to start at
  the oldest held. `max_bytes` defaults to 4096 and is at most 16384; 0 just reports positions.
- The answer has `data_hex`, the `cursor` it starts at, `next_cursor` to continue from,
  `end_cursor`, and `bytes_lost` if the start asked for is no longer held.
- `"text": true` keeps the cut at `max_bytes` from splitting a UTF-8 character.
- Reading removes nothing. After a `clear`, cursors stay valid but the cleared data counts as
  lost.

`send` and `send_hex` answer with a `cursor`: where the reply starts. `wait_for` and
`wait_for_regex` take a `cursor` to match from there on, and `"buffer": false` to leave the
buffer out of the answer.

`hex_dump` returns the whole hex view. With a `cursor` or `max_bytes` it returns a bounded piece
of it in the same way, but its cursors count rows, not bytes, and it reports `rows_lost`.

`client_hello` names the connection in Bothwire's activity log (gh #221) — the Python
client sends it automatically on connect (pass `Bothwire(name="…")` to override).
It is optional: a client that never says hello shows up as `client <n>` and works
exactly as before. `activity_log` returns recent attach/detach and write commands
with their attribution; like `ping`, it is a *probe* — polling it does not mark you
as a client driving the session.

`shutdown` asks the session's owner to end it: a headless `bothwire direct` takes its
normal Ctrl-C exit path, and the app closes the session in its registry. It is the
graceful alternative to signalling the process by pid, and the only one available for
a GUI-owned session. Unlike the read-only commands it is **not** pause-exempt — a
paused run is holding the session deliberately, so resume (or abort) first (gh #220).

`ping` returns the same snapshot as `session_info` (port, `baud`, connection state, byte
counters, `host`/`pid`, client count) but does **not** count the connection as a
client driving the session (gh #186). Use it for liveness probes and discovery
polling; anything that polls with `session_info` will leave the app's "driven by
an outside client" indicator (gh #182) permanently lit. Both bypass the pause
gate, so they answer even while a script is paused or blocked in `wait_for`.

### Responses (Bothwire -> client)

```json
{"ok": true}
{"ok": true, "match": "OK", "buffer": "AT\r\nOK\r\n"}
{"ok": true, "data_hex": "4F4B0D0A", "cursor": 4, "next_cursor": 8, "end_cursor": 8, "bytes_lost": 0}
{"ok": false, "error": "timeout", "buffer": "partial data..."}
{"ok": true, "cts": true, "dsr": false, "dcd": false, "ri": false}
```

## Examples

### Protocol Test Suite

```python
#!/usr/bin/env python3
"""Test suite for an AT modem."""
from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.log("=== AT Modem Test Suite ===", "info")

# Test 1: Basic connectivity
ser.breakpoint("Ready to begin? Device should be powered on.")
try:
    ser.assert_response("AT\r\n", "OK", timeout=2)
except TimeoutError:
    ser.log("FATAL: Device not responding to AT", "fail")
    exit(1)

# Test 2: Query firmware version
ser.send("AT+GMR\r\n")
match, buf = ser.wait_for_regex(r"Revision:(.+)", timeout=3)
ser.log(f"Firmware: {match}", "info")

# Test 3: Signal quality
ser.clear_buffer()
ser.send("AT+CSQ\r\n")
match, buf = ser.wait_for_regex(r"\+CSQ: (\d+),(\d+)", timeout=5)
ser.log(f"Signal quality: {match}", "info")

# Test 4: Baud rate sweep (with breakpoints)
for baud_cmd in ["AT+IPR=9600", "AT+IPR=115200"]:
    ser.breakpoint(f"About to send: {baud_cmd}")
    ser.send(f"{baud_cmd}\r\n")
    ser.wait_for("OK", timeout=2)
    ser.log(f"{baud_cmd} accepted", "pass")

ser.log("=== All tests passed ===", "pass")
```

### Context Manager

```python
from bothwire import Bothwire

with Bothwire() as ser:
    ser.send("AT\r\n")
    ser.wait_for("OK", timeout=5)
    # connection automatically closed on exit
```

### Binary Protocol Testing

```python
from bothwire import Bothwire

ser = Bothwire()

# Send a binary frame: header (0xAA 0x55), length, payload, checksum
ser.send_hex("AA 55 03 01 02 03 06")

# Or using bytes directly
ser.send_bytes(b"\xAA\x55\x03\x01\x02\x03\x06")

# Wait for the device's response frame
match, buf = ser.wait_for_regex(r"\xAA\x55", timeout=5)
raw = ser.get_buffer(clear=True)
ser.log(f"Received {len(raw)} bytes", "info")
```

### Production Test Harness

```python
#!/usr/bin/env python3
"""Production line test — runs through calibration sequence."""
from bothwire import Bothwire, TimeoutError

ser = Bothwire()

def test_step(name, cmd, expected, timeout=3):
    """Send command, check response, log result."""
    try:
        ser.assert_response(f"{cmd}\r\n", expected, timeout=timeout)
        return True
    except TimeoutError as e:
        ser.log(f"FAIL {name}: expected '{expected}', got: {e.buffer}", "fail")
        return False

ser.log("=== Production Test Start ===", "info")

steps = [
    ("Self-test",    "AT",       "OK"),
    ("Model check",  "AT+GMM",   "ModelX"),
    ("FW version",   "AT+GMR",   "v2."),
    ("Calibrate",    "AT+CAL=1", "CAL OK"),
]

passed = all(test_step(*s) for s in steps)

if passed:
    ser.log("=== ALL TESTS PASSED ===", "pass")
else:
    ser.log("=== SOME TESTS FAILED ===", "fail")
    exit(1)
```
