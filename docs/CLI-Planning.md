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

### Phase 0: App Control Socket (Foundation) ✅ DONE

Commit: `53f5128` — Add app-level control socket for CLI/AI tool integration

**Files created:**
- `MacTerm/Models/AppControlServer.swift` — App-level Unix domain socket server at `/tmp/macterm-app.sock`

**Commands implemented:** `list_sessions`, `create_session` (serial/shell), `close_session`, `select_session`, `list_ports`, `list_profiles`, `connect_profile`, `app_status`

**Changes to existing files:**
- `MacTermApp.swift` — Starts `AppControlServer` on app launch
- `SessionStore.swift` — Added methods for programmatic session creation

### Phase 1: Swift CLI Binary ✅ DONE

Commit: `5b488b2` — Add macterm CLI tool with session, port, and serial I/O commands

**New target added to `project.yml`:** `MacTermCLI` (command-line tool, Swift Argument Parser dependency)

**Files created:**
```
MacTermCLI/
├── MacTermCLI.swift            # @main entry point, root command with subcommands
├── SocketClient.swift          # Connects to app/session sockets, JSON request/response
├── Commands/
│   ├── SessionsCommand.swift   # sessions list/create/close/select
│   ├── PortsCommand.swift      # ports list
│   ├── ProfilesCommand.swift   # profiles list/connect
│   ├── SendCommand.swift       # send text/hex/file
│   ├── ReceiveCommand.swift    # receive with --wait-for/--timeout
│   ├── BufferCommand.swift     # buffer dump/clear
│   ├── ModemCommand.swift      # modem status/dtr/rts
│   ├── BreakCommand.swift      # send break signal
│   └── StatusCommand.swift     # app status
MacTermCLITests/
└── CommandTests.swift          # 18 CLI unit tests with mock server
```

**Global options:** `--session <id>`, `--json`, `--quiet`, `--timeout <seconds>`, `--app-socket <path>`

### Phase 2: Extended Session Socket Protocol ✅ DONE

Commit: `6794e28` — Add extended session socket protocol and CLI commands (Phase 2)
Merged: `9cfb80c` — Merge branch 'cli-phase2'

**11 new socket commands** added to `ScriptServer.swift`:
`hex_dump`, `hex_clear`, `decoder_list`, `decoder_enable`, `decoder_disable`, `decoder_messages`, `log_start`, `log_stop`, `config_get`, `config_update`, `session_info`

**5 new CLI commands** added:
```
MacTermCLI/Commands/
├── HexCommand.swift        # hex dump [--last N] / hex clear
├── DecodersCommand.swift   # decoders list/enable/disable/messages
├── LogCommand.swift        # log start <path> [--timestamped] / log stop
├── ConfigCommand.swift     # config get / config update [--baud N] [--data-bits N] ...
└── InfoCommand.swift       # info — session summary
```

**Modified files:**
- `ScriptServer.swift` — 5 new dependency properties (`decoderEngine`, `decoderStore`, `sessionConfig`, `sessionLogger`, `onLogStateChanged`) + 11 command handlers
- `DecoderEngine.swift` — Added `decoderInfo` public accessor
- `SessionContainerView.swift` — Wired new ScriptServer refs, logging state callback
- `SocketClient.swift` — Increased read buffer to 256KB
- `MacTermCLI.swift` — Registered 5 new subcommands

**Tests:**
- `ExtendedProtocolTests.swift` — 18 server-side tests covering all 11 commands
- `CommandTests.swift` — 12 new CLI tests (30 total)

**Not implemented in Phase 2:** `xmodem_send`, `xmodem_receive`, `subscribe`/`unsubscribe` (deferred to Phase 4)

### Phase 3: Headless / Direct Mode ✅ DONE

Commit: `b093ea0` — Add headless serial session and `macterm direct` command (CLI Phase 3)

**Shared code strategy:** Source sharing via `project.yml` (Option B). `MacTerm/Models/` added to CLI target sources, excluding `FocusedValues.swift` and `TerminalAppearance.swift` (GUI-only). `#if MACTERM_GUI` compilation condition guards SwiftUI `Color` usage in shared files (`LogPalette`, `ProtocolDecoder`, `RouterTrafficStore`, `XmodemTransfer`).

