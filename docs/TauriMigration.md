# Tauri Migration — Rust + TypeScript Cross-Platform Rewrite

> **Last updated:** 2026-04-10
>
> **Goal:** Replace the Swift CLI backend + macOS-only SwiftUI frontend with a fully cross-platform Rust + TypeScript stack via Tauri. One codebase produces native apps for Linux, Windows, and macOS.

## 1. Architecture

### Current (Swift-dependent)

```
┌─────────────────────────────┐
│  Tauri (Rust) — thin relay  │
│  spawns macterm-cli (Swift)  │
│  forwards JSON over socket  │
├─────────────────────────────┤
│  macterm-cli (Swift binary) │  ← runtime dependency
│  SerialConnection (termios) │
│  Protocol decoders          │
│  ScriptServer (Unix socket) │
├─────────────────────────────┤
│  React + xterm.js frontend  │
└─────────────────────────────┘
```

**Problems:**
- Users need Swift runtime or a bundled macterm-cli binary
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

- [x] Tauri project created (`macterm-ui/`)
- [x] React + TypeScript + Vite configured
- [x] xterm.js integrated with terminal rendering
- [x] Basic toolbar (port picker, baud, connect/disconnect)
- [x] Rust backend spawns macterm-cli and relays via socket
- [x] Builds on Linux (`.deb` and binary produced)

### Phase 1: Native Rust Serial I/O

**Goal:** Eliminate macterm-cli dependency. The Tauri app handles serial I/O directly.

- [ ] Add `serialport` crate to Cargo.toml
- [ ] Implement `serial.rs` — open, configure, read, write, close
- [ ] Port enumeration via `serialport::available_ports()` (replaces sysfs scanning + IOKit)
- [ ] Background read thread → push RX data to frontend via Tauri events
- [ ] Keyboard input from xterm.js → write to serial port
- [ ] DTR/RTS control, modem status reading
- [ ] Break signal
- [ ] Baud rate + config (data bits, stop bits, parity, flow control)
- [ ] Disconnect detection + auto-reconnect
- [ ] Remove macterm-cli spawn/relay code

**Rust crates needed:**
```toml
serialport = "4"
```

**Verification:**
- Open FTDI port, send data, verify loopback
- Port discovery shows device with friendly names
- Modem signals readable
- Disconnect/reconnect works

### Phase 2: Connection UI

**Goal:** Match macOS ConnectionSheet.swift functionality.

- [ ] Connection dialog (modal)
  - Serial tab: port dropdown, baud, data bits, stop bits, parity, flow control
  - SSH tab: host, port, username, key file (future)
  - Shell tab: local shell (future)
- [ ] Sidebar with session list
  - Session icons (Phosphor: PlugsConnected, Globe, Terminal)
  - Add / close / switch sessions
  - Right-click context menu
- [ ] Multi-session support (multiple serial ports open simultaneously)
- [ ] Connection profiles (save/load named configurations)

### Phase 3: Terminal + Status Bar

**Goal:** Match SessionContainerView.swift and status bar.

- [ ] xterm.js terminal with proper theming
- [ ] Local echo toggle
- [ ] Line ending configuration (CR, LF, CRLF)
- [ ] Status bar
  - TX/RX byte counters
  - CTS/DSR/DCD/RI modem signal LEDs
  - Connection state indicator
- [ ] Toolbar buttons
  - DTR/RTS toggles
  - Send break (Ctrl+B)
  - Clear terminal
- [ ] Find in terminal (Ctrl+F)
- [ ] Send file (plain text, line-by-line)
- [ ] Drag-and-drop file sending

### Phase 4: Protocol Decoders (Rust)

**Goal:** Port all protocol decoders from Swift to Rust.

- [ ] Core types: `DecodedMessage`, `ProtocolDecoder` trait, `DecoderEngine`
- [ ] AT command decoder
- [ ] NMEA 0183 decoder (checksum validation, field breakdown)
- [ ] Modbus RTU decoder (CRC16 validation)
- [ ] Modbus ASCII decoder (LRC validation)
- [ ] Binary frame decoder (configurable start bytes, length field, checksum)
- [ ] JSON plugin decoder (user-defined regex/hex patterns)
- [ ] Protocol dictionary decoder (JSON schema-driven)
- [ ] Decoder pane UI
  - Expandable message list
  - Field breakdown
  - Search / filter
  - Auto-scroll
  - Enable/disable per decoder
  - ANSI injection toggle
- [ ] Decoder settings panel

### Phase 5: Hex View (Rust)

**Goal:** Port HexDataStore and HexView.

- [ ] `HexStore` in Rust — accumulate RX/TX bytes, format hex lines
- [ ] Hex view panel (split pane below terminal)
  - Direction column (TX/RX with color)
  - Hex bytes column
  - ASCII column
  - Auto-scroll
  - Search
  - Copy selection
- [ ] Hex export (plain text + HTML with colors)

### Phase 6: Session Logging

**Goal:** Port SessionLogger and CompanionLogger.

- [ ] Raw logging (bytes as received)
- [ ] Timestamped logging (ISO-8601 per line)
- [ ] Companion logs (decoder + hex in separate files)
- [ ] HTML export with colors (LogPalette equivalent)
- [ ] Log start/stop from toolbar

