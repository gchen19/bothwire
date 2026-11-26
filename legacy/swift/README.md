# Legacy Swift code (frozen)

This directory holds the original **SwiftUI macOS app** (once called MacTerm) and the
**Swift `binate` CLI**. Both were replaced by the cross-platform Tauri app and the Rust
`binate` / `binate-mcp` binaries in [`binate-ui/`](../../binate-ui/), and were retired here
in gh #307.

**What "frozen" means**

- No CI job builds or tests anything in this directory, and no release ships it.
- Don't add features or fixes here. If something in the Swift code is worth keeping, port it
  to the Rust code.
- The code is kept for reference: the Rust modbus, decoder and CLI code still cites these
  files as the behaviour it mirrors.
- The last commit where CI built and tested it is `d8f2a50` on `main` (Swift jobs in
  `.github/workflows/build.yml`). Check that commit out if you need a known-good Swift build.

**Building it anyway.** The paths in `Package.swift` and `project.yml` are relative, so the
commands below work from this directory (`cd legacy/swift`) rather than the repo root. They
need Xcode 16+ and `xcodegen` on macOS, or Swift 6 on Linux for `swift build` / `swift test`.
`HomebrewFormula/binate.rb` here is the old source-build formula for the Swift CLI and is no
longer maintained.

The sections below are the Swift-era notes that used to live in the repo's `CLAUDE.md`,
moved here unchanged apart from paths.

## Build & Run

```bash
# Prerequisites: Xcode 16+, xcodegen (brew install xcodegen)

# Generate the Xcode project (run after adding/removing source files)
cd legacy/swift
xcodegen generate

# Build from command line
xcodebuild -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS' build

# Or open in Xcode
open Binate.xcodeproj
```

The built app is at: `~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/Binate.app`

To install a local build, copy the app to `/Applications/`:
```bash
cp -R ~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/Binate.app /Applications/
```

(The repo's `scripts/install-cli.sh` and `scripts/install-mcp.sh` install the **Rust** CLI and
MCP server, not anything in this directory.)

## Testing

### Unit Tests (`BinateTests/` — shared models + legacy app)

All shared-model and SwiftUI-app unit tests live in `BinateTests/`. The test target auto-discovers every `.swift` file in that directory.

**Running headless — shared-model tests only, as Linux CI does (works on macOS too):**
```bash
swift test
```

**Running the full suite locally — incl. GUI tests; launches the legacy app:**
```bash
xcodegen generate
xcodebuild test -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS'
```

**When adding shared-model or decoder coverage:**
1. Add unit tests in `BinateTests/` — create a new `<Feature>Tests.swift` file or add to an existing one
2. Run `xcodegen generate` (required if you added/removed any `.swift` files)
3. Verify `swift test` passes with 0 failures (this is what Linux CI gates on); if the change touches GUI code, also run the `xcodebuild test` suite locally