**Files created:**
- `MacTerm/Models/HexDataStore.swift` — Extracted from `HexView.swift` (Foundation/Combine only) for CLI sharing
- `MacTermCLI/HeadlessSession.swift` — Wires `SerialConnection` + `HexDataStore` + `DecoderEngine` + `DecoderStore` + `ScriptServer` + `ScriptReceiveBuffer` without SwiftUI
- `MacTermCLI/Commands/DirectCommand.swift` — `macterm direct <port> [--baud N] [--data-bits N] [--stop-bits S] [--parity P] [--rts-cts] [--xon-xoff] [--echo] [--background]`

**Modified files:**
- `LogPalette.swift`, `ProtocolDecoder.swift`, `RouterTrafficStore.swift` — Added `#if MACTERM_GUI` guards around SwiftUI `Color` usage
- `XmodemTransfer.swift`, `YmodemTransfer.swift`, `ZmodemTransfer.swift`, `Macro.swift` — Changed `import SwiftUI` → `import Combine`
- `SerialConnection.swift`, `DecoderStore.swift`, `ScriptReceiveBuffer.swift`, `ConnectionProfile.swift`, `SessionStore.swift`, `SSHKeyManager.swift`, `AppControlServer.swift` — Added `import Combine`
- `ScriptServer.swift` — Added `localEcho` property (replaces `TerminalAppearance.shared` reference)
- `SessionContainerView.swift` — Sets `scriptServer.localEcho` from `TerminalAppearance.shared`
- `project.yml` — Added `MACTERM_GUI` compilation condition to app/test targets; added `MacTerm/Models` sources to CLI targets

**Tests:**
- `MacTermCLITests/HeadlessSessionTests.swift` — 10 PTY-based tests (data flow, socket lifecycle, send/receive, logging, shutdown)
- `MacTermCLITests/CommandTests.swift` — 4 new DirectCommand parsing tests

**Deliverable:** `macterm direct /dev/cu.usbserial-1420 --baud 115200` works without MacTerm.app running. Interactive mode (raw terminal) and background mode (socket-only) both supported.

### Phase 4: Streaming & Follow Mode ✅ DONE

Commit: `72fdea0` — Add CLI streaming & follow mode (subscribe/unsubscribe, StreamingSocketClient, multi-observer)

**Goal:** Real-time data streaming over CLI.

**New protocol commands** added to `ScriptServer.swift`:
- `subscribe` — subscribe to hex, decoder, and/or rx channels; server pushes newline-delimited JSON events through the same socket
- `unsubscribe` — stop streaming

**Files created:**
- `MacTermCLI/StreamingSocketClient.swift` — Persistent socket client with `DispatchSource.makeReadSource` for non-blocking reads; line-buffered JSON parsing; routes events vs responses via separate callbacks
- `MacTermCLI/Commands/FollowCommand.swift` — `macterm follow [--hex] [--decoder] [--rx]` streams live data (all channels by default)

**Modified files:**
- `HexDataStore.swift` — `linesFlushedObservers` dictionary (`[UUID: callback]`) for multi-observer support
- `DecoderEngine.swift` — `messagesDecodedObservers` dictionary for multi-observer support
- `ScriptServer.swift` — `subscribe`/`unsubscribe` command handlers, event push through socket
- `HexCommand.swift`, `DecodersCommand.swift`, `ReceiveCommand.swift` — Added `--follow` flag for streaming mode

**Tests:**
- `MacTermCLITests/StreamingSocketClientTests.swift` — 4 tests: connect/receive, event vs response routing, disconnect handling, partial line buffering
- `MacTermCLITests/CommandTests.swift` — 7 new tests: follow command channels, `--follow` flags on hex/decoders/receive

**Deliverable:** `macterm follow --hex --decoder` streams hex and decoder data in real time. `macterm hex dump --follow`, `macterm decoders messages --follow`, and `macterm receive --follow` also stream via subscribe/unsubscribe protocol.

### Phase 5: Shell Completions & Polish ✅ DONE

Commit: `850728e` — Add CLI config, settings command, shell completions, and install scripts

