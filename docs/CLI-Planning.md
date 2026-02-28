# MacTerm CLI — Planning Document

## Motivation

MacTerm currently operates as a GUI-only macOS application. Adding a CLI layer enables:

1. **Headless automation** — CI/CD pipelines, production test harnesses, device provisioning scripts
2. **AI tool integration** — Claude Code, Copilot, and other AI agents can operate serial devices, run tests, and read buffers without a human clicking through UI
3. **Power-user workflows** — chain serial operations with shell pipelines (`macterm send "AT" | grep OK`)
4. **Remote access** — SSH into a Mac and use serial devices without screen sharing
5. **Testability** — integration tests can exercise the full stack from the command line

---

## Design Principles

| Principle | Rationale |
|-----------|-----------|
| **Reuse existing infrastructure** | The Python scripting bridge (Unix socket + JSON protocol) already solves 70% of the problem. Extend it, don't reinvent. |
| **Two-tier IPC** | App-level socket for session management; per-session sockets (already exist) for data I/O. |
| **CLI-first, library-second** | Ship a `macterm` CLI binary first; the Python library already exists and can be extended. |
| **Headless-capable** | Some operations (direct serial I/O) should work without the GUI running at all. |
| **Exit codes and structured output** | Every command returns 0/non-zero. JSON output mode (`--json`) for machine consumption. |
| **Incremental delivery** | Each phase is independently useful. Don't block serial CLI on router CLI. |

---

## Architecture

```
┌─────────────────────────────────────────────────────┐
│                    macterm CLI                       │
│  (Swift CLI binary, installed to /usr/local/bin)     │
└───────────┬─────────────────────┬───────────────────┘
            │                     │
     App-level socket       Per-session socket
  /tmp/macterm-app.sock    /tmp/macterm-{id}.sock
            │                     │
            ▼                     ▼
┌───────────────────┐   ┌─────────────────────┐
│  AppControlServer │   │   ScriptServer      │
│  (new)            │   │   (already exists)  │
│                   │   │                     │
│  • list sessions  │   │  • send / send_hex  │
│  • create session │   │  • wait_for         │
│  • close session  │   │  • get_buffer       │
│  • list profiles  │   │  • modem signals    │
│  • list ports     │   │  • breakpoint       │
│  • app status     │   │  • decoder msgs     │
│  • headless mode  │   │  • hex store data   │
└───────────────────┘   └─────────────────────┘
```

### Why two sockets?

- **App-level socket** (`/tmp/macterm-app.sock`) — manages the application itself: listing sessions, creating/closing connections, enumerating serial ports, loading profiles. Only one per running MacTerm instance.
- **Per-session sockets** (`/tmp/macterm-{session-id}.sock`) — already exist for the scripting bridge. Handle all data I/O for a specific session: send, receive, wait_for, modem control, buffer access.

The CLI automatically routes commands to the right socket. `macterm send "AT"` targets the active session's socket. `macterm sessions list` targets the app socket.

### Why a Swift CLI binary (not Python)?

- **Single binary, zero dependencies** — no Python version issues, no pip, no venv
- **Shared code** — can import MacTerm's models directly (SerialPortConfig, ConnectionProfile, etc.)
- **Swift Argument Parser** — excellent CLI framework, auto-generates help and shell completions
- **Headless mode** — a Swift binary can directly open serial ports using the existing `SerialConnection` class without needing the GUI app running

That said, the Python `macterm` library will also be extended with the new commands, giving users a choice.

---

## Command Design

### Top-level structure

