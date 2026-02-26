# MacTerm

A native macOS USB/Serial terminal application — the macOS equivalent of TeraTerm.

## Parallel Work — Git Worktree

**Always use a git worktree** for implementation tasks so that the user's working tree is never disturbed. The user may be making changes in parallel.

```bash
# Create an isolated worktree for your task
git worktree add -b <branch-name> .claude/worktrees/<branch-name> HEAD

# Do all work (edits, xcodegen, builds, tests) inside the worktree
cd .claude/worktrees/<branch-name>

# When done, clean up
cd /Users/user/MacTerm
git worktree remove .claude/worktrees/<branch-name>
# or: git worktree remove --force .claude/worktrees/<branch-name>
git branch -D <branch-name>   # if branch is no longer needed
```

**Rules:**
- Never modify files directly in `/Users/user/MacTerm` — always work in the worktree
- Run `xcodegen generate`, `xcodebuild build`, and `xcodebuild test` from inside the worktree
- Copy or merge results back only when the user asks

## Build & Run

```bash
# Prerequisites: Xcode 16+, xcodegen (brew install xcodegen)

# Generate the Xcode project (run after adding/removing source files)
cd /Users/user/MacTerm
xcodegen generate

# Build from command line
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build

# Or open in Xcode
open MacTerm.xcodeproj
```

The built app is at: `~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Debug/MacTerm.app`

## Testing

### Unit Tests

All unit tests live in `MacTermTests/`. The test target auto-discovers every `.swift` file in that directory.

**Running tests:**
```bash
xcodegen generate
xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS'
```

**After implementing a feature, always:**
1. Add unit tests in `MacTermTests/` — create a new `<Feature>Tests.swift` file or add to an existing one
2. Run `xcodegen generate` (required if you added/removed any `.swift` files)
3. Run the full test suite with the `xcodebuild test` command above and verify 0 failures

**Writing tests — patterns used in this codebase:**
- Import with `@testable import MacTerm` to access internal types
- For stores that persist to disk (`ProfileStore`, `MacroStore`), use `init(fileURL:)` with a temp directory so tests don't touch real data
- For `TerminalAppearance`, use `init(defaults:)` with a throwaway `UserDefaults(suiteName:)` to avoid polluting real preferences
- For `HexDataStore`, call `flushPending()` directly instead of relying on timers
- Use `setUp()`/`tearDown()` to create and clean up temp directories
- Async tests (e.g., `runMacro`) use `@MainActor` and `Task.sleep` for timing

**Existing test files:**
| File | Covers |
|------|--------|
| `XmodemTransferTests.swift` | XMODEM checksum, block splitting, protocol loopback, error handling |
| `SerialPortConfigTests.swift` | DataBits/StopBits/Parity enums, FlowControl legacy accessors, defaults |
| `SessionConfigTests.swift` | SSH/Shell processInfo, ConnectionType systemImage |
| `SessionStoreTests.swift` | add/remove sessions, selection behavior |
| `HexLineTests.swift` | HexLine formatting, HexDataStore buffering/counters/flush |
| `SessionLoggerTests.swift` | Raw/timestamped logging, buffering, 16KB safety flush, large files |
| `ConnectionProfileTests.swift` | toSessionConfig, from() round-trip, ProfileStore CRUD, persistence |
| `MacroTests.swift` | MacroStore CRUD, shortcut conflicts, persistence, runMacro escapes |
| `TerminalAppearanceTests.swift` | LineEnding bytes, themes, applyTheme |
| `SerialConnectionTests.swift` | PTY-based connect/disconnect, send/receive, byte counters, disconnect detection, config, modem signals |
| `ATCommandDecoderTests.swift` | AT command detection, OK/ERROR/URC classification, buffering, ANSI colorize |
| `NMEADecoderTests.swift` | Sentence parsing, checksum validation/failure, buffering, field names |
| `FrameDecoderTests.swift` | Frame detection, length field parsing, XOR/Sum8 checksum, incomplete frames |
| `JSONPluginDecoderTests.swift` | Regex/hex pattern matching, direction filtering, ANSI colorize, invalid regex |
| `DecoderEngineTests.swift` | Multi-decoder processing, ANSI injection toggle, pause/clear, message trimming |
| `ModbusDecoderTests.swift` | CRC16/LRC computation, FC name lookup, RTU framing/CRC validation, ASCII framing/LRC validation, PDU field parsing, request/response heuristics |
| `ScriptBridgeTests.swift` | ScriptReceiveBuffer (feed/get/clear/waitFor literal+regex/timeout/partial data), ScriptServer (socket lifecycle/client connect/JSON commands/pause-resume-step/logging), ScriptEngine (launch/stop/stdout capture/pause pass-through) |
| `RouterEngineTests.swift` | PTY-based bidirectional forwarding, state machine transitions, pause suppression, byte counters, config mismatch alerts, disconnect detection, emergency stop, traffic store integration |
| `RouterTrafficStoreTests.swift` | Append/retrieve entries, byte counters, ring buffer eviction, pause, clear, same-direction coalescing, TrafficEntry hex/ASCII formatting |

