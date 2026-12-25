# Python scripting

A Python script can drive a serial session that is open in Bothwire. It talks
through Bothwire instead of opening the port itself, so you see every byte in the
terminal, the hex view and the logs, and you can pause, step and stop it.

The `bothwire` package needs Python 3.9 or later and nothing else.

## Install

From a copy of the repository:

```bash
pip install ./python
```

It is not on PyPI. Scripts that live inside the repository find the package
without installing it.

## A first script

```python
from bothwire import Bothwire

with Bothwire() as ser:
    ser.send("AT\r\n")
    reply = ser.wait_for("OK", timeout=5)
    ser.log(f"The device answered: {reply!r}", "pass")
```

`Bothwire()` connects to the session named by the `BOTHWIRE_SOCKET` environment
variable. The app and `bothwire script run` set it for you. Without it, the call
fails.

## Run a script

**In the app.** Open a serial session, click **Script** in the toolbar, open a
`.py` file and click **Run**. While it runs you can:

| Button | What it does |
|---|---|
| **Pause** | Stops before the next command. You can type in the terminal meanwhile. |
| **Resume** | Continues. |
| **Step** | Runs one command, then pauses again. |
| **Stop** | Ends the script. The serial connection stays open. |

The log beside the editor shows what the script prints and logs.

**From a terminal.** With one session open, in the app or with `bothwire direct`:

```bash
bothwire script run my_test.py
```

Add `--session <id>` if there are several. `bothwire sessions list` shows the
app's sessions (the background ones if the app is closed) and `bothwire status` all
of them. `bothwire sessions close <port>` ends one.

**On your own.** Set the address yourself:

```bash
BOTHWIRE_SOCKET=/tmp/bothwire-<session-id>.sock python3 my_test.py
```

On Windows the address is `\\.\pipe\bothwire-<session-id>`.

### Run several scripts

In the app, choose a folder in the script list, tick the scripts and run them.
From a terminal:

```bash
bothwire script batch test_*.py
```

**A script passes when it exits with code 0.** Logging a line as `"fail"` does
not fail the script; call `sys.exit(1)` or let an exception end it. The batch
stops at the first failure unless you turn that off (`--no-stop-on-failure`).

## API

### Send

| Method | What it does |
|---|---|
| `send("AT\r\n")` | Sends text as UTF-8, so `"\xff"` goes out as two bytes. |
| `send_hex("FF 01 03")` | Sends hex bytes. |
| `send_bytes(b"\xff\x01")` | Sends bytes, exactly as given. |