```
macterm <subcommand> [options]

Session Management:
  macterm sessions list                       # List active sessions
  macterm sessions create serial <port> [opts] # Create a serial session
  macterm sessions create shell               # Create a local shell session
  macterm sessions close <session-id>         # Close a session
  macterm sessions select <session-id>        # Switch active session

Port Discovery:
  macterm ports list                          # List available serial ports
  macterm ports monitor                       # Watch for port connect/disconnect

Connection Profiles:
  macterm profiles list                       # List saved profiles
  macterm profiles connect <name>             # Connect using a saved profile
  macterm profiles save <name> [opts]         # Save current session as profile
  macterm profiles delete <name>              # Delete a profile

Serial I/O (operates on active session or --session <id>):
  macterm send <text>                         # Send string
  macterm send --hex "FF 01 03"               # Send hex bytes
  macterm send --file <path>                  # Send file contents
  macterm receive                             # Print received data (streaming)
  macterm receive --timeout 5                 # Read for N seconds
  macterm receive --wait-for "OK"             # Block until pattern seen
  macterm receive --wait-for-regex "\d+"      # Block until regex matches
  macterm buffer                              # Dump current receive buffer
  macterm buffer --clear                      # Dump and clear

Modem Control:
  macterm modem status                        # Show CTS/DSR/DCD/RI
  macterm modem dtr on|off                    # Set DTR
  macterm modem rts on|off                    # Set RTS
  macterm break                               # Send break signal

Hex View:
  macterm hex dump                            # Dump hex store contents
  macterm hex dump --last 100                 # Last N bytes
  macterm hex clear                           # Clear hex store

Decoders:
  macterm decoders list                       # List available decoders
  macterm decoders enable <decoder-id>        # Enable a decoder
  macterm decoders disable <decoder-id>       # Disable a decoder
  macterm decoders messages                   # Dump decoded messages
  macterm decoders messages --follow          # Stream decoded messages

Logging:
  macterm log start <file> [--timestamped]    # Start session logging
  macterm log stop                            # Stop logging

File Transfer:
  macterm xmodem send <file>                  # XMODEM send
  macterm xmodem receive <file>               # XMODEM receive
  macterm ymodem send <file>                  # YMODEM send
  macterm zmodem send <file>                  # ZMODEM send

Scripting:
  macterm script run <file.py>                # Run a Python script
  macterm script pause                        # Pause running script
  macterm script resume                       # Resume paused script
  macterm script step                         # Execute one command
  macterm script stop                         # Stop script

Router:
  macterm router create <portA> <portB> [opts] # Create router session
  macterm router start                        # Start forwarding
  macterm router pause                        # Pause forwarding
  macterm router stop                         # Stop forwarding
  macterm router traffic                      # Dump traffic log
  macterm router traffic --follow             # Stream traffic

Global Options:
  --session <id>         Target a specific session (default: active)
  --json                 Machine-readable JSON output
  --quiet                Suppress non-essential output
  --timeout <seconds>    Global timeout for blocking operations
  --app-socket <path>    Override app socket path
```

### Interactive mode

```
macterm interactive [--session <id>]
```

Opens a raw terminal session — stdin goes to the serial port, serial output goes to stdout. Like `screen /dev/cu.usbserial 115200` but through MacTerm (so hex view, decoders, and logging all still work).

### Headless mode (no GUI required)

```
macterm direct <port> [--baud 115200] [--databits 8] [--stopbits 1] [--parity none]
```

Opens a serial port directly using `SerialConnection` without requiring the MacTerm GUI app to be running. Useful for:
- CI/CD environments (build servers, test farms)
- SSH-only access to a Mac with serial devices
- Docker containers (future)
- AI agents operating without a display

In headless mode, the CLI creates its own `SerialConnection` instance and exposes the same sub-commands. A per-session socket is created so Python scripts can still connect.

---

## Implementation Phases

### Phase 0: App Control Socket (Foundation)

**New files:**
- `MacTerm/Models/AppControlServer.swift` — App-level Unix domain socket server

