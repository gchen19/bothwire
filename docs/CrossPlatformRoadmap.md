# Cross-Platform Roadmap — Bothwire on Linux & Windows

> **Last updated:** 2026-05-29

## 1. Executive Summary

Bothwire is a USB/serial terminal application. The original macOS version is built with SwiftUI, AppKit, and direct POSIX I/O. Cross-platform support is now achieved via a **Tauri migration** (Rust backend + React/TypeScript frontend) that produces native apps for Linux, Windows, and macOS from a single codebase.

The Tauri migration is **complete** across all three platforms as of May 2026: macOS, Linux, and Windows all build, test, and run; CI gates every platform on every push/PR; CD publishes release artifacts for all three. The Swift CLI also compiles and runs on Linux. Remaining work is UI polish, the Modbus active client, and hardware-in-the-loop testing on Windows with a real USB serial adapter.

This document lays out the phasing, key decisions, and trade-offs.

### Tauri Migration — Complete

The cross-platform rewrite to **Rust + TypeScript via Tauri** is feature-complete as of April 2026:

- **Rust backend** (`bothwire-ui/src-tauri/`): serial.rs, pty_session.rs, session.rs, decoders/ (AT, NMEA, Modbus RTU/ASCII, Frame), hex_store.rs, logger.rs, transfer/ (XMODEM/YMODEM/ZMODEM + CRC), macros.rs, script_server.rs, profiles.rs, settings.rs, router.rs
- **Rust CLI** (`bothwire-ui/src-tauri/bin/bothwire.rs`): 8 clap subcommands (ports, direct, send, hex, decoders, settings, info, status)
- **React frontend**: 13 components (Sidebar, ConnectionDialog with Serial/SSH/Shell/Router tabs, StatusBar, HexView, DecoderPane, ScriptPanel, MacroEditor, MacroList, ProfileManager, SettingsPanel, RouterView, TransferProgress)
- **Multi-session support** with per-session isolation (hex, decoder, logger, script server)
- **SSH/Shell sessions** via portable-pty crate
- **Connection profiles** with persistence
- **Settings persistence** (~/.config/bothwire/)
- **~300+ Rust tests, ~100+ TypeScript tests**

### Swift CLI on Linux — Complete

The Swift CLI (all 5 phases plus Linux port) is **fully working** on Ubuntu 24.04 / Swift 6.0.3:

- **19 CLI subcommands** all work on Linux
- **743 unit tests** pass on Linux (`swift test`)
- **FTDI FT232R** hardware verified (loopback, port discovery via sysfs)
- **CombineShim** for non-Apple platforms
- **DispatchSourceTimer** fixes for headless mode

### CI Pipeline — 4 Jobs

GitHub Actions CI runs 4 jobs: Tauri Rust+TS, Linux Swift, macOS Build, macOS Tests.

```
Tauri (DONE) ──→ Rust backend (serial, decoders, transfers, router)
                    │
                    ├──→ React frontend (13 components)
                    │
                    ├──→ Rust CLI (8 subcommands)
                    │
                    └──→ Swift CLI on Linux (19 subcommands, 743 tests)
```

The key insight: **Rust + TypeScript replaces Swift for cross-platform.** The `serialport` crate abstracts termios/Win32/IOKit, eliminating all platform-specific serial code. One `cargo tauri build` produces native apps for all three platforms.

---

## 2. Current Platform Dependencies — Inventory