If the text cannot be sent, these raise [`BothwireError`](#errors).

### Wait for an answer

| Method | What it does |
|---|---|
| `wait_for("OK", timeout=10)` | Waits for text. Returns the buffer. Raises `TimeoutError`. |
| `wait_for_regex(r"\d+", timeout=10)` | Waits for a regular expression. Returns `(match, buffer)`. |
| `expect("OK", timeout=10)` | The same as `wait_for`. |
| `send_and_expect("AT\r\n", "OK")` | Clears the buffer, sends, then waits. |
| `assert_response("AT\r\n", "OK")` | Like `send_and_expect`, and logs pass or fail. |

`wait_for` and `wait_for_regex` match anywhere in the buffer, including text from
before you sent something. Use `send_and_expect`, or call `clear_buffer()` first,
when an older answer could match. (`bothwire receive --wait-for` is different: it
looks only at what came after the last send.)

### Buffer

| Method | What it does |
|---|---|
| `get_buffer(clear=False)` | Returns the received data as text. |
| `clear_buffer()` | Empties the buffer. |

The buffer is text. Bytes that are not valid UTF-8 become replacement characters,
so do not match binary answers with `wait_for_regex`. The package has no method
for exact bytes yet; the `read` command [below](#reading-exact-bytes) returns
them.

### Signals

| Method | What it does |
|---|---|
| `send_break()` | Sends a break. |
| `set_dtr(True)`, `set_rts(True)` | Sets the DTR or RTS line. |
| `modem_status()` | Returns `{"cts": bool, "dsr": bool, "dcd": bool, "ri": bool}`. |

Many virtual ports have no such lines. There, the calls that set or read them raise
`BothwireError`.

### Control the run

| Method | What it does |
|---|---|
| `breakpoint("message")` | Pauses the script and shows the message until you click **Continue**. Only in the app. In a session without it, nobody can continue the script, so the call raises `BothwireError`. |
| `log("message", "info")` | Writes to the script log in the app, or to the terminal of `bothwire direct` ([below](#read-the-log-without-the-app)). Levels: `info`, `warning`, `error`, `pass`, `fail`. |
| `sleep(seconds)` | Waits, and respects pause and stop. |

#### Read the log without the app

`bothwire direct` prints what a script logs, as `[script:pass] The modem works`. It goes
to standard error, so that standard output has only the device's data. With
`--background` it is printed only if standard error is a terminal.

For any session, also one that the MCP server opened, start this in a second terminal
before the script:

```bash
bothwire follow --script-log
```

It shows what is logged from then on. Nothing keeps older lines, so to have them in a
file, add `> script.log`. If it is suspended for long, or in a pager, it can miss lines, and
says how many.

### Errors

| Exception | When |
|---|---|
| `BothwireError` | The base class. Also raised when it cannot connect, when the session refuses a call, and by `breakpoint()` without the app. |
| `TimeoutError` | A wait ran out. `.buffer` has what arrived. Import it from `bothwire`; it is not Python's own. |
| `DisconnectedError` | The session closed. |

The session refuses a call when it cannot do it: the device is gone, a file transfer is
running, the port has no DTR line, a regular expression is not valid, or you clicked
**Stop**. The error has the session's message. If the script does not catch it, the
script ends there with exit code 1, and counts as failed.

**Changed after 0.1.0:** most calls used to ignore a refusal. `send()` returned as if the
text had gone out, `modem_status()` said that every line was off, and a wait raised
`TimeoutError`. If a script relied on that, for example while a board restarts and its
port is away, catch the error:

```python
from bothwire import BothwireError, DisconnectedError

while True:
    try:
        ser.send("\r\n")
        break
    except DisconnectedError:
        raise  # the session itself is gone
    except BothwireError:
        ser.sleep(0.5)  # the port is not back yet
```

## Example

```python
#!/usr/bin/env python3
"""Checks a modem and exits with 1 if anything fails."""
import sys
from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.breakpoint("Is the modem powered on?")

try:
    ser.assert_response("AT\r\n", "OK", timeout=2)

    ser.clear_buffer()
    ser.send("AT+CSQ\r\n")
    match, _ = ser.wait_for_regex(r"\+CSQ: (\d+),(\d+)", timeout=5)
    ser.log(f"Signal quality: {match}", "info")
except TimeoutError as e:
    ser.log(f"No answer. Received so far: {e.buffer!r}", "fail")
    sys.exit(1)

ser.log("The modem works", "pass")
```

There are more in [`python/examples/`](../python/examples).

## Protocol

For clients in other languages. Each session listens on
`/tmp/bothwire-<session-id>.sock`, or the named pipe
`\\.\pipe\bothwire-<session-id>` on Windows. It speaks JSON, one object per line.
Several clients can be connected at once.

### Commands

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
{"cmd": "decoder_list"}
{"cmd": "sleep", "seconds": 0.5}
{"cmd": "session_info"}
{"cmd": "ping"}
{"cmd": "shutdown"}
{"cmd": "client_hello", "name": "my-test.py", "kind": "script", "pid": 4242}
{"cmd": "activity_log", "limit": 50}
{"cmd": "subscribe", "channels": ["script-log"]}
{"cmd": "unsubscribe"}
```

`send` sends its text as UTF-8. Use `send_hex` for any other bytes: JSON has no way to
write a single byte above 7F.

`wait_for` and `wait_for_regex` search the whole buffer. Two options leave out old text,
so that a prompt left over from the previous command cannot end the wait:

- `"since_send": true` searches what came after the session's last send, or everything if
  nothing was sent yet. `bothwire receive` uses it.
- `"new_only": true` searches what came after the last send and the last match. The MCP
  server uses it, with `"not_before": <cursor>` to leave out what it has already returned.

A reply that arrived before the wait started still counts. The last send is that of any
client, or of someone typing in the app. What the terminal answers by itself, such as the
cursor position a shell asks for, is not a send. `buffer` in the answer is always the
whole buffer. In a regular expression `^` is the start of the whole buffer; use `(?m)^`
for the start of a line.

### Reading exact bytes

The receive buffer keeps the last 4 MiB received. `get_buffer` and the waits return it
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

`client_hello` names the connection in Bothwire's activity log. The Python
client sends it automatically on connect (pass `Bothwire(name="…")` to override).
It is optional: a client that never says hello shows up as `client <n>`. `activity_log` returns recent attach/detach and write commands
with their attribution, and how file transfers in the app ended; like `ping`, it is a *probe* — polling it does not mark you
as a client driving the session.

`breakpoint` answers when someone clicks **Continue** in the app. In a session without
the app (`"host": "direct"` in the answer to `ping`) it answers at once with an error,
and the session then closes the connection, so that a client that ignores the error does
not go on past the breakpoint.

`subscribe` sends events on the same connection as they happen. The channels are `hex`,
`decoder`, `rx` and `script-log`, which has what scripts write with `log`:

```json
{"event": "script-log", "data": {"level": "pass", "text": "The modem works", "timestamp": "2026-01-31T12:00:00.000Z"}}
```

The session does not wait for a client that is slow to read. Up to 100,000 events or 16 MiB
wait for each client. After that, events are left out until half of that is free, and at
that place the client gets an event that says how many are missing, from all its channels:

```json
{"event": "dropped", "data": {"count": 120}}
```

Answers to commands are never left out, and come after the events that happened before
them. When the session closes, a client has 5 seconds to read what is left.

`shutdown` asks the session's owner to end it: a headless `bothwire direct` takes its
normal Ctrl-C exit path, and the app closes the session in its registry. It is the
graceful alternative to signalling the process by pid, and the only one available for
a GUI-owned session. Unlike the read-only commands it is **not** pause-exempt — a
paused run is holding the session deliberately, so resume (or abort) first.

`ping` returns the same snapshot as `session_info` (port, `baud`, connection state, byte
counters, `host`/`pid`, client count) but does **not** count the connection as a
client driving the session. Use it for liveness probes and discovery
polling; anything that polls with `session_info` will leave the app's "driven by
an outside client" indicator permanently lit. Both bypass the pause
gate, so they answer even while a script is paused or blocked in `wait_for`.

### Answers

```json
{"ok": true}
{"ok": true, "match": "OK", "buffer": "AT\r\nOK\r\n"}
{"ok": true, "data_hex": "4F4B0D0A", "cursor": 4, "next_cursor": 8, "end_cursor": 8, "bytes_lost": 0}
{"ok": false, "error": "timeout", "buffer": "partial data..."}
{"ok": true, "cts": true, "dsr": false, "dcd": false, "ri": false}
```

Contributors: the server is `bothwire-ui/src-tauri/src/script_server.rs`, running
scripts is `scripts.rs` beside it, and the receive buffer is `receive_buffer.rs`.
