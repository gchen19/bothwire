# Cross-Platform Roadmap — MacTerm on Linux & Windows

> **Last updated:** 2026-04-09

## 1. Executive Summary

MacTerm is a native macOS USB/serial terminal application built with SwiftUI, AppKit, and direct POSIX I/O. Making it run on Linux and Windows requires work across three layers: **hardware access** (serial port discovery and I/O), **UI** (terminal rendering and application chrome), and **system services** (process management, IPC, file system).

Approximately **50% of the model layer** (protocol decoders, transfer protocols, data models, stores) is already platform-neutral Swift and can be shared unchanged. The remaining work is concentrated in serial I/O, device enumeration, terminal rendering, and the SwiftUI view layer.

This document lays out the phasing, key decisions, and trade-offs.

### CLI Foundation — Complete

The `macterm` CLI (all 5 phases) is **fully implemented** as of early 2026, providing:

- **17 app-connected commands** (sessions, ports, profiles, send, receive, buffer, modem, break, status, hex, decoders, follow, log, config, info, script run, script batch)
- **Headless mode** (`macterm direct <port>`) — standalone serial session without GUI
- **Streaming/follow mode** — real-time event streaming via subscribe/unsubscribe protocol
- **Socket-based architecture** — app-level (`/tmp/macterm-app.sock`) + per-session (`/tmp/macterm-{id}.sock`) IPC
- **Shell completions** — auto-generated for bash/zsh/fish via ArgumentParser
- **CLI config** — persistent defaults in `~/.config/macterm/cli.json`

**Code sharing** is implemented via `project.yml` source entries (the CLI target includes `MacTerm/Models/` with two exclusions: `FocusedValues.swift` and `TerminalAppearance.swift`). A formal `MacTermCore` framework was not extracted — instead, `#if MACTERM_GUI` compilation conditions guard SwiftUI references in 8 shared model files. This approach works but a `Package.swift` will be needed for `swift build` on Linux/Windows.

```
CLI (DONE) ──→ Cross-Platform Phase 0 (PAL protocols)
                    │
                    ├──→ Phase 1 (Linux serial + CLI on Linux = immediate value)
                    │
                    └──→ Phase 2 (Windows serial + CLI on Windows)
                    │
                    └──→ GUI work (platform-specific UIs, independent of CLI)
```

The key insight: **the CLI on Linux/Windows is useful even before any GUI exists.** A headless `macterm` that can open serial ports, send/receive data, run scripts, and expose a socket API covers the majority of automation and AI-agent use cases.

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
- `macterm` CLI binary — 17 commands, Swift Argument Parser (compiles on Linux/Windows)
- Extended socket protocol — hex, decoder, log, config, script commands over IPC
- `HeadlessSession` — standalone serial session without GUI
- Streaming/follow mode — real-time event streaming via subscribe/unsubscribe
- Shell completions + persistent CLI config

**Note on code sharing:** The CLI shares `MacTerm/Models/` via `project.yml` source entries (not a separate framework). The `#if MACTERM_GUI` compilation condition guards SwiftUI references in 8 files. A `Package.swift` for SwiftPM builds on Linux/Windows has not yet been created.

### Phase 0: Platform Abstraction Layer
**Goal:** Introduce platform abstraction protocols without changing behavior.

- Define Swift protocols: `SerialPortEnumerator`, `SerialPortConnection`, `IPCTransport`, `ProcessLauncher`, `PlatformPaths`
- Wrap current IOKit/termios code behind these protocols (`SerialPortManager` → `DarwinSerialPortEnumerator`, `SerialConnection` → `POSIXSerialConnection`)
- Wrap current Unix socket code behind `IPCTransport`
- Wrap current `Foundation.Process` usage behind `ProcessLauncher`
- Create `PlatformFactory` with macOS-only implementations
- Ensure all model code uses protocols, not concrete types
- The `#if MACTERM_GUI` guards already separate models from views — PAL adds the platform boundary within models
- All existing tests continue to pass (both `xcodebuild test` for app/CLI targets)
- Create `Package.swift` for SwiftPM builds on Linux/Windows