| Layer | macOS Mechanism | Portable? | Replacement Needed? |
|-------|----------------|-----------|-------------------|
| UI framework | SwiftUI + AppKit | No | Yes — complete rewrite |
| Terminal emulation | SwiftTerm (`NSView`) | No | Yes — renderer per platform |
| Serial port discovery | IOKit (`IOServiceMatching`) | No | Yes — per platform |
| Serial port I/O | POSIX termios + Darwin ioctls | Partial | Linux: minor tweaks. Windows: full rewrite |
| SSH/Shell launch | Foundation `Process` | Partial | Linux: works. Windows: partial |
| Scripting IPC | Unix domain sockets (`AF_UNIX`) | Partial | Linux: works. Windows: supported since Win10 1803 |
| Preferences | `UserDefaults` | Partial | Works on all via swift-corelibs-foundation |
| File system | `FileManager` | Partial | Works on all with path adjustments |
| Protocol decoders | Pure Swift | Yes | No changes needed |
| Transfer protocols (XMODEM/YMODEM/ZMODEM) | Pure Swift (byte streams) | Yes | No changes needed |
| Data models & stores | Pure Swift + Codable | Yes | No changes needed |
| Router/Sniffer engine | Pure Swift + SerialConnection callbacks | Partial | Needs SerialConnection protocol |
| Modbus client | Pure Swift + serial transport | Partial | Needs SerialConnection protocol |
| CompanionLogger | Pure Swift + FileManager | Yes | No changes needed |
| Protocol Dictionary Decoder | Pure Swift + Codable JSON | Yes | No changes needed |
| Batch Script Runner | Pure Swift + Process | Partial | Works on Linux; Windows TBD |

---

## 3. Key Decision Points

These architectural decisions should be made before significant implementation begins. Each has major downstream impact.

### Decision 1: UI Strategy

| Option | Description | Effort | Maintenance |
|--------|-------------|--------|-------------|
| **A. Native per platform** | Keep SwiftUI on macOS, build GTK for Linux, WinUI for Windows | Very High | 3 separate UIs |
| **B. Qt/C++ rewrite** | Single C++ codebase with Qt widgets | Very High | 1 UI but language change |
| **C. Web-based (Tauri + xterm.js)** | Rust backend + web frontend, single UI | Medium | 1 UI, web tech |
| **D. Web-based (Electron + xterm.js)** | Node backend + web frontend | Medium | 1 UI, heavier runtime |
| **E. Swift + experimental cross-platform UI** | SwiftCrossUI or Tokamak | High risk | Immature frameworks |

**Recommendation:** Option **C (Tauri + xterm.js)** offers the best effort-to-coverage ratio. Tauri provides native serial port access via Rust plugins, xterm.js is the industry-standard terminal emulator, and the web UI works identically across platforms. If native feel is paramount, option **A** preserves the best macOS experience but triples UI work.

### Decision 2: Serial I/O Library

| Option | Description | Platforms |
|--------|-------------|-----------|
| **A. Direct system calls** | POSIX termios on macOS/Linux, Win32 on Windows | All, but 2 implementations |
| **B. libserialport (C)** | Sigrok's cross-platform C library | All 3 via single API |
| **C. Rust serialport crate** | If going Tauri, use Rust's `serialport` crate | All 3 via single API |

**Recommendation:** If staying in Swift, option **A** with a protocol abstraction layer. If going Tauri, option **C** is natural. Option **B** works either way via C FFI.

### Decision 3: Language Strategy

| Option | Description |
|--------|-------------|
| **A. Stay in Swift everywhere** | Use Swift on Linux/Windows (official support since Swift 5.9) |
| **B. Swift core + Rust shell** | Keep model layer in Swift, wrap with Rust for Tauri integration |
| **C. Full rewrite in Rust** | Maximum cross-platform support, but throws away existing code |
| **D. Full rewrite in C++/Qt** | Proven cross-platform, but throws away existing code |

**Recommendation:** Option **A** if keeping native UIs. Option **B** if going Tauri. A full rewrite (C/D) is only justified if Swift tooling on Linux/Windows proves inadequate.

---

## 4. Phased Roadmap

### Foundation: CLI (COMPLETE)

All 5 CLI phases are done. The foundation for cross-platform work is in place:

- `AppControlServer` — app-level socket for session management
- `bothwire` CLI binary — 17 commands, Swift Argument Parser (compiles on Linux/Windows)
- Extended socket protocol — hex, decoder, log, config, script commands over IPC
- `HeadlessSession` — standalone serial session without GUI
- Streaming/follow mode — real-time event streaming via subscribe/unsubscribe
- Shell completions + persistent CLI config

**Code sharing** is implemented via `project.yml` source entries (macOS) and `Package.swift` (Linux/Windows). The `#if BINATE_GUI` compilation condition guards SwiftUI references in 8 model files. A `CombineShim.swift` provides `ObservableObject`/`@Published` stubs on platforms without Combine.