**Files created:**
- `MacTermCLI/CLIConfig.swift` — Persistent config at `~/.config/macterm/cli.json` (Codable, snake_case JSON keys)
- `MacTermCLI/Commands/CLISettingsCommand.swift` — `macterm settings show|set|reset|path` subcommands
- `scripts/generate-manpage.sh` — Generates roff man page from `--experimental-dump-help` JSON (with static fallback)
- `scripts/install-cli.sh` — Builds Release, installs binary + bash/zsh/fish completions + man page
- `scripts/uninstall-cli.sh` — Removes binary + completions + man page (preserves `~/.config/macterm/`)
- `docs/macterm.1` — Man page with all 17 commands, global options, configuration, examples
- `HomebrewFormula/macterm-cli.rb` — Homebrew formula for source-based install

**Modified files:**
- `MacTermCLI/MacTermCLI.swift` — Registered `CLISettingsCommand`; added `effectiveJSON`, `effectiveSession`, `effectiveAppSocket` computed properties to `GlobalOptions` that merge CLI flags with `CLIConfig` fallbacks
- `MacTermCLI/Commands/DirectCommand.swift` — Refactored `parity`/`stopBits` from `String` to `ParityOption`/`StopBitsOption` enums (`CaseIterable, ExpressibleByArgument`) for automatic shell completion; added `completion: .file()` to port argument

**Tests:**
- `MacTermCLITests/CLIConfigTests.swift` — 8 tests: missing/corrupted file defaults, round-trip save/load, partial config, coding keys, effective value fallback, command-line override
- `MacTermCLITests/CommandTests.swift` — 7 new tests: settings show/set/reset/path parsing, parity/stopBits enum parsing, invalid value rejection

**Deliverable:** `macterm settings set output_format json` persists defaults. `macterm direct --parity <TAB>` suggests `none`, `odd`, `even`. `scripts/install-cli.sh` builds + installs binary + completions + man page.

---

## Extended Per-Session Socket Protocol (Full Specification)

This table shows all commands the per-session socket will support after CLI work is complete. Commands marked **(existing)** are already implemented in `ScriptServer.swift`.

| Command | Parameters | Response | Status |
|---------|-----------|----------|--------|
| `send` | `data: string` | `{ok: true}` | ✅ Phase 0 |
| `send_hex` | `data: string` | `{ok: true}` | ✅ Phase 0 |
| `wait_for` | `pattern, timeout` | `{ok, match, buffer}` | ✅ Phase 0 |
| `wait_for_regex` | `pattern, timeout` | `{ok, match, buffer}` | ✅ Phase 0 |
| `get_buffer` | `clear: bool` | `{ok, data}` | ✅ Phase 0 |
| `send_break` | — | `{ok: true}` | ✅ Phase 0 |
| `set_dtr` | `enabled: bool` | `{ok: true}` | ✅ Phase 0 |
| `set_rts` | `enabled: bool` | `{ok: true}` | ✅ Phase 0 |
| `modem_status` | — | `{ok, cts, dsr, dcd, ri}` | ✅ Phase 0 |
| `log` | `message, level` | `{ok: true}` | ✅ Phase 0 |
| `breakpoint` | `message` | `{ok: true}` | ✅ Phase 0 |
| `sleep` | `seconds` | `{ok: true}` | ✅ Phase 0 |
| `hex_dump` | `last?: int` | `{ok, entries: [{offset, hex, ascii, direction, timestamp}]}` | ✅ Phase 2 |
| `hex_clear` | — | `{ok: true}` | ✅ Phase 2 |
| `decoder_list` | — | `{ok, decoders: [{id, name, enabled, ansi_injection}]}` | ✅ Phase 2 |
| `decoder_enable` | `id: string` | `{ok: true}` | ✅ Phase 2 |
| `decoder_disable` | `id: string` | `{ok: true}` | ✅ Phase 2 |
| `decoder_messages` | `since?: int, limit?: int` | `{ok, messages: [{timestamp, direction, decoder, summary, fields}]}` | ✅ Phase 2 |
| `log_start` | `path, timestamped?` | `{ok: true}` | ✅ Phase 2 |
| `log_stop` | — | `{ok: true}` | ✅ Phase 2 |
| `config_get` | — | `{ok, config: {baud_rate, data_bits, stop_bits, parity, flow_control_cts, flow_control_xon}}` | ✅ Phase 2 |
| `config_update` | partial config fields | `{ok: true}` | ✅ Phase 2 |
| `session_info` | — | `{ok, id, name, type, connected, bytes_sent, bytes_received}` | ✅ Phase 2 |
| `subscribe` | `channels: [string]` | streaming events (newline-delimited JSON) | ✅ Phase 4 |
| `unsubscribe` | — | `{ok: true}` | ✅ Phase 4 |
| `xmodem_send` | `path: string` | `{ok: true}` (on completion) | Not planned (XMODEM uses `dataInterceptor`, incompatible with CLI socket model) |
| `xmodem_receive` | `path: string` | `{ok: true}` (on completion) | Not planned |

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
### Phase 5 — Modbus Client (TODO)
- [ ] ModbusClient class (FC01-FC07, FC0F, FC10)
- [ ] Modbus Client UI panel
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