**Protocol (extends existing JSON format):**
```json
// Request
{"cmd": "list_sessions"}
{"cmd": "create_session", "type": "serial", "port": "/dev/cu.usbserial-1420", "config": {"baudRate": 115200}}
{"cmd": "close_session", "id": "uuid-here"}
{"cmd": "select_session", "id": "uuid-here"}
{"cmd": "list_ports"}
{"cmd": "list_profiles"}
{"cmd": "connect_profile", "name": "My Device"}
{"cmd": "app_status"}

// Response
{"ok": true, "sessions": [{"id": "...", "name": "...", "type": "serial", "connected": true}]}
{"ok": true, "ports": ["/dev/cu.usbserial-1420", "/dev/cu.usbmodem-1410"]}
```

**Changes to existing files:**
- `MacTermApp.swift` — Start `AppControlServer` on app launch
- `SessionStore.swift` — Add methods for programmatic session creation (currently only from UI)
- `ScriptServer.swift` — Extend with new commands (hex store, decoder messages, log control)

**Deliverable:** App responds to socket commands for session listing and port enumeration.

### Phase 1: Swift CLI Binary

**New target in project.yml:**
```yaml
MacTermCLI:
  type: tool            # Command-line tool
  platform: macOS
  sources:
    - MacTermCLI/
  dependencies:
    - package: swift-argument-parser
```

**New files:**
```
MacTermCLI/
├── main.swift              # Entry point, root command
├── Commands/
│   ├── SessionsCommand.swift
│   ├── PortsCommand.swift
│   ├── SendCommand.swift
│   ├── ReceiveCommand.swift
│   ├── BufferCommand.swift
│   ├── ModemCommand.swift
│   ├── HexCommand.swift
│   ├── DecodersCommand.swift
│   ├── ProfilesCommand.swift
│   ├── ScriptCommand.swift
│   ├── RouterCommand.swift
│   ├── InteractiveCommand.swift
│   └── DirectCommand.swift     # Headless mode
├── SocketClient.swift          # Connects to app/session sockets
└── OutputFormatter.swift       # Human-readable vs JSON output
```

**Dependency:** Swift Argument Parser (SPM)

**Deliverable:** `macterm` binary that can list sessions, send data, read buffers.

### Phase 2: Extended Session Socket Protocol

Extend `ScriptServer.swift` with new commands so the CLI can access all per-session features:

```json
// New commands added to per-session socket
{"cmd": "hex_dump", "last": 100}
{"cmd": "hex_clear"}
{"cmd": "decoder_list"}
{"cmd": "decoder_enable", "id": "at-commands"}
{"cmd": "decoder_disable", "id": "modbus-rtu"}
{"cmd": "decoder_messages", "since": 0, "limit": 100}
{"cmd": "log_start", "path": "/tmp/session.log", "timestamped": true}
{"cmd": "log_stop"}
{"cmd": "xmodem_send", "path": "/path/to/file"}
{"cmd": "xmodem_receive", "path": "/path/to/file"}
{"cmd": "config_get"}
{"cmd": "config_update", "baudRate": 9600}
```

**Changes:**
- `ScriptServer.swift` — Add handlers for hex, decoder, log, transfer commands
- Need references to `HexDataStore`, `DecoderEngine`, `SessionLogger` (some already exist)

**Deliverable:** Full feature parity between CLI and GUI for per-session operations.

### Phase 3: Headless / Direct Mode

**Goal:** Use MacTerm's serial stack without the GUI app running.

**New files:**
- `MacTermCLI/HeadlessSession.swift` — Creates `SerialConnection`, `ScriptServer`, `HexDataStore`, `DecoderEngine`, `SessionLogger` without SwiftUI

**Shared code strategy:**
- Move model code to a shared framework target (`MacTermCore`) that both the app and CLI link against
- Or keep models in the app target and use `@testable import` / conditional compilation

```yaml
# project.yml addition
MacTermCore:
  type: framework
  platform: macOS
  sources:
    - MacTerm/Models/
  dependencies:
    - package: SwiftTerm   # Only for types, not views
```