### Quick Smoke Test (no hardware needed)
1. Build and run the app
2. Click "New Connection" → select "Local Shell" → Connect
3. Verify the terminal renders and accepts input (type `ls`, `echo hello`)
4. Open a second Local Shell session — verify sidebar switching works
5. Right-click a session → Close — verify it's removed

### Serial Port Testing
**With real hardware** (USB-to-serial adapter, Arduino, ESP32, etc.):
1. Plug in a USB serial device
2. Click "New Connection" → Serial tab
3. Verify the device appears in the Port dropdown (e.g., `/dev/cu.usbserial-*`)
4. Select baud rate (match your device), click Connect
5. Type and verify data is sent/received

**Loopback test** (TX→RX jumper wire on a USB-to-serial adapter):
1. Connect TX pin to RX pin on the adapter
2. Open a serial connection at 115200 baud
3. Type characters — they should echo back immediately

**Without hardware** — use `socat` to create a virtual serial pair:
```bash
brew install socat
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Note the two /dev/ttys.* paths printed
# Connect MacTerm to one, use `screen` or `minicom` on the other
```

### SSH Testing
1. Click "New Connection" → SSH tab
2. Enter `localhost` / your username / port 22
3. Click Connect — verify SSH session works
4. Test with a remote host if available

## Architecture

```
MacTerm/
├── MacTermApp.swift              # @main app entry point, macro + router command menus
├── MacTerm.entitlements          # Sandbox disabled (needs /dev access)
├── Models/
│   ├── Session.swift             # ConnectionType enum (.serial/.ssh/.shell/.router), SessionConfig struct
│   ├── SessionStore.swift        # Observable session list management
│   ├── SerialPortManager.swift   # /dev scanner for serial devices
│   ├── SerialConnection.swift    # Direct POSIX termios serial I/O
│   ├── ConnectionProfile.swift   # Saved connection profiles + ProfileStore
│   ├── TerminalAppearance.swift  # Appearance + terminal settings (singleton)
│   ├── SSHKeyManager.swift       # SSH key scanning, generation, import
│   ├── Macro.swift               # Macro model, MacroStore, FocusedValue
│   ├── XmodemTransfer.swift      # XMODEM send/receive protocol engine
│   ├── ProtocolDecoder.swift     # Core protocol types: ProtocolDecoderType, DecodedMessage, ANSIHighlight
│   ├── ATCommandDecoder.swift    # AT command/response decoder with ANSI injection
│   ├── NMEADecoder.swift         # NMEA 0183 GPS sentence decoder with checksum validation
│   ├── FrameDecoder.swift        # Configurable binary frame decoder (start bytes, length, checksum)
│   ├── JSONPluginDecoder.swift   # User-extensible JSON rule-based decoder (regex + hex patterns)
│   ├── ModbusPDU.swift            # Shared Modbus utilities (CRC16, LRC, FC names, PDU parsing)
│   ├── ModbusRTUDecoder.swift    # Modbus RTU binary frame decoder with CRC16 validation
│   ├── ModbusASCIIDecoder.swift  # Modbus ASCII text frame decoder with LRC validation
│   ├── DecoderStore.swift        # Decoder registry, config persistence, JSON plugin loading
│   ├── DecoderEngine.swift       # Per-session decoder engine (routes data, ANSI injection, message cap)
│   ├── RouterConfig.swift        # Router session config (portA/B, serial configs, autoStart)
│   ├── RouterEngine.swift        # Bidirectional forwarding engine (state machine, throttling, feedback loop detection)
│   ├── RouterTrafficStore.swift  # Traffic entry ring buffer with batched flushing and coalescing
│   ├── ScriptReceiveBuffer.swift # Accumulates serial RX data for scripting waitFor pattern matching
│   ├── ScriptServer.swift        # Unix domain socket server, JSON command dispatch, pause gate
│   └── ScriptEngine.swift        # Python process lifecycle (launch, pause, resume, step, stop)
└── Views/
    ├── ContentView.swift         # NavigationSplitView (sidebar + detail), routes .router to RouterContainerView
    ├── ConnectionSheet.swift     # New connection dialog (serial/SSH/shell/router)
    ├── SettingsView.swift        # Preferences: appearance, terminal, SSH tabs
    ├── TerminalWrapper.swift     # SwiftTerm wrapper for SSH/Shell (process-based)
    ├── SerialTerminalView.swift  # SwiftTerm wrapper for Serial (direct I/O)
    ├── SessionContainerView.swift # Serial session container with toolbar
    ├── ProcessSessionContainerView.swift # SSH/Shell container with macros
    ├── MacroEditorView.swift     # Create/edit macro sheet
    ├── MacroListView.swift       # Macro list popover with run/edit/delete
    ├── XmodemProgressView.swift  # XMODEM transfer progress overlay
    ├── DecoderView.swift         # Protocol decoder pane (parallel to hex view)
    ├── DecoderSettingsView.swift  # Per-session decoder enable/disable popover
    ├── FrameFormatEditorView.swift # Frame format create/edit sheet
    ├── ScriptOutputView.swift    # Script log panel (pass/fail, stdout/stderr, state)
    ├── RouterContainerView.swift  # Router session container (toolbar, alert banner, dual status bars)
    ├── RouterTrafficLogView.swift # Traffic sniffer log (hex+ASCII, direction filter, search, export)
    └── RouterConnectionFields.swift # Side-by-side serial config for router tab in ConnectionSheet
```