| Phase | Test File | What's Tested | Status |
|-------|-----------|---------------|--------|
| 0 | `ScriptBridgeTests.swift` | ScriptServer socket lifecycle, JSON commands, pause/resume | ✅ |
| 1 | `MacTermCLITests/CommandTests.swift` | CLI argument parsing, mock server responses (30 tests) | ✅ |
| 2 | `ExtendedProtocolTests.swift` | 11 new socket commands: hex, decoder, log, config, info (18 tests) | ✅ |
| 3 | `HeadlessSessionTests.swift` | PTY-based headless session wiring, data flow, socket lifecycle, send/receive, logging, shutdown (10 tests) | ✅ |
| 4 | `StreamingSocketClientTests.swift` | Connect/receive events, event vs response routing, disconnect handling, partial line buffering (4 tests) | ✅ |
| 4 | `CommandTests.swift` | Follow command channels, `--follow` flags on hex/decoders/receive (7 tests) | ✅ |
| 5 | `CLIConfigTests.swift` | Config load/save round-trip, missing/corrupted defaults, partial config, coding keys, effective values (8 tests) | ✅ |
| 5 | `CommandTests.swift` | Settings show/set/reset/path parsing, parity/stopBits enum parsing, invalid value rejection (7 tests) | ✅ |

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
| SwiftUI dependencies in model files block CLI compilation | ✅ Resolved: `#if MACTERM_GUI` compilation condition (not `canImport(SwiftUI)` which is always true on macOS). 4 files guarded. |
| Socket path collisions between headless and GUI instances | Use different socket naming: `/tmp/macterm-app.sock` (GUI) vs `/tmp/macterm-cli-{pid}.sock` (headless) |
| CLI binary size bloat from SwiftTerm dependency | SwiftTerm is only needed for terminal emulation (views); CLI can exclude it if using framework target |
| Backward compatibility of socket protocol | Version the protocol: `{"version": 2, "cmd": "..."}`. Server handles both v1 and v2. |
| Race conditions in streaming mode | Use async/await with proper cancellation; test with concurrent readers |

---

## Milestones & Dependencies

```
Phase 0 ✅ ──→ Phase 1 ✅ ──→ Phase 2 ✅ ──→ Phase 3 ✅ ──→ Phase 4 ✅ ──→ Phase 5 ✅
                                                                                │
                                                                                ▼
                                                                          MCP Server
                                                                          Homebrew tap
```

- **Phase 0** ✅ — App control socket for session management
- **Phase 1** ✅ — Swift CLI binary with session/send/receive/modem commands
- **Phase 2** ✅ — Extended protocol: hex, decoders, logging, config, info (11 commands + 5 CLI commands)
- **Phase 3** ✅ — Headless/direct mode: use serial stack without GUI (source sharing via `project.yml`, `#if MACTERM_GUI` guards)
- **Phase 4** ✅ — Streaming & follow mode: subscribe/unsubscribe protocol, StreamingSocketClient, multi-observer dictionaries
- **Phase 5** ✅ — Shell completions, CLI config, settings command, install/uninstall scripts, man page, Homebrew formula

**All CLI phases are complete.** Future work: MCP server integration, Homebrew tap publishing.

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
