# Tauri Migration — Rust + TypeScript Cross-Platform Rewrite

> **Superseded (gh #307):** the Swift app and Swift CLI were retired to `legacy/swift/` and their CI jobs removed. Where this page describes Swift builds, Swift CI jobs or `xcodebuild`, it is history. Current CI is described in the [README](../README.md#continuous-integration--deployment).
>
> **Last updated:** 2026-06-27
>
> **Status:** Migration is **feature-complete** for the core product. All major features
> have been ported from Swift to Rust + TypeScript, and several items previously listed as
> outstanding have since landed and been verified against the code:
> - JSON-plugin **and** Protocol Dictionary decoders — **done** in Rust, wired into the UI, tested
> - Modbus **active client** (FC01–07, FC0F, FC10; register interpretation; polling; RTU/ASCII/TCP/TCP-tunnel) — **done**
> - Rust CLI — **21 subcommands** (full Swift parity + `router`/`modbus`), shell completions, and `--json` output
> - Windows — now a **first-class platform**: named-pipe IPC implemented + tested, Windows CI (build + unit test) and a smoke E2E job
>
> **What remains** (tracked as GitHub issues — see §6): Modbus **server/simulator** UI
> exposure ([#24](https://github.com/gchen19/Binate/issues/24)), keyboard-shortcut
> customization ([#25](https://github.com/gchen19/Binate/issues/25)), full Windows E2E
> (serial + scripting specs) ([#26](https://github.com/gchen19/Binate/issues/26)), MCP
> server v2 ([#27](https://github.com/gchen19/Binate/issues/27)), and a Phase 6 polish
> backlog ([#28](https://github.com/gchen19/Binate/issues/28)–[#33](https://github.com/gchen19/Binate/issues/33)).
>
> **Goal:** Replace the Swift CLI backend + macOS-only SwiftUI frontend with a fully cross-platform Rust + TypeScript stack via Tauri. One codebase produces native apps for Linux, Windows, and macOS.

## 1. Architecture

### Original (Swift-dependent) — superseded

> This was the starting point. The relay was removed in Phase 1; the app now runs the
> **Target** architecture below (native Rust backend, no Swift dependency).

```
┌─────────────────────────────┐
│  Tauri (Rust) — thin relay  │
│  spawns binate-cli (Swift)  │
│  forwards JSON over socket  │
├─────────────────────────────┤
│  binate-cli (Swift binary) │  ← runtime dependency
│  SerialConnection (termios) │
│  Protocol decoders          │
│  ScriptServer (Unix socket) │
├─────────────────────────────┤
│  React + xterm.js frontend  │
└─────────────────────────────┘
```

**Problems:**
- Users need Swift runtime or a bundled binate-cli binary
- Three languages (Swift + Rust + TypeScript)
- Socket relay adds latency and a failure point
- `#if os(Linux)` / `#if os(macOS)` branching throughout Swift code
- Debugging spans three language runtimes

### Target (Rust + TypeScript only)

```
┌─────────────────────────────────────┐
│  React + TypeScript Frontend        │
│  xterm.js, Phosphor Icons, panels   │
├─────────────────────────────────────┤
│  Tauri IPC (built-in, no socket)    │
├─────────────────────────────────────┤
│  Rust Backend (all logic)           │
│  serialport crate (all platforms)   │
│  Protocol decoders                  │
│  Hex store, decoder engine          │
│  Transfer protocols                 │
│  Python scripting bridge            │
│  CLI (clap) — optional              │
└─────────────────────────────────────┘
```

**Benefits:**
- One `cargo tauri build` → Linux (.deb, .AppImage), Windows (.msi, .exe), macOS (.dmg, .app)
- No platform-specific code — `serialport` crate abstracts termios/Win32/IOKit
- Two languages instead of three
- Direct function calls instead of socket relay (lower latency)
- Tauri binary ~5MB (vs Electron ~150MB)

---

## 2. Technology Stack

| Layer | Technology | Role |
|-------|-----------|------|
| UI framework | React + TypeScript | All views and interactions |
| Terminal emulator | xterm.js | VT100/ANSI rendering |
| Icons | Phosphor Icons (`@phosphor-icons/react`) | MIT licensed, 7000 icons, 6 weights |
| App shell | Tauri 2.x | Native window, IPC, file dialogs, menus |
| Serial I/O | `serialport` crate (Rust) | Cross-platform serial port access |
| CLI (optional) | `clap` crate (Rust) | Drop-in replacement for Swift ArgumentParser CLI |
| Build | Vite (frontend) + Cargo (backend) | `cargo tauri build` for all platforms |

### Icon Library: Phosphor Icons

Replaces Apple's SF Symbols (macOS-only, license-restricted).

**Key mappings:**

| SF Symbol | Phosphor | Use |
|-----------|----------|-----|
| `cable.connector` | `PlugsConnected` | Serial connection |
| `network` | `Globe` | SSH connection |
| `terminal` | `Terminal` | Shell session |
| `arrow.left.arrow.right` | `ArrowsLeftRight` | Router/sniffer |
| `gauge.with.dots.needle.33percent` | `Gauge` | Modbus client |
| `gearshape` | `Gear` | Settings |
| `play.fill` / `pause.fill` / `stop.fill` | `Play` / `Pause` / `Stop` | Script control |
| `exclamationmark.triangle` | `Warning` | Alerts |
| `xmark` | `X` | Close |
| `xmark.circle.fill` | `XCircle` | Error |
| `checkmark.circle.fill` | `CheckCircle` | Success |
| `magnifyingglass` | `MagnifyingGlass` | Search |
| `trash` | `Trash` | Delete |
| `pencil` | `Pencil` | Edit |
| `plus` | `Plus` | Add |
| `doc.on.doc` | `CopySimple` | Copy |
| `folder` | `Folder` | Open file |
| `waveform` | `Waveform` | Decoder |
| `bolt.fill` | `Lightning` | Break signal |
| `arrow.clockwise` | `ArrowClockwise` | Refresh/reconnect |
| `arrow.down.doc` | `DownloadSimple` | Receive file |
| `arrow.up.doc` | `UploadSimple` | Send file |
| `key` | `Key` | SSH keys |
| `paintbrush` | `Paintbrush` | Themes |
| `list.bullet.rectangle` | `List` | Log view |
| `number` | `Hash` | Hex view |
| `info.circle` | `Info` | Info |
| `rectangle.split.2x1` | `SplitHorizontal` | Split pane |

---

## 3. Migration Phases

### Phase 0: Scaffold (DONE)

- [x] Tauri project created (`bothwire-ui/`)
- [x] React + TypeScript + Vite configured
- [x] xterm.js integrated with terminal rendering
- [x] Basic toolbar (port picker, baud, connect/disconnect)
- [x] Rust backend spawns binate-cli and relays via socket
- [x] Builds on Linux (`.deb` and binary produced)

### Phase 1: Native Rust Serial I/O (DONE)

**Goal:** Eliminate binate-cli dependency. The Tauri app handles serial I/O directly.

- [x] Add `serialport` crate to Cargo.toml
- [x] Implement `serial.rs` — open, configure, read, write, close
- [x] Port enumeration via `serialport::available_ports()` (replaces sysfs scanning + IOKit)
- [x] Background read thread → push RX data to frontend via Tauri events
- [x] Keyboard input from xterm.js → write to serial port
- [x] DTR/RTS control, modem status reading
- [x] Break signal
- [x] Baud rate + config (data bits, stop bits, parity, flow control)
- [x] Disconnect detection + auto-reconnect
- [x] Remove binate-cli spawn/relay code

### Phase 2: Connection UI (DONE)

**Goal:** Match macOS ConnectionSheet.swift functionality.

- [x] Connection dialog (modal) — ConnectionDialog component
  - [x] Serial tab: port dropdown, baud, data bits, stop bits, parity, flow control
  - [x] SSH tab: host, port, username, key file
  - [x] Shell tab: local shell
  - [x] Router tab: serial-to-serial bridge configuration
- [x] Sidebar with session list — Sidebar component
  - [x] Session icons (Phosphor: PlugsConnected, Globe, Terminal, ArrowsLeftRight)
  - [x] Add / close / switch sessions
- [x] Multi-session support (multiple serial ports open simultaneously)
- [x] Connection profiles (save/load named configurations) — ProfileManager component

### Phase 3: Terminal + Status Bar (DONE)

**Goal:** Match SessionContainerView.swift and status bar.

- [x] xterm.js terminal with proper theming
- [x] Local echo toggle
- [x] Line ending configuration (CR, LF, CRLF)
- [x] Status bar — StatusBar component
  - [x] TX/RX byte counters
  - [x] CTS/DSR/DCD/RI modem signal LEDs
  - [x] Connection state indicator
- [x] Toolbar buttons
  - [x] DTR/RTS toggles
  - [x] Send break
  - [x] Clear terminal
- [x] Find in terminal
- [x] Send file (plain text, line-by-line)
- [x] Drag-and-drop file sending

### Phase 4: Protocol Decoders (DONE)

**Goal:** Port all protocol decoders from Swift to Rust.

- [x] Core types: `DecodedMessage`, `ProtocolDecoder` trait, `DecoderEngine`
- [x] AT command decoder
- [x] NMEA 0183 decoder (checksum validation, field breakdown)
- [x] Modbus RTU decoder (CRC16 validation)
- [x] Modbus ASCII decoder (LRC validation)
- [x] Binary frame decoder (configurable start bytes, length field, checksum)
- [x] JSON plugin decoder (user-defined regex/hex patterns) — `decoders/json_plugin.rs`, import/delete UI in `SettingsPanel.tsx`, tested
- [x] Protocol dictionary decoder (JSON schema-driven) — `decoders/protocol_dictionary.rs` (multi-framing, bitfields, sequential extraction, legacy-AT migration), import UI, tested
- [x] Decoder pane UI — DecoderPane component
  - [x] Expandable message list
  - [x] Field breakdown
  - [x] Search / filter
  - [x] Auto-scroll
  - [x] Enable/disable per decoder
  - [x] ANSI injection toggle
- [x] Decoder settings panel

### Phase 5: Hex View (DONE)

**Goal:** Port HexDataStore and HexView.

- [x] `hex_store.rs` in Rust — accumulate RX/TX bytes, format hex lines
- [x] Hex view panel — HexView component
  - [x] Direction column (TX/RX with color)
  - [x] Hex bytes column
  - [x] ASCII column
  - [x] Auto-scroll
  - [x] Search
  - [x] Copy selection
- [x] Hex export (plain text + HTML with colors)

### Phase 6: Session Logging (DONE)

**Goal:** Port SessionLogger and CompanionLogger.

- [x] `logger.rs` — raw logging (bytes as received)
- [x] Timestamped logging (ISO-8601 per line)
- [x] Companion logs (decoder + hex in separate files)
- [x] HTML export with colors (LogPalette equivalent)
- [x] Log start/stop from toolbar

### Phase 7: Transfer Protocols (DONE)

**Goal:** Port XMODEM, YMODEM, ZMODEM.

- [x] XMODEM send/receive with progress
- [x] YMODEM send/receive with progress
- [x] ZMODEM send/receive with progress
- [x] Transfer progress overlay UI — TransferProgress component
- [x] CRC computation (CRC16, CRC32)

### Phase 8: Scripting Bridge (DONE)

**Goal:** Port Python scripting support.

- [x] `script_server.rs` — Unix domain socket server in Rust (Linux/macOS)
- [x] JSON command protocol (same wire format as Swift version)
- [x] Python `bothwire` client package — same API on every OS; the transport is
      a Unix domain socket on macOS/Linux and a named pipe on Windows (gh #46)
- [x] Script panel UI — ScriptPanel component (output log with pass/fail, state indicator)
- [x] Batch script runner
- [x] Pause/resume/step execution control
- [x] Named pipes for Windows — implemented in `ipc.rs` (via the `interprocess` crate, `\\.\pipe\bothwire-{name}`, `cfg(windows)`-gated) and tested. The Python bridge speaks the same JSON protocol on Windows but over the named pipe: `scripts.rs` resolves the interpreter via the `py`/`python` launcher (no `python3` on stock Windows) and `python/bothwire/client.py` opens the pipe instead of `AF_UNIX` (gh #46). Known constraint: Windows named pipes have no read timeout, so clients must disconnect before `server.stop()` joins the listener thread.

### Phase 9: Advanced Features (MOSTLY DONE)

**Goal:** Port remaining features for full parity with macOS app.

- [x] Router/sniffer mode — `router.rs` + RouterView component
  - [x] Router traffic log view
  - [x] Bidirectional forwarding
  - [x] Throttling, emergency stop
- [x] Modbus active client (polling mode) — `modbus/client.rs` + `ModbusClientPanel.tsx`
  - [x] FC01-FC07, FC0F, FC10
  - [x] Register data interpretation (UInt16/Int16/hex/binary/Int32/UInt32/Float32, word order)
  - [x] Polling mode (`start_polling`/`stop_polling`)
  - [x] Transports: Serial RTU, Serial ASCII, Modbus TCP (MBAP), RTU-over-TCP tunnel
  - [x] Annotated frame log; address-notation toggle (zero-based vs 4xxxx)
  - [ ] Server/simulator mode — backend exists (`modbus/server/`) but **not exposed to the UI/CLI** ([#24](https://github.com/gchen19/Binate/issues/24))
- [x] SSH support via `portable-pty` crate — `pty_session.rs`
- [x] Local shell sessions via `portable-pty` crate
- [x] Macro editor and runner — `macros.rs` + MacroEditor/MacroList components
- [x] Settings/preferences panel — `settings.rs` + SettingsPanel component
  - [x] Font, colors, terminal size
  - [x] Scrollback size
  - [ ] Keyboard shortcut customization — design doc only (`docs/keyboard-shortcut-customization.md`), not yet implemented ([#25](https://github.com/gchen19/Binate/issues/25))

### Phase 3.5: Router UI Polish (DONE, 2026-04-12 → 2026-04-15)

**Goal:** Bring the Tauri Router view to visual parity with the Swift reference (see `docs/RouterGUI-SwiftReference.md`).

- [x] Phase 1 — `ResizableSplitter` component for draggable pane resizing
- [x] Phase 2 — Router 3-row status bar with per-port config and modem LEDs (`RouterStatusBar`)
- [x] Phase 3 — Connection dialog overhaul; router promoted to a main session type
- [x] Phase 4 — Alert banners (`AlertBanner`) and segmented direction filter (`SegmentedControl`)
- [x] Phase 5 — Hex + Decoder side panes inside `RouterView`
- [x] Phase 6 — Sidebar context menu (`ContextMenu`) and distinct router icon
- [x] Phase 7 — Extract `App.tsx` state into custom hooks (`usePanelVisibility`, `useSerialControls`)
- [x] Follow-up fixes — router hex/decoder pane visibility, Modbus-tab overflow in connection dialog, USB cleanup, dialog scroll, per-session toolbars, close-freeze

### Phase 10: Rust CLI (DONE)

**Goal:** Replace Swift CLI with Rust CLI using `clap`.

- [x] `clap` command structure — **21 subcommands** in `bin/bothwire.rs`
- [x] Shares Rust backend library (serial, decoders, hex, transfers)
- [x] `bothwire direct <port>` headless mode
- [x] All Swift CLI commands ported: ports, send, hex, decoders, config, settings, info, status, buffer, break, modem, receive, log, script, follow, sessions, profiles
- [x] Plus extras beyond the Swift CLI: `router` (bridge/sniff) and `modbus` (client/server)
- [x] Shell completions via `clap_complete` (`bothwire completions <shell>` — bash/zsh/fish/PowerShell/elvish)
- [x] JSON output mode (`--json`, per-command flag honored across commands)

**Note:** The Rust CLI now matches the Swift CLI's full command set (and adds `router`/`modbus`). The Swift CLI continues to work independently on macOS and Linux.

---

## 4. What Happens to the Swift Code

| Component | Fate | Status |
|-----------|------|--------|
| macOS SwiftUI app | Keep running as-is (native experience) | Active |
| Swift CLI (binate-cli) | Keep working independently on macOS + Linux | Active (19 commands, 743 tests) |
| Swift models (decoders, transfers) | Reference implementation — Rust port complete | Rust has ~300+ tests |
| Swift tests (743) | Continue running in CI alongside Rust tests | Active in CI |
| `#if os(Linux)` guards | Still used by Swift CLI on Linux | Active |
| CombineShim.swift | Still used by Swift CLI on Linux | Active |

The Swift codebase continues to serve macOS users who prefer the native app and provides the full-featured CLI on Linux. The Tauri app is the cross-platform GUI version.

Once the Tauri app reaches full UI polish, the SwiftUI app can optionally be retired and macOS users would get the Tauri version (which uses native WKWebView and looks good on macOS too).

---

## 5. Build & Distribution

### Development

```bash
cd bothwire-ui
npm install                    # Frontend deps (once)
cargo tauri dev                # Dev mode with hot-reload
```

### Production builds

```bash
cargo tauri build              # Release build for current platform
```

**Output per platform:**

| Platform | Artifacts |
|----------|-----------|
| Linux | `.deb`, `.rpm`, `.AppImage` |
| Windows | `.msi`, `.exe` (portable) |
| macOS | `.dmg`, `.app` |

### CI (GitHub Actions)

The CI pipeline runs (across hosted + self-hosted runners):

| Job | What | Tests |
|-----|------|-------|
| Tauri Rust+TS | `cargo test` + `npm test` | ~300+ Rust, ~100+ TS |
| Linux Swift | `swift build` + `swift test` | 743 Swift |
| macOS Build | `xcodebuild build` | Build verification |
| macOS Tests | `xcodebuild test` | Full Swift suite |
| Tauri (Windows) | `cargo clippy -D warnings` + `cargo test` + `tauri build --debug` | Rust unit tests (incl. named-pipe IPC) |
| E2E (Windows) | drives the `.exe` via `tauri-driver` + `msedgedriver` + WebView2 | **smoke spec only** |

**Windows E2E gap:** only the smoke spec (render window + click "New Connection") runs on
Windows. The `batch-debug`, `interactive-debug`, and `scripting` specs need the POSIX-only
pty `virtual-serial.py` harness from `scripts/e2e.sh` ported to Windows
([#26](https://github.com/gchen19/Binate/issues/26)). See `docs/WindowsBuildSetup.md` and
`docs/WindowsRunnerSetup.md`.

---

## 6. Estimated Effort

| Phase | Scope | Status |
|-------|-------|--------|
| Phase 0 — Scaffold | Tauri project, React, xterm.js | **DONE** |
| Phase 1 — Rust serial I/O | Replace Swift relay with `serialport` crate | **DONE** |
| Phase 2 — Connection UI | Dialog, sidebar, profiles | **DONE** |
| Phase 3 — Terminal + status | xterm.js polish, toolbar, status bar | **DONE** |
| Phase 4 — Decoders | AT, NMEA, Modbus RTU/ASCII, Frame, JSON-plugin, Dictionary + UI | **DONE** |
| Phase 5 — Hex view | Hex store + UI | **DONE** |
| Phase 6 — Logging | Logger + companion | **DONE** |
| Phase 7 — Transfers | XMODEM/YMODEM/ZMODEM + CRC | **DONE** |
| Phase 8 — Scripting | Socket server (incl. Windows named pipes) + Python bridge | **DONE** |
| Phase 9 — Advanced | Router, SSH, shell, macros, settings, Modbus client | **DONE** (Modbus server-sim UI + keybindings TBD) |
| Phase 10 — Rust CLI | 21 clap subcommands | **DONE** (full Swift parity + router/modbus) |

**Remaining work** (each tracked as a GitHub issue):
- Modbus server/simulator UI exposure — [#24](https://github.com/gchen19/Binate/issues/24)
- Keyboard shortcut customization — [#25](https://github.com/gchen19/Binate/issues/25)
- Full Windows E2E (serial + scripting specs) — [#26](https://github.com/gchen19/Binate/issues/26)
- MCP server v2 (streaming tools, router tools, `direct_connect`) — [#27](https://github.com/gchen19/Binate/issues/27)
- Multi-protocol buses (SPI/I²C/SDIO via FTDI MPSSE) epic — [#28](https://github.com/gchen19/Binate/issues/28)
- Phase 6 polish: tabbed UI [#29](https://github.com/gchen19/Binate/issues/29), echo TX as gray [#30](https://github.com/gchen19/Binate/issues/30), custom hex coloring [#31](https://github.com/gchen19/Binate/issues/31), display latency [#32](https://github.com/gchen19/Binate/issues/32), localization [#33](https://github.com/gchen19/Binate/issues/33)

---

## 7. Key Decisions

### Decided

- **UI framework:** React + TypeScript (not Vue/Svelte — larger ecosystem, better tooling)
- **Terminal:** xterm.js (industry standard, used by VS Code)
- **Icons:** Phosphor Icons (MIT, 7000 icons, 6 weights, React package)
- **App shell:** Tauri 2.x (not Electron — lighter, native webview)
- **Serial I/O:** `serialport` crate (not direct termios — cross-platform)

### Decided (during migration)

- **SSH/Shell:** `portable-pty` crate (cross-platform PTY support)

### Decided (Windows)

- **Windows IPC:** named pipes (via the `interprocess` crate), `cfg(windows)`-gated in `ipc.rs`. Implemented and tested. The Python scripting bridge keeps the same API/protocol on Windows but connects over the named pipe (`py`/`python` launcher in `scripts.rs`, pipe client in `client.py`; gh #46).

### Open

- **macOS native app:** Keep indefinitely or sunset after UI polish — decide later