**Key design decisions:**
- Serial uses direct POSIX termios I/O (not `screen` wrapper) for raw byte access
- SSH/Shell use SwiftTerm's `LocalProcessTerminalView` which manages child processes
- Serial uses SwiftTerm's `TerminalView` + `SerialConnection` for VT100 emulation over raw serial
- Build system: `xcodegen` generates `.xcodeproj` from `project.yml`
- Protocol decoders are per-session; ANSI injection only affects terminal feed, logger/hex always get original bytes
- Scripting bridge uses non-exclusive `dataObservers` (not `dataInterceptor`) so scripts see data alongside terminal/hex/logging
- Script sends dispatched to `@MainActor` because `SerialConnection.bytesSent` is `@Published`
- XMODEM and scripting are mutually exclusive (XMODEM uses `dataInterceptor` which bypasses observers)
- Router uses `onDataReceived` on two `SerialConnection` instances for bidirectional forwarding (no terminal view)
- Router is serial-to-serial only (V1); SSH/Shell lack receive data callbacks needed for forwarding

## Dependencies

- **SwiftTerm** (SPM, from GitHub): Terminal emulation + rendering
- **macOS 14.0+**: Minimum deployment target

## Roadmap — TeraTerm Feature Parity

### Phase 1 — Core Terminal (DONE)
- [x] Multi-session management (sidebar, create, close, switch)
- [x] Serial connection with configurable baud/data bits/stop bits/parity/flow control
- [x] SSH connection via system `ssh` binary
- [x] Local shell sessions
- [x] VT100/ANSI terminal emulation (via SwiftTerm)
- [x] Direct serial I/O with POSIX termios (not screen wrapper)
- [x] DTR/RTS signal control and modem status reading

### Phase 2 — Essential Features (DONE)
- [x] Session logging to file (raw text + timestamped)
- [x] Hex display mode (view raw bytes alongside ASCII)
- [x] Send file over serial (plain text line-by-line with 50ms delay)
- [x] Send break signal (toolbar button + Cmd+B keyboard shortcut)
- [x] Connection status bar (TX/RX byte counters, CTS/DSR/DCD modem signal LEDs)
- [x] Auto-reconnect on serial port disconnect/reconnect (exponential backoff)
- [x] Find/search in terminal scrollback (SwiftTerm built-in find bar, Cmd+F)

### Phase 3 — Advanced Features (DONE)
- [x] Connection profiles (save/load named configurations)
- [x] Preferences window (font, colors, terminal size, local echo, line endings, scrollback)
- [x] XMODEM file transfer (send + receive with progress overlay)
- [x] Macro/scripting support (define, edit, run command sequences with delays)
- [x] Keyboard shortcuts for macros (Cmd+1–9 via menu bar)
- [x] SSH key management UI (scan, generate, import, delete keys; identity file selection)
- [x] SSH password authentication (works via terminal prompts in PTY)