### Phase 0: Platform Abstraction Layer (COMPLETE)
**Goal:** Introduce platform abstraction protocols without changing behavior.

**Done:**
- [x] Create `Package.swift` for SwiftPM builds on Linux/Windows
- [x] `CombineShim.swift` — `ObservableObject`/`@Published` stubs for non-Apple platforms
- [x] `#if canImport(Combine)` guards on all 20 model files
- [x] `TermFlag` typealias bridging termios type differences (UInt vs tcflag_t)
- [x] `#if os(Linux)` / `#if os(macOS)` guards for platform-specific APIs
- [x] Glibc socket shims for `SOCK_STREAM`, `close`, `connect`
- [x] `swift build` and `swift test` work on Linux

**Note:** The formal PAL protocols (`SerialPortEnumerator`, `PlatformFactory`, etc.) were bypassed in favor of `#if os()` guards for Swift and the `serialport` crate for Rust. The Tauri migration makes formal Swift PAL protocols unnecessary — Rust's `serialport` crate handles all platform abstraction natively.

### Phase 1: Linux Support (COMPLETE)
**Goal:** Bothwire CLI builds and runs on Linux. Tauri GUI covers Linux.

#### 1a. CLI on Linux — COMPLETE
**Achieved on Ubuntu 24.04 / Swift 6.0.3 (April 2026):**
- [x] `swift build` compiles shared models + CLI (via `Package.swift`)
- [x] All 19 CLI subcommands work
- [x] `bothwire direct /dev/ttyUSB0 --baud 115200` — headless serial session
- [x] Serial loopback verified with FTDI FT232R hardware (TX/RX byte counters correct)
- [x] Socket protocol working (session_info, send, hex_dump, decoder_list, modem_status, get_buffer, get_config)
- [x] Linux port discovery via sysfs — friendly names, VID/PID, driver info
- [x] Phantom ttyS* ports filtered (sysfs type > 0)
- [x] 4 decoders registered (AT, NMEA, Modbus RTU, Modbus ASCII)
- [x] 743 unit tests pass on Linux (`swift test`)
- [x] Modem signals readable (CTS/DSR/DCD/RI)

**Lower-priority Swift CLI items not yet verified on Linux:**
- [ ] `bothwire direct` interactive mode (without `--background`)
- [ ] `--reconnect` flag (USB hotplug re-enumeration)
- [ ] `bothwire follow`, `bothwire hex dump --follow`, `bothwire decoders messages --follow`
- [ ] Python scripting bridge (`bothwire script run/batch`)
- [ ] Custom baud rates (needs `termios2` BOTHER implementation)
- [ ] Router engine bidirectional forwarding with real hardware
- [ ] HexDataStore flush (timer-based flush may need RunLoop on Linux)
- [ ] udev rules for serial port permissions (`dialout` group)

#### 1b. GUI for Linux — COMPLETE (Tauri)
- [x] Tauri app with React + xterm.js — single codebase covers Linux + Windows + macOS
- [x] 13 React components (Sidebar, ConnectionDialog, StatusBar, HexView, DecoderPane, ScriptPanel, MacroEditor, MacroList, ProfileManager, SettingsPanel, RouterView, TransferProgress)
- [x] Rust backend with all features (serial, decoders, hex, logging, transfers, router, scripting, macros, profiles, settings)
- [x] Builds on Linux producing `.deb` and `.AppImage`

#### 1c. System Integration
- [x] Temp paths work on Linux (`/tmp/`)
- [ ] Write udev rules for serial port permissions (`dialout` group)
- [x] `.deb` and `.AppImage` packaging via Tauri build
- [ ] Homebrew formula for CLI: `brew install bothwire-cli` (Linuxbrew)

### Phase 2: Windows Support (COMPLETE — except hardware-in-the-loop testing)
**Goal:** Tauri app builds, tests, and runs on Windows.