**Output:** Clean separation between platform-neutral and platform-specific code, plus `swift build` works.
**Estimated scope:** ~15 files modified, 5-7 new protocol/factory files, 1 new `Package.swift`.

### Phase 1: Linux Support
**Goal:** MacTerm CLI builds and runs on Linux. GUI follows.

#### 1a. CLI on Linux (Immediate Value)
- Compile shared models + `MacTermCLI` with `swift build` on Linux (via `Package.swift`)
- Implement `LinuxSerialPortEnumerator` (scan `/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`, `/dev/ttyAMA*`)
- Share `POSIXSerialConnection` with macOS (90% identical termios code)
- Linux-specific: `BOTHER` flag for custom baud rates via `termios2`
- Port modem signal ioctls (`TIOCMGET` etc. — identical on Linux)
- Verify Unix domain sockets, Foundation `Process`, and Python scripting bridge work
- Verify router engine, Modbus client, companion logger, and batch script runner work
- **Deliverable:** `macterm direct /dev/ttyUSB0 --baud 115200` works on Linux
- **Deliverable:** All 17 CLI commands work on Linux (with running GUI or headless)

#### 1b. UI for Linux (Separate Workstream)
- **If web-based:** Build Tauri app with xterm.js — one implementation covers Linux + Windows
- **If native:** Build GTK4 UI with VTE terminal widget (libvte)
- Implement sidebar, connection dialog, settings, toolbar
- Map all macOS keyboard shortcuts to Linux equivalents
- Connect UI to `MacTermCore` via the same socket protocol the CLI uses, or link directly

#### 1c. System Integration
- Adjust temp paths (`/tmp/` works on Linux)
- Write udev rules for serial port permissions (`dialout` group)
- Package as `.deb`, `.rpm`, AppImage, and/or Flatpak
- Homebrew formula for CLI: `brew install macterm-cli` (Linuxbrew)

### Phase 2: Windows Support
**Goal:** MacTerm CLI builds and runs on Windows. GUI follows.

#### 2a. CLI on Windows (Immediate Value)
- Compile `MacTermCore` + `MacTermCLI` with `swift build` on Windows
- Implement `WindowsSerialPortEnumerator` using `SetupDiGetClassDevs` to enumerate COM ports
- Implement `Win32SerialConnection` using Win32 serial API:
  - `CreateFile("\\\\.\\COM3")` for port open
  - `DCB` struct + `SetCommState()` for configuration
  - `ReadFile` / `WriteFile` for I/O (overlapped for async)
  - `GetCommModemStatus` / `EscapeCommFunction` for modem signals
  - `SetCommBreak` / `ClearCommBreak` for break signal
- Handle COM port naming differences (`COM1` vs `/dev/cu.usbserial-*`)
- Test Unix domain sockets (Win10 1803+) or implement named pipe fallback
- Verify/replace Foundation `Process` for launching SSH and Python
- **Deliverable:** `macterm direct COM3 --baud 115200` works on Windows
- **Deliverable:** `macterm mcp serve` enables AI agents on Windows

#### 2b. UI for Windows (Separate Workstream)
- **If web-based:** Same Tauri + xterm.js app — already done in Phase 1b
- **If native:** Build WinUI 3 or WPF UI with Windows Terminal control
- Adapt file dialogs, menus, keyboard shortcuts (Ctrl vs Cmd)

#### 2c. System Integration
- Adjust paths: `%TEMP%` instead of `/tmp/`, `%USERPROFILE%` instead of `~`
- SSH: rely on OpenSSH for Windows (bundled since Win10 1809)
- Package as `.msi` installer and/or MSIX, plus winget manifest
- Scoop/Chocolatey formula for CLI

### Phase 3: CI/CD & Release Pipeline
**Goal:** Automated builds, tests, and releases for all three platforms.