### Phase 3.5 — Protocol Decoders (DONE)
- [x] Protocol decoder engine (per-session, multi-decoder routing)
- [x] AT command decoder (command/OK/ERROR/URC classification, ANSI color injection)
- [x] NMEA 0183 decoder (sentence parsing, XOR checksum validation, field breakdown)
- [x] Binary frame decoder (configurable start bytes, length field, checksum: XOR/Sum8)
- [x] JSON plugin decoder (user-defined regex/hex patterns from .json files)
- [x] Decoder pane UI (parallel to hex view, expandable fields, search, filter, auto-scroll)
- [x] Decoder settings (per-session enable/disable, ANSI injection toggle per decoder)
- [x] Settings tab for decoder management (frame formats, JSON import/export)

### Phase 3.6 — Python Scripting Bridge (DONE)
- [x] Per-session Unix domain socket server (`/tmp/macterm-{session-id}.sock`)
- [x] Non-exclusive data observers on SerialConnection (scripts see data alongside terminal/hex/logging)
- [x] ScriptReceiveBuffer with waitFor pattern matching (literal + regex) and timeout
- [x] ScriptServer with JSON command protocol (send, send_hex, wait_for, breakpoint, modem control, etc.)
- [x] Pause / resume / step execution control (gate at command dispatch level)
- [x] ScriptEngine for Python process lifecycle (launch, stop, stdout/stderr capture)
- [x] Script output panel UI (log messages with pass/fail/info levels, state indicator)
- [x] Breakpoint support (pauses script, shows alert in MacTerm UI)
- [x] Python `macterm` client package (pure stdlib, `pip install -e .`)
- [x] XMODEM / script mutual exclusion

### Phase 4 — Polish (TODO)
- [x] Modbus RTU decoder (passive binary frame decoding with CRC16)
- [x] Modbus ASCII decoder (passive text frame decoding with LRC)
- [x] Router/Sniffer (serial-to-serial bridge with bidirectional forwarding, traffic log, throttling, emergency stop)
- [ ] YMODEM/ZMODEM file transfer
- [ ] Keyboard shortcut customization
- [ ] Menu bar integration (File → New Connection, Edit → Preferences, etc.)
- [ ] Tab-based UI option (alternative to sidebar)
- [ ] Terminal title from escape sequences
- [ ] Drag-and-drop file sending
- [ ] Export session log
- [ ] Print terminal contents
- [ ] Localization
- [ ] App icon and about window

### Phase 5 — Modbus Master/Slave System (TODO)
- [ ] `ModbusTransport` protocol + Serial RTU / Modbus TCP / TCP Tunnel transports
- [ ] `ModbusMaster` class (FC01-FC07, FC0F, FC10 with timeout/retry)
- [ ] Register data interpretation (UInt16, Int16, hex, binary, 32-bit float/int with word order)
- [ ] Modbus Master UI panel (connection config, request form, register table, polling)
- [ ] Raw frame log with annotated field breakdown
- [ ] Device profiles (save/load connection + register annotations as JSON)
- [ ] Modbus Slave Simulator mode (respond to requests, configurable data tables)
- [ ] MBAP header support (Modbus TCP transport)
- [ ] Address notation toggle (raw 0-based vs traditional 4xxxx/3xxxx)

## Python Scripting Bridge

MacTerm lets you automate serial interactions with Python scripts. Unlike raw PySerial, your script talks *through* MacTerm — so you see every byte on screen, in the hex view, and in session logs. You can pause, step through, and stop scripts at any time.

### Architecture

```
Python Script (.py)
    ↕ Unix domain socket, newline-delimited JSON
ScriptServer (Swift, per-session)
    ↕ calls send() / reads from receive buffer
SerialConnection (existing POSIX termios)
    ↕
Hardware
```

Each serial session gets a socket at `/tmp/macterm-{session-id}.sock`. The Python client connects and issues JSON commands. MacTerm executes them through the existing `SerialConnection`, so all data flows through the normal terminal view pipeline.

### Install the Python package

```bash
cd /path/to/MacTerm/python
pip install -e .
```

This installs the `macterm` package (pure Python, no dependencies). Requires Python 3.8+.

### Writing a Script

Create a `.py` file:

```python
from macterm import MacTerm

ser = MacTerm()  # connects to the active MacTerm session automatically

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

# Log results to the MacTerm script output panel
ser.log("All tests passed!", "pass")
```