**Deliverable:** `macterm direct /dev/cu.usbserial-1420 --baud 115200` works without MacTerm.app running.

### Phase 4: Streaming & Follow Mode

**Goal:** Real-time data streaming over CLI.

```bash
# Stream serial data to stdout
macterm receive --follow

# Pipe serial data to another tool
macterm receive --follow | grep "ERROR"

# Stream decoded protocol messages
macterm decoders messages --follow

# Stream router traffic
macterm router traffic --follow
```

**Implementation:** Use long-lived socket connections with server-sent events (newline-delimited JSON streaming).

**New protocol addition:**
```json
// Subscribe to a data stream
{"cmd": "subscribe", "channel": "rx"}       // Raw RX data
{"cmd": "subscribe", "channel": "tx"}       // Raw TX data
{"cmd": "subscribe", "channel": "decoder"}  // Decoded messages
{"cmd": "subscribe", "channel": "traffic"}  // Router traffic

// Server pushes events
{"event": "data", "channel": "rx", "data": "OK\r\n", "hex": "4F4B0D0A"}
{"event": "message", "channel": "decoder", "decoder": "at-commands", "summary": "OK", "direction": "RX"}
```

**Deliverable:** `macterm receive --follow` streams serial data in real time.

### Phase 5: Shell Completions & Polish

- **Shell completions** — Swift Argument Parser generates bash/zsh/fish completions automatically
- **Man page** — generated from argument parser metadata
- **Homebrew formula** — `brew install macterm-cli`
- **Install script** — copies binary to `/usr/local/bin/macterm`
- **Config file** — `~/.config/macterm/cli.json` for default session, output format, etc.

---

## Extended Per-Session Socket Protocol (Full Specification)

This table shows all commands the per-session socket will support after CLI work is complete. Commands marked **(existing)** are already implemented in `ScriptServer.swift`.

| Command | Parameters | Response | Status |
|---------|-----------|----------|--------|
| `send` | `data: string` | `{ok: true}` | **(existing)** |
| `send_hex` | `data: string` | `{ok: true}` | **(existing)** |
| `wait_for` | `pattern, timeout` | `{ok, match, buffer}` | **(existing)** |
| `wait_for_regex` | `pattern, timeout` | `{ok, match, buffer}` | **(existing)** |
| `get_buffer` | `clear: bool` | `{ok, data}` | **(existing)** |
| `send_break` | — | `{ok: true}` | **(existing)** |
| `set_dtr` | `enabled: bool` | `{ok: true}` | **(existing)** |
| `set_rts` | `enabled: bool` | `{ok: true}` | **(existing)** |
| `modem_status` | — | `{ok, cts, dsr, dcd, ri}` | **(existing)** |
| `log` | `message, level` | `{ok: true}` | **(existing)** |
| `breakpoint` | `message` | `{ok: true}` | **(existing)** |
| `sleep` | `seconds` | `{ok: true}` | **(existing)** |
| `hex_dump` | `last?: int` | `{ok, bytes: [int], ascii: string}` | **new** |
| `hex_clear` | — | `{ok: true}` | **new** |
| `decoder_list` | — | `{ok, decoders: [{id, name, enabled}]}` | **new** |
| `decoder_enable` | `id: string` | `{ok: true}` | **new** |
| `decoder_disable` | `id: string` | `{ok: true}` | **new** |
| `decoder_messages` | `since?: int, limit?: int` | `{ok, messages: [...]}` | **new** |
| `log_start` | `path, timestamped?` | `{ok: true}` | **new** |
| `log_stop` | — | `{ok: true}` | **new** |
| `config_get` | — | `{ok, config: {...}}` | **new** |
| `config_update` | `baudRate?, dataBits?, ...` | `{ok: true}` | **new** |
| `xmodem_send` | `path: string` | `{ok: true}` (on completion) | **new** |
| `xmodem_receive` | `path: string` | `{ok: true}` (on completion) | **new** |
| `subscribe` | `channel: string` | streaming events | **new** |
| `unsubscribe` | `channel: string` | `{ok: true}` | **new** |
| `session_info` | — | `{ok, id, name, type, connected, bytesSent, bytesReceived}` | **new** |