**Writing tests — patterns used in this codebase:**
- Import with `@testable import Binate` to access internal types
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
| `HexLineTests.swift` | HexLine formatting, HexDataStore buffering/counters/flush, multi-observer registration/removal |
| `SessionLoggerTests.swift` | Raw/timestamped logging, buffering, 16KB safety flush, large files |
| `ConnectionProfileTests.swift` | toSessionConfig, from() round-trip, ProfileStore CRUD, persistence |
| `MacroTests.swift` | MacroStore CRUD, shortcut conflicts, persistence, runMacro escapes |
| `TerminalAppearanceTests.swift` | LineEnding bytes, themes, applyTheme |
| `SerialConnectionTests.swift` | PTY-based connect/disconnect, send/receive, byte counters, disconnect detection, config, modem signals |
| `ATCommandDecoderTests.swift` | AT command detection, OK/ERROR/URC classification, buffering, ANSI colorize |
| `NMEADecoderTests.swift` | Sentence parsing, checksum validation/failure, buffering, field names |
| `FrameDecoderTests.swift` | Frame detection, length field parsing, XOR/Sum8 checksum, incomplete frames |
| `JSONPluginDecoderTests.swift` | Regex/hex pattern matching, direction filtering, ANSI colorize, invalid regex |
| `DecoderEngineTests.swift` | Multi-decoder processing, ANSI injection toggle, pause/clear, message trimming, multi-observer registration/removal |
| `ModbusDecoderTests.swift` | CRC16/LRC computation, FC name lookup, RTU framing/CRC validation, ASCII framing/LRC validation, PDU field parsing, request/response heuristics |
| `ScriptBridgeTests.swift` | ScriptReceiveBuffer (feed/get/clear/waitFor literal+regex/timeout/partial data), ScriptServer (socket lifecycle/client connect/JSON commands/pause-resume-step/logging/subscribe-unsubscribe/event push), ScriptEngine (launch/stop/stdout capture/pause pass-through) |
| `RouterEngineTests.swift` | PTY-based bidirectional forwarding, state machine transitions, pause suppression, byte counters, config mismatch alerts, disconnect detection, emergency stop, traffic store integration |
| `RouterTrafficStoreTests.swift` | Append/retrieve entries, byte counters, ring buffer eviction, pause, clear, same-direction coalescing, TrafficEntry hex/ASCII formatting |
| `CompanionLoggerTests.swift` | File lifecycle, formatting (decoder/hex/traffic plain+HTML), companion URL, HTML header/footer, CSS class mapping, LogPalette integration, HTML escaping, multi-observer dictionary API |
| `ProtocolDictionaryDecoderTests.swift` | Codable round-trip, legacy AT migration, AT/NMEA/HL7/custom protocol decoding, bitfields, sequential extraction, field encodings (varint/zigzag/float/utf8), framing (newline/startEnd/byteFlag/lengthField), byte stuffing, direction filtering, ANSI injection, DecoderStore integration |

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
# Connect Binate to one, use `screen` or `minicom` on the other
```

### SSH Testing
1. Click "New Connection" → SSH tab
2. Enter `localhost` / your username / port 22
3. Click Connect — verify SSH session works
4. Test with a remote host if available

## Architecture

```
Binate/
├── BinateApp.swift              # @main app entry point, macro + router command menus
├── Binate.entitlements          # Sandbox disabled (needs /dev access)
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
│   ├── ProtocolDictionaryDecoder.swift # Protocol-agnostic dictionary decoder (JSON schema-driven, multi-framing, bitfields, sequential extraction)
│   ├── ModbusPDU.swift            # Shared Modbus utilities (CRC16, LRC, FC names, PDU parsing)
│   ├── ModbusRTUDecoder.swift    # Modbus RTU binary frame decoder with CRC16 validation
│   ├── ModbusASCIIDecoder.swift  # Modbus ASCII text frame decoder with LRC validation
│   ├── DecoderStore.swift        # Decoder registry, config persistence, JSON plugin loading
│   ├── DecoderEngine.swift       # Per-session decoder engine (routes data, ANSI injection, message cap, multi-observer)
│   ├── RouterConfig.swift        # Router session config (portA/B, serial configs, autoStart)
│   ├── RouterEngine.swift        # Bidirectional forwarding engine (state machine, throttling, feedback loop detection)
│   ├── RouterTrafficStore.swift  # Traffic entry ring buffer with batched flushing and coalescing
│   ├── LogPalette.swift          # Centralized color palette (ColorDef → SwiftUI Color + HTML hex) for all log views
│   ├── CompanionLogger.swift     # Companion log file writer (plain text + HTML with colors from LogPalette)
│   ├── HexDataStore.swift        # HexDirection, HexLine, HexDataStore (multi-observer, extracted from HexView for CLI sharing)
│   ├── ScriptReceiveBuffer.swift # Accumulates serial RX data for scripting waitFor pattern matching
│   ├── ScriptServer.swift        # Unix domain socket server, JSON command dispatch, pause gate, subscribe/unsubscribe streaming
│   └── ScriptEngine.swift        # Python process lifecycle (launch, pause, resume, step, stop)
└── Views/
    ├── AboutView.swift            # About Binate window (version, copyright, website link)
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
BinateCLI/
├── EntryPoint.swift              # @main CLI entry point
├── BinateCLI.swift              # ParsableCommand root, GlobalOptions, subcommand registry
├── CLIConfig.swift               # Persistent CLI config (~/.config/binate/cli.json) with load/save
├── SocketClient.swift            # Unix domain socket client for JSON command/response (one-shot)
├── StreamingSocketClient.swift   # Persistent socket client for streaming events (DispatchSource read loop, line-buffered JSON)
├── OutputFormatter.swift         # JSON/text output formatting, validateResponse helper
├── HeadlessSession.swift         # Headless serial session wiring (no SwiftUI) — connects SerialConnection, HexDataStore, DecoderEngine, ScriptServer
└── Commands/
    ├── DirectCommand.swift       # `binate direct <port>` — headless serial session (interactive/background)
    ├── FollowCommand.swift       # `binate follow` — stream live hex/decoder/rx data (like tail -f)
    ├── CLISettingsCommand.swift  # `binate settings` — show/set/reset/path for CLI config
    ├── SessionsCommand.swift     # list/create/close/select sessions
    ├── PortsCommand.swift        # list available serial ports
    ├── ProfilesCommand.swift     # list/connect/delete profiles
    ├── SendCommand.swift         # send text/hex data
    ├── ReceiveCommand.swift      # wait_for pattern matching, --follow streaming
    ├── BufferCommand.swift       # get/clear receive buffer
    ├── ModemCommand.swift        # modem signals (DTR/RTS/CTS/DSR/DCD)
    ├── BreakCommand.swift        # send break signal
    ├── StatusCommand.swift       # app status
    ├── HexCommand.swift          # hex dump/clear, --follow streaming
    ├── DecodersCommand.swift     # decoder list/enable/disable/messages, --follow streaming
    ├── LogCommand.swift          # start/stop session logging
    ├── ConfigCommand.swift       # get/update serial config
    └── InfoCommand.swift         # session info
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
- CLI shares `Binate/Models/` via `project.yml` source entries (not a framework); `FocusedValues.swift` and `TerminalAppearance.swift` are excluded (GUI-only)
- `#if BINATE_GUI` compilation condition guards SwiftUI `Color` usage in shared model files (`LogPalette`, `ProtocolDecoder`, `RouterTrafficStore`, `XmodemTransfer`); app/test targets define `BINATE_GUI`, CLI does not
- `HeadlessSession` mirrors `SessionContainerView.onAppear` wiring without SwiftUI — connects SerialConnection → HexDataStore + DecoderEngine + ScriptReceiveBuffer + ScriptServer
- `DirectCommand` interactive mode uses `cfmakeraw` on stdin + `DispatchSource.makeReadSource` for non-blocking stdin; traps SIGINT for clean shutdown
- Observer callbacks (`HexDataStore.linesFlushedObservers`, `DecoderEngine.messagesDecodedObservers`) use `[UUID: callback]` dictionaries to support multiple simultaneous observers (companion loggers + streaming)
- ScriptServer subscribe/unsubscribe protocol pushes newline-delimited JSON events through the same socket alongside normal command responses; events have `"event"` key, responses have `"ok"` key
- `StreamingSocketClient` keeps socket open with `DispatchSource.makeReadSource` for non-blocking reads; line-buffered JSON parsing handles partial reads; routes events vs responses via separate callbacks
- `CLIConfig` provides persistent defaults (`~/.config/binate/cli.json`); `GlobalOptions.effective*` computed properties merge CLI flags with config file fallbacks
- `DirectCommand` uses `ParityOption`/`StopBitsOption` enums (`CaseIterable, ExpressibleByArgument`) for automatic shell completion of valid values