#### 2a. Tauri Build for Windows — BUILDS + TESTED IN CI
- [x] Tauri app compiles for Windows (produces `.msi` and `.exe`)
- [x] Rust `serialport` crate handles Win32 serial abstraction (no manual Win32 code needed)
- [x] Cross-platform local IPC: named pipes on Windows via the `interprocess` crate (see [`bothwire-ui/src-tauri/src/ipc.rs`](../bothwire-ui/src-tauri/src/ipc.rs))
- [x] `Tauri (Windows)` CI job: clippy + `cargo test` + `tauri build` on every push/PR
- [x] `E2E (Windows)` CI job: drives the real `.exe` via tauri-driver + msedgedriver + WebView2 (smoke spec)
- [ ] Hardware-in-the-loop testing with a real USB serial adapter on Windows
- [ ] Verify COM port enumeration + modem signal control with real hardware
- [ ] Test SSH/Shell sessions (OpenSSH bundled since Win10 1809)
- [ ] Test Python scripting bridge end-to-end on named pipes

#### 2b. GUI for Windows — COMPLETE (same Tauri app)
- [x] Same Tauri + React + xterm.js app — already done in Phase 1b
- [x] WebView2 (Chromium-based) included in Windows 10/11
- [x] WebView2 launch validated under `tauri-driver` + `msedgedriver` in CI

#### 2c. System Integration
- [x] `.msi` + NSIS `.exe` installer packaging via Tauri build (released as CD artifacts)
- [x] Path handling: Tauri uses `dirs` crate; the IPC layer abstracts the `/tmp/*.sock` vs `\\.\pipe\*` split
- [ ] SSH: rely on OpenSSH for Windows (bundled since Win10 1809)
- [ ] winget / Scoop / Chocolatey manifests

### Phase 3: CI/CD & Release Pipeline (COMPLETE)
**Goal:** Automated builds, tests, and releases for all three platforms.