- GitHub Actions matrix: macOS, Ubuntu, Windows runners
- Per-platform build scripts (xcodebuild for macOS app, `swift build` for CLI on all platforms)
- Cross-platform test suite (unit tests for model layer, integration tests for serial)
- Automated packaging and release artifacts
- Platform-specific code signing (macOS notarization, Windows Authenticode)

### Phase 4: Feature Parity & Polish
**Goal:** All platforms reach functional parity and feel native.

- Keyboard shortcut customization (per-platform defaults)
- Native file dialogs and drag-and-drop
- System tray / menu bar integration
- Auto-update mechanism per platform
- Platform-specific USB hotplug notifications
- Accessibility (screen readers, high contrast)

### Combined Timeline Visualization

```
CLI (COMPLETE) ──→ XP Phase 0: PAL protocols + Package.swift
                        │
                   ──→ XP Phase 1a: Linux CLI ← fastest path to value
                        │
                   ──→ XP Phase 2a: Windows CLI
                        │
                   ──→ XP Phase 1b/2b: GUIs (parallel, independent)
                        │
                   ──→ XP Phase 3: CI/CD
                        │
                   ──→ XP Phase 4: Polish
```

---

## 5. Effort Estimates (Rough Order of Magnitude)

### CLI Foundation — COMPLETE

All 5 CLI phases are done (17 commands, headless mode, streaming, shell completions, CLI config).

### Cross-Platform (builds on CLI)

| Phase | Scope | Relative Effort |
|-------|-------|----------------|
| XP Phase 0 — PAL Protocols + Package.swift | Protocol definitions + SwiftPM build | Small–Medium |
| XP Phase 1a — Linux CLI | termios port + device scanning + CLI compilation | Small–Medium |
| XP Phase 1b — Linux GUI (web) | Tauri + xterm.js full UI | Large |
| XP Phase 1b — Linux GUI (native GTK) | GTK4 + VTE full UI | Very Large |
| XP Phase 1c — Linux System | Packaging, paths, udev rules | Small |
| XP Phase 2a — Windows CLI | Win32 serial API + CLI compilation | Medium |
| XP Phase 2b — Windows GUI (web) | Already done if Tauri | Minimal |
| XP Phase 2b — Windows GUI (native) | WinUI full UI | Very Large |
| XP Phase 2c — Windows System | Packaging, paths, IPC fallbacks | Medium |
| XP Phase 3 — CI/CD | Build matrix, signing, packaging | Medium |
| XP Phase 4 — Polish | Parity, accessibility, auto-update | Large |

**Key insight — CLI-first unlocks early value:** With the CLI complete, getting it running on Linux (XP Phase 1a) is a **small–medium** effort because termios is 90% shared. This means you can have a working cross-platform serial tool (headless, scriptable) long before any GUI is built.

**Total estimate with web UI path:** The web-based (Tauri) approach is roughly **40-60% of the effort** of building native UIs per platform, because the UI is written once.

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

### CLI Milestones (earliest cross-platform value)

- [ ] `macterm direct /dev/ttyUSB0 --baud 115200` works on Linux
- [ ] `macterm direct COM3 --baud 115200` works on Windows
- [ ] `macterm ports` enumerates serial devices on all platforms
- [ ] `macterm send` / `macterm receive --wait-for` work on all platforms
- [ ] `macterm follow` streams live data on all platforms
- [ ] Python scripting bridge (`macterm script run/batch`) works on all platforms
- [ ] Protocol decoders (AT, NMEA, Modbus, Frame, JSON, Dictionary) produce identical output on all platforms
- [ ] Router engine bidirectional forwarding works on all platforms
- [ ] `swift test` passes on macOS, Linux, and Windows CI runners

### GUI Milestones

- [ ] MacTerm GUI launches and connects to a serial port on Ubuntu 22.04+
- [ ] MacTerm GUI launches and connects to a serial port on Windows 10+
- [ ] XMODEM/YMODEM/ZMODEM transfers work through GUI on all platforms
- [ ] SSH connections work on all platforms
- [ ] Local shell sessions work on all platforms (bash on Linux, cmd/PowerShell on Windows)
- [ ] Automated CI builds produce installable artifacts for all 3 platforms