---

## AI Agent Integration (Claude Code / MCP)

### As an MCP Tool Server

The most powerful integration path for Claude Code is exposing MacTerm as an **MCP (Model Context Protocol) tool server**. This would allow Claude Code to directly call MacTerm functions as tools.

```json
// Example MCP tool definitions MacTerm would expose
{
  "tools": [
    {
      "name": "serial_send",
      "description": "Send data to the active serial port",
      "parameters": {"text": "string"}
    },
    {
      "name": "serial_receive",
      "description": "Read data from the serial port receive buffer",
      "parameters": {"clear": "boolean", "timeout": "number"}
    },
    {
      "name": "serial_wait_for",
      "description": "Wait for a pattern to appear in serial data",
      "parameters": {"pattern": "string", "timeout": "number"}
    },
    {
      "name": "list_serial_ports",
      "description": "List available serial ports on the system",
      "parameters": {}
    },
    {
      "name": "decoder_messages",
      "description": "Get decoded protocol messages (AT, NMEA, Modbus, etc.)",
      "parameters": {"limit": "number"}
    }
  ]
}
```

**Implementation:** A thin MCP server (Python or Node.js) that translates MCP tool calls into MacTerm socket commands. Could be:
- A standalone `macterm-mcp` process that connects to the MacTerm sockets
- Built into the CLI: `macterm mcp serve` starts an MCP stdio server

### As CLI Tools for Claude Code

Even without MCP, Claude Code can use the CLI directly via Bash:

```bash
# Claude Code can run these directly
macterm ports list --json
macterm send "AT\r\n"
macterm receive --wait-for "OK" --timeout 5 --json
macterm modem status --json
macterm decoders messages --last 10 --json
```

The `--json` flag is critical for AI consumption — structured output that Claude Code can parse reliably.

### CLAUDE.md Integration for AI Discoverability

To make MacTerm's CLI discoverable by Claude Code when working in the MacTerm project or with serial devices, the project's CLAUDE.md should document available CLI commands. See the "CLAUDE.md Evolution Strategy" section below.

---

## CLAUDE.md Evolution Strategy

As MacTerm grows, the CLAUDE.md should evolve to document CLI capabilities so that Claude Code (and developers reading the file) can discover and use them. Here's the strategy:

### New Section: `## CLI Reference`

Add after the existing `## Python Scripting Bridge` section:

```markdown
## CLI Tool (`macterm`)

MacTerm ships a CLI tool for automation, scripting, and AI agent integration.

### Installation
\`\`\`bash
# Build and install
xcodegen generate && xcodebuild -scheme MacTermCLI -configuration Release
cp build/Release/macterm /usr/local/bin/
\`\`\`

### Quick Reference
| Command | Description |
|---------|-------------|
| `macterm ports list` | List serial ports |
| `macterm sessions list` | List active sessions |
| `macterm send "text"` | Send to active session |
| `macterm receive --wait-for "OK"` | Wait for pattern |
| `macterm buffer` | Dump receive buffer |
| `macterm modem status` | Read CTS/DSR/DCD/RI |
| `macterm hex dump` | Dump hex view |
| `macterm decoders messages` | Get decoded messages |

Use `--json` for machine-readable output (AI agents, scripts).
Use `--session <id>` to target a specific session.
```

### Rule: Every New Feature Gets a CLI Row

When adding a new feature to MacTerm, the implementation checklist in CLAUDE.md should expand to include CLI exposure:

```markdown
**After implementing a feature, always:**
1. Add unit tests in `MacTermTests/`
2. Run `xcodegen generate` and verify tests pass
3. **Add CLI command(s)** for the new feature in `MacTermCLI/Commands/`
4. **Add socket protocol command(s)** in `ScriptServer.swift` or `AppControlServer.swift`
5. **Update the CLI Reference table** in CLAUDE.md
6. **Update the Python client** in `python/macterm/client.py` if applicable
7. **Update the protocol table** in docs/CLI-Planning.md
```

### Rule: Roadmap Items Include CLI Scope

Each roadmap phase item should note its CLI surface:

```markdown
### Phase 5 — Modbus Master (TODO)
- [ ] ModbusMaster class (FC01-FC07, FC0F, FC10)
- [ ] Modbus Master UI panel
- [ ] **CLI: `macterm modbus read <fc> <addr> <count>`**
- [ ] **CLI: `macterm modbus write <fc> <addr> <values>`**
- [ ] **Socket: `modbus_read`, `modbus_write` commands**
```

### Rule: New Test File Table Stays Current

The test file table should also track CLI tests:

```markdown
| `CLISessionsTests.swift` | CLI session list/create/close commands |
| `CLISerialIOTests.swift` | CLI send/receive/wait-for integration |
| `AppControlServerTests.swift` | App socket protocol, session management |
```

### MCP Server Configuration

When the MCP server is available, add to CLAUDE.md:

```markdown
## MCP Server (AI Agent Integration)

MacTerm can act as an MCP tool server, allowing Claude Code to directly
interact with serial devices.

### Setup
Add to `~/.claude/claude_desktop_config.json`:
\`\`\`json
{
  "mcpServers": {
    "macterm": {
      "command": "macterm",
      "args": ["mcp", "serve"]
    }
  }
}
\`\`\`
```

---

## Shared Code Strategy

Currently all models live in the `MacTerm` app target. The CLI needs access to types like `SerialPortConfig`, `ConnectionProfile`, `SerialConnection`, etc.

### Option A: Shared Framework (Recommended)

```
MacTermCore/           # New framework target
├── SerialConnection.swift
├── SerialPortConfig.swift
├── SerialPortManager.swift
├── ConnectionProfile.swift
├── ScriptServer.swift
├── ScriptReceiveBuffer.swift
├── HexDataStore.swift
├── DecoderEngine.swift
├── ProtocolDecoder.swift
├── (all decoders)
├── RouterEngine.swift
├── XmodemTransfer.swift
└── SessionLogger.swift

MacTerm/               # App target — links MacTermCore
├── MacTermApp.swift
├── Models/
│   ├── Session.swift
│   ├── SessionStore.swift
│   └── AppControlServer.swift
└── Views/
    └── (all views)

MacTermCLI/            # CLI target — links MacTermCore
├── main.swift
├── Commands/
└── SocketClient.swift
```

**Pros:** Clean separation, both targets share the same code, models tested once.
**Cons:** Requires refactoring imports, some models reference SwiftUI (need `#if canImport(SwiftUI)`).

### Option B: Source Sharing via project.yml

```yaml
MacTermCLI:
  type: tool
  sources:
    - MacTermCLI/
    - MacTerm/Models/  # Shared source files
```

**Pros:** No framework overhead, simple.
**Cons:** SwiftUI dependencies in model files will cause compile errors for CLI target. Need conditional compilation.

### Recommendation

Start with **Option B** (source sharing) for Phase 1, using `#if canImport(SwiftUI)` guards where needed. Migrate to **Option A** (framework) in Phase 3 when headless mode requires clean separation.

---

## Testing Strategy

### Unit Tests (per phase)

| Phase | Test File | What's Tested |
|-------|-----------|---------------|
| 0 | `AppControlServerTests.swift` | App socket: list sessions, list ports, create/close session |
| 1 | `CLISocketClientTests.swift` | CLI socket client: connect, send command, parse response |
| 1 | `CLICommandTests.swift` | Argument parsing, output formatting |
| 2 | `ExtendedProtocolTests.swift` | New socket commands: hex_dump, decoder_list, config_get, etc. |
| 3 | `HeadlessSessionTests.swift` | Direct serial session without app, socket creation |
| 4 | `SubscriptionTests.swift` | Streaming subscriptions, event delivery, unsubscribe |