### Building the CLI

```bash
xcodegen generate
xcodebuild -project Binate.xcodeproj -scheme BinateCLI -destination 'platform=macOS' build
```

The built binary is at: `~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/binate`

### Running CLI Tests

```bash
xcodebuild test -project Binate.xcodeproj -scheme BinateCLI -destination 'platform=macOS'
```

**CLI test files** (in `BinateCLITests/`):
| File | Covers |
|------|--------|
| `CommandTests.swift` | Argument parsing for all commands (sessions, ports, send, hex, config, direct, follow, settings, script run/batch, --follow flags, parity/stopBits enums, escape sequences, ScriptRunner execution/batch/stop-on-failure) |
| `CLIConfigTests.swift` | Config load/save round-trip, missing/corrupted file defaults, partial config, coding keys, effective value fallback |
| `SocketClientTests.swift` | Socket client encoding/availability |
| `StreamingSocketClientTests.swift` | Connect/receive events, event vs response routing, disconnect handling, partial line buffering |
| `HeadlessSessionTests.swift` | PTY-based headless session wiring — data flow to hex/decoder/buffer, ScriptServer lifecycle, send/receive, logging callbacks, clean shutdown |


### Source Sharing

The CLI target shares `Binate/Models/` via `project.yml` source entries. Two files are excluded (`FocusedValues.swift`, `TerminalAppearance.swift`) because they depend on AppKit/SwiftUI singletons. SwiftUI-only code in shared files is guarded with `#if BINATE_GUI`.

**Entry point — Xcode vs SwiftPM.** The two build systems package the CLI differently, so `BinateCLI/EntryPoint.swift` (the `@main`) guards its `import Binate` with `#if BINATE_CLI_SPM`:
- **SwiftPM** (`Package.swift`, used by Linux CI): a `Binate` *library* holds Models + all of `BinateCLI/` except `EntryPoint.swift`; the `binate-cli` executable is just `EntryPoint.swift` and `import Binate`s the library. The `binate-cli` target defines `BINATE_CLI_SPM`, so the import is active.
- **Xcode** (`project.yml`): the `BinateCLI` *tool* target compiles `EntryPoint.swift` in the **same module** as the rest of `BinateCLI/` + `Binate/Models`, so there is no `Binate` module to import — `BINATE_CLI_SPM` is undefined and the import is skipped. (Without the guard, the Xcode CLI build only linked by accident against a stale `Binate.swiftmodule` left in DerivedData by an app build, and broke on a clean runner.)

### Adding a New CLI Command

1. Create `BinateCLI/Commands/<Name>Command.swift`
2. Register it in `BinateCLI.swift` subcommands array
3. Add argument parsing tests in `BinateCLITests/CommandTests.swift`
4. If the command needs a new socket protocol command, add it to `ScriptServer.swift` (per-session) or `AppControlServer.swift` (app-level)
5. **Update this section of CLAUDE.md** with the new command in the table above

### CLI Configuration

Persistent defaults are stored in `~/.config/binate/cli.json` via `CLIConfig`. The `GlobalOptions` extension provides `effective*` computed properties that merge command-line flags with config file values (CLI flags always win).


## Dependencies

- **SwiftTerm** (SPM, from GitHub): Terminal emulation + rendering
- **ArgumentParser** (SPM, from Apple): CLI argument parsing (BinateCLI target only)
- **macOS 14.0+**: Minimum deployment target