### Phase 7: Transfer Protocols (Rust)

**Goal:** Port XMODEM, YMODEM, ZMODEM.

- [ ] XMODEM send/receive with progress
- [ ] YMODEM send/receive with progress
- [ ] ZMODEM send/receive with progress
- [ ] Transfer progress overlay UI
- [ ] CRC computation (CRC16, CRC32)

### Phase 8: Scripting Bridge

**Goal:** Port Python scripting support.

- [ ] Unix domain socket server in Rust (Linux/macOS) or named pipes (Windows)
- [ ] JSON command protocol (same wire format as Swift version)
- [ ] Python `macterm` client package works unchanged
- [ ] Script panel UI (output log with pass/fail, state indicator)
- [ ] Batch script runner
- [ ] Pause/resume/step execution control

### Phase 9: Advanced Features

**Goal:** Port remaining features for full parity with macOS app.

- [ ] Router/sniffer mode (serial-to-serial bridge)
  - Router traffic log view
  - Bidirectional forwarding
  - Throttling, emergency stop
- [ ] Modbus client
  - FC01-FC07, FC0F, FC10
  - Register data interpretation
  - Polling mode
- [ ] SSH support (via `russh` crate or system `ssh` binary)
- [ ] Local shell sessions
- [ ] Macro editor and runner
- [ ] SSH key management
- [ ] Settings/preferences panel
  - Font, colors, terminal size
  - Keyboard shortcuts
  - Scrollback size

### Phase 10: CLI Rewrite (Optional)

**Goal:** Replace Swift CLI with Rust CLI using `clap`.

- [ ] `clap` command structure matching current 19 subcommands
- [ ] Shares Rust backend library (serial, decoders, hex, transfers)
- [ ] Shell completions via `clap_complete`
- [ ] `macterm direct <port>` headless mode
- [ ] `macterm ports`, `macterm send`, etc.
- [ ] JSON output mode (`--json`)

**Note:** This is optional — the Swift CLI continues to work independently. But having a single Rust binary for both GUI and CLI simplifies distribution.

---

## 4. What Happens to the Swift Code

| Component | Fate | When |
|-----------|------|------|
| macOS SwiftUI app | Keep running as-is | Indefinitely (native experience) |
| Swift CLI (macterm-cli) | Keep working independently | Indefinitely |
| Swift models (decoders, transfers) | Reference implementation during Rust port | Until Phase 4-7 complete |
| Swift tests (743) | Verify parity during migration | Until Rust tests match |
| `#if os(Linux)` guards | No longer needed once Rust handles serial | After Phase 1 |
| CombineShim.swift | No longer needed | After Phase 1 |

The Swift codebase doesn't need to be deleted — it continues to serve macOS users who prefer the native app. The Tauri app is the cross-platform version.

Alternatively, once Tauri reaches full parity, the SwiftUI app can be retired and macOS users get the Tauri version (which uses native WKWebView and looks good on macOS too).

---

## 5. Build & Distribution

### Development

```bash
cd macterm-ui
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

```yaml
strategy:
  matrix:
    include:
      - os: ubuntu-24.04
      - os: windows-latest
      - os: macos-latest
```

Each runner builds the Tauri app natively. No cross-compilation needed.

---

## 6. Estimated Effort

| Phase | Scope | Effort |
|-------|-------|--------|
| Phase 0 — Scaffold | Done | Done |
| Phase 1 — Rust serial I/O | Replace Swift relay | Small |
| Phase 2 — Connection UI | Dialog, sidebar, profiles | Medium |
| Phase 3 — Terminal + status | xterm.js polish, toolbar, status bar | Medium |
| Phase 4 — Decoders | Port 7 decoders + engine to Rust | Large |
| Phase 5 — Hex view | Port hex store + UI | Medium |
| Phase 6 — Logging | Port logger + companion | Small |
| Phase 7 — Transfers | Port XMODEM/YMODEM/ZMODEM | Medium |
| Phase 8 — Scripting | Port socket server + Python bridge | Medium |
| Phase 9 — Advanced | Router, Modbus client, SSH, macros | Large |
| Phase 10 — CLI rewrite | Optional Rust CLI | Medium |

**Critical path:** Phases 1-3 get you a usable serial terminal on all platforms. Phases 4-6 reach feature parity for most users. Phases 7-9 reach full parity with the macOS app.

---

## 7. Key Decisions

### Decided

- **UI framework:** React + TypeScript (not Vue/Svelte — larger ecosystem, better tooling)
- **Terminal:** xterm.js (industry standard, used by VS Code)
- **Icons:** Phosphor Icons (MIT, 7000 icons, 6 weights, React package)
- **App shell:** Tauri 2.x (not Electron — lighter, native webview)
- **Serial I/O:** `serialport` crate (not direct termios — cross-platform)

### Open

- **State management:** React Context vs Zustand vs Jotai — decide in Phase 2
- **Styling:** CSS modules vs Tailwind vs styled-components — decide in Phase 2
- **SSH:** `russh` crate (pure Rust) vs system `ssh` binary — decide in Phase 9
- **macOS native app:** Keep indefinitely or sunset after parity — decide later