### Integration Tests

```bash
# Start MacTerm, create a loopback serial session, then:
macterm send "hello" && macterm receive --wait-for "hello" --timeout 2
echo $?  # Should be 0

# Test JSON output parsing
macterm ports list --json | python3 -c "import sys,json; print(json.load(sys.stdin))"

# Test headless mode with socat
socat -d -d pty,raw,echo=0 pty,raw,echo=0 &
macterm direct /dev/ttys001 --baud 115200 &
echo "test" > /dev/ttys002
macterm receive --wait-for "test" --timeout 2
```

---

## Risk Assessment

| Risk | Mitigation |
|------|-----------|
| SwiftUI dependencies in model files block CLI compilation | Use `#if canImport(SwiftUI)` conditionals; long-term, extract to framework |
| Socket path collisions between headless and GUI instances | Use different socket naming: `/tmp/macterm-app.sock` (GUI) vs `/tmp/macterm-cli-{pid}.sock` (headless) |
| CLI binary size bloat from SwiftTerm dependency | SwiftTerm is only needed for terminal emulation (views); CLI can exclude it if using framework target |
| Backward compatibility of socket protocol | Version the protocol: `{"version": 2, "cmd": "..."}`. Server handles both v1 and v2. |
| Race conditions in streaming mode | Use async/await with proper cancellation; test with concurrent readers |

---

## Milestones & Dependencies

```
Phase 0 ──→ Phase 1 ──→ Phase 2 ──→ Phase 3
  │                        │           │
  │                        ▼           ▼
  │                    Phase 4     Phase 5
  │                                   │
  ▼                                   ▼
MCP Server ◄──────────────────── Homebrew
(can start after Phase 1)        (after Phase 5)
```

- **Phase 0** is the prerequisite — the app must accept socket commands for session management
- **Phase 1** can begin immediately after Phase 0 — basic CLI binary with session/send/receive
- **Phase 2** extends the protocol — can be done incrementally as features are needed
- **Phase 3** (headless) is independent but benefits from the framework refactor
- **Phase 4** (streaming) and **Phase 5** (polish) are independent of each other
- **MCP Server** can start as early as Phase 1 — it just wraps CLI commands or socket calls

---

## Appendix: Example AI Agent Session

This shows how Claude Code would interact with MacTerm CLI to debug a serial device:

```
User: "The ESP32 on /dev/cu.usbserial-1420 isn't responding to AT commands. Debug it."

Claude Code:
$ macterm ports list --json
{"ok": true, "ports": ["/dev/cu.usbserial-1420"]}

$ macterm sessions create serial /dev/cu.usbserial-1420 --baud 115200 --json
{"ok": true, "session": {"id": "abc-123", "name": "cu.usbserial-1420", "connected": true}}

$ macterm send "AT\r\n"
$ macterm receive --wait-for "OK" --timeout 3 --json
{"ok": false, "error": "timeout", "buffer": ""}

# No response — try different baud rate
$ macterm send "AT\r\n" --session abc-123
$ macterm receive --wait-for "OK" --timeout 3 --json
{"ok": false, "error": "timeout", "buffer": "garbled text here"}

# Getting garbled data suggests wrong baud rate. Try 9600:
$ macterm sessions close abc-123
$ macterm sessions create serial /dev/cu.usbserial-1420 --baud 9600 --json
{"ok": true, "session": {"id": "def-456", ...}}

$ macterm send "AT\r\n"
$ macterm receive --wait-for "OK" --timeout 3 --json
{"ok": true, "match": "OK", "buffer": "AT\r\nOK\r\n"}

# Found it — device is at 9600 baud, not 115200.
```