- [x] GitHub Actions with 6 jobs: Tauri (Linux), Linux Swift CLI, E2E (Linux), macOS Build, macOS Tests, **Tauri (Windows)**, **E2E (Windows)**
- [x] Tauri (Linux) job runs `cargo clippy`, `cargo test`, vitest, `tauri build`
- [x] Tauri (Windows) job runs `cargo clippy`, `cargo test`, `tauri build` (vitest skipped — slow runner can't meet vitest's hardcoded 60s worker-start budget; TS tests are platform-agnostic and covered by the Linux job)
- [x] E2E (Windows) job drives the real `.exe` via tauri-driver + msedgedriver + WebView2
- [x] Linux Swift job runs `swift build` + `swift test` (743 tests)
- [x] macOS jobs run xcodebuild for native app + CLI
- [x] **Release CD** (`release.yml`) publishes artifacts for all three platforms: Linux `.deb` + binaries, Windows NSIS + MSI installers + portable `.exe`, and the Rust `bothwire` CLI + `bothwire-mcp` on Linux, macOS and Windows as `<name>-<os>-<arch>[.exe]` (gh #142; the Swift CLI is no longer a release asset), plus a unified `SHA256SUMS`
- [ ] Platform-specific code signing (macOS notarization, Windows Authenticode)

### Phase 4: Feature Parity & Polish (IN PROGRESS)
**Goal:** All platforms reach functional parity and feel native.

**Remaining work:**
- [ ] UI polish (styling, resizable panels, keyboard shortcuts, context menus)
- [ ] Modbus active client (polling — passive decoding is done)
- [ ] Windows hardware-in-the-loop testing with a real USB serial adapter (CI runtime path is green; physical-device verification remains)
- [ ] Keyboard shortcut customization (per-platform defaults)
- [ ] Native file dialogs and drag-and-drop
- [ ] System tray / menu bar integration
- [ ] Auto-update mechanism per platform
- [ ] Platform-specific USB hotplug notifications
- [ ] Accessibility (screen readers, high contrast)

### Combined Timeline Visualization

```
CLI (COMPLETE) ──→ XP Phase 0: PAL + Package.swift (COMPLETE)
                        │
                   ──→ XP Phase 1: Linux — CLI + Tauri GUI (COMPLETE)
                        │
                   ──→ XP Phase 2: Windows — Tauri builds + CI green (COMPLETE; hardware HIL remains)
                        │
                   ──→ XP Phase 3: CI/CD — 7-job pipeline + 3-platform CD (COMPLETE)
                        │
                   ──→ XP Phase 4: Polish — UI, Modbus client, Windows hardware HIL (IN PROGRESS)
```

---

## 5. Effort Estimates (Rough Order of Magnitude)

### CLI Foundation — COMPLETE

All 5 CLI phases are done (17 commands, headless mode, streaming, shell completions, CLI config).

### Cross-Platform (builds on CLI)

| Phase | Scope | Relative Effort | Status |
|-------|-------|----------------|--------|
| XP Phase 0 — PAL + Package.swift | Platform guards + SwiftPM build | Small–Medium | **COMPLETE** |
| XP Phase 1a — Linux CLI | termios port + device scanning + CLI compilation | Small–Medium | **COMPLETE** |
| XP Phase 1b — Linux GUI (Tauri) | Rust backend + React frontend | Large | **COMPLETE** |
| XP Phase 1c — Linux System | Packaging, paths, udev rules | Small | **MOSTLY COMPLETE** |
| XP Phase 2 — Windows | Tauri builds + CI + E2E green; HIL with real serial hardware remains | Medium | **COMPLETE** (HIL pending) |
| XP Phase 3 — CI/CD | 7-job GitHub Actions pipeline + 3-platform release CD | Medium | **COMPLETE** |
| XP Phase 4 — Polish | UI styling, Modbus client, Windows HIL testing | Large | **IN PROGRESS** |

**Validated:** The Tauri approach delivered. The Rust backend has ~300+ tests, the React frontend has ~100+ tests, and the Swift CLI on Linux has 743 tests. All major features are ported.

---

## 6. Risk Register

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Swift on Windows is too immature | Medium | High | Fall back to Rust or C++ for Windows-specific code |
| SwiftTerm parser can't be extracted | Low | Medium | Use xterm.js (web) or write a custom VT100 parser |
| Win32 serial edge cases (USB hotplug, custom baud) | Medium | Medium | Test with diverse hardware; use libserialport as fallback |
| Tauri + xterm.js performance for high-baud serial | Low | Medium | Benchmark early; optimize IPC between Rust backend and web frontend |
| Foundation `Process` on Windows is unreliable | Medium | Medium | Wrap `CreateProcess` directly as fallback |
| Maintaining 3-platform feature parity long-term | High | High | Invest in shared model layer; minimize platform-specific UI code |
| USB device permissions on Linux (dialout group) | Low | Low | Document in installation guide; provide udev rules file |

---

## 7. Success Criteria

### CLI Milestones

- [x] `bothwire direct /dev/ttyUSB0 --baud 115200` works on Linux *(verified April 2026, FTDI FT232R)*
- [x] `bothwire ports` enumerates serial devices on Linux with sysfs metadata *(verified)*
- [x] `swift test` passes on Linux *(743 tests, verified)*
- [x] Rust CLI (`bothwire`) with 8 clap subcommands (ports, direct, send, hex, decoders, settings, info, status)
- [ ] `bothwire direct COM3 --baud 115200` works on Windows *(Tauri builds, untested)*
- [ ] Windows end-to-end testing with real serial hardware

### Tauri GUI Milestones

- [x] Tauri app with full feature set (serial, SSH, shell, router, decoders, hex, logging, transfers, macros, scripting, profiles, settings)
- [x] 13 React components covering all major views
- [x] Multi-session support with per-session isolation
- [x] SSH/Shell sessions via portable-pty crate
- [x] Connection profiles with persistence
- [x] Builds on Linux producing `.deb` and `.AppImage`
- [x] Builds on macOS producing `.dmg` and `.app`
- [x] Builds on Windows producing `.msi` and `.exe` *(builds but untested)*
- [x] CI pipeline with 4 GitHub Actions jobs (~300+ Rust tests, ~100+ TS tests, 743 Swift tests)
- [ ] UI polish (styling, resizable panels, keyboard shortcuts, context menus)
- [ ] Modbus active client (polling mode — passive decoding is complete)
- [ ] Windows end-to-end testing with real serial hardware