### Running a Script

**From MacTerm:** Click the **Run Script** button (▶) in the serial session toolbar and select your `.py` file.

**From terminal:** Set the socket path manually:
```bash
MACTERM_SOCKET=/tmp/macterm-<session-id>.sock python3 my_script.py
```

### Execution Controls

While a script is running, toolbar buttons appear:

| Button | Action |
|--------|--------|
| **Pause** (⏸) | Pauses before the next command. You can type manually while paused. |
| **Resume** (▶) | Continues from a pause or breakpoint. |
| **Step** (⏭) | Executes one command, then pauses again. Great for debugging scripts. |
| **Stop** (⏹) | Terminates the script. The serial connection stays open. |

Toggle the **Script Output** panel to see log messages, Python stdout/stderr, and script state.

### API Reference

#### Data Transfer
| Method | Description |
|--------|-------------|
| `send(text)` | Send a string to the serial port |
| `send_hex("FF 01 03")` | Send raw hex bytes |
| `send_bytes(b"\xff\x01")` | Send raw bytes |

#### Waiting / Pattern Matching
| Method | Description |
|--------|-------------|
| `wait_for("OK", timeout=10)` | Wait for a literal string. Returns buffer contents. Raises `TimeoutError`. |
| `wait_for_regex(r"\d+", timeout=10)` | Wait for a regex match. Returns `(match, buffer)`. |
| `expect("OK", timeout=10)` | Alias for `wait_for` (familiar to pexpect users). |
| `send_and_expect("AT\r\n", "OK")` | Clears buffer, sends, then waits. Common test pattern. |
| `assert_response("AT\r\n", "OK")` | Like `send_and_expect` but also logs pass/fail to the output panel. |

#### Buffer Access
| Method | Description |
|--------|-------------|
| `get_buffer(clear=False)` | Read the receive buffer contents |
| `clear_buffer()` | Clear the receive buffer |

#### Control Signals
| Method | Description |
|--------|-------------|
| `send_break()` | Send a serial break signal |
| `set_dtr(True/False)` | Set DTR line high or low |
| `set_rts(True/False)` | Set RTS line high or low |
| `modem_status()` | Returns `{"cts": bool, "dsr": bool, "dcd": bool, "ri": bool}` |

#### Script Flow Control
| Method | Description |
|--------|-------------|
| `breakpoint("message")` | Pauses script; shows message in MacTerm UI. Blocks until user clicks Continue. |
| `log("message", "info")` | Log to MacTerm script output panel. Levels: `info`, `warning`, `error`, `pass`, `fail`. |
| `sleep(seconds)` | Server-side sleep that respects pause/stop. |

#### Exceptions
| Exception | When |
|-----------|------|
| `MacTermError` | Base class for all errors |
| `TimeoutError` | `wait_for` / `wait_for_regex` timed out. Has `.buffer` attribute with data received so far. |
| `DisconnectedError` | Serial port disconnected or MacTerm closed |

### JSON Wire Protocol

For writing clients in other languages, the socket speaks newline-delimited JSON.

**Commands (client → MacTerm):**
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
{"cmd": "sleep", "seconds": 0.5}
```

**Responses (MacTerm → client):**
```json
{"ok": true}
{"ok": true, "match": "OK", "buffer": "AT\r\nOK\r\n"}
{"ok": false, "error": "timeout", "buffer": "partial data..."}
{"ok": true, "cts": true, "dsr": false, "dcd": false, "ri": false}
```

### Example: Protocol Test Suite

```python
#!/usr/bin/env python3
"""Test suite for an AT modem."""
from macterm import MacTerm, TimeoutError

ser = MacTerm()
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

### Example: Context Manager

```python
from macterm import MacTerm

with MacTerm() as ser:
    ser.send("AT\r\n")
    ser.wait_for("OK", timeout=5)
    # connection automatically closed on exit
```

### Example: Binary Protocol Testing

```python
from macterm import MacTerm

ser = MacTerm()

# Send a binary frame: header (0xAA 0x55), length, payload, checksum
ser.send_hex("AA 55 03 01 02 03 06")

# Or using bytes directly
ser.send_bytes(b"\xAA\x55\x03\x01\x02\x03\x06")

# Wait for the device's response frame
match, buf = ser.wait_for_regex(r"\xAA\x55", timeout=5)
raw = ser.get_buffer(clear=True)
ser.log(f"Received {len(raw)} bytes", "info")
```
