# Cross-Platform Roadmap — MacTerm on Linux & Windows

## 1. Executive Summary

MacTerm is a native macOS USB/serial terminal application built with SwiftUI, AppKit, and direct POSIX I/O. Making it run on Linux and Windows requires work across three layers: **hardware access** (serial port discovery and I/O), **UI** (terminal rendering and application chrome), and **system services** (process management, IPC, file system).

Approximately **50% of the model layer** (protocol decoders, transfer protocols, data models, stores) is already platform-neutral Swift and can be shared unchanged. The remaining work is concentrated in serial I/O, device enumeration, terminal rendering, and the SwiftUI view layer.

This document lays out the phasing, key decisions, and trade-offs.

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
| Transfer protocols | Pure Swift (byte streams) | Yes | No changes needed |
| Data models & stores | Pure Swift + Codable | Yes | No changes needed |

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

### Phase 0: Abstraction Layer (Prerequisite)
**Goal:** Introduce platform abstraction boundaries in the existing macOS codebase without changing behavior.

- Define Swift protocols: `SerialPortProvider`, `SerialPortConnection`, `IPCTransport`
- Wrap current IOKit/termios code behind these protocols
- Wrap current Unix socket code behind `IPCTransport`
- Ensure all model code uses protocols, not concrete types
- All existing tests continue to pass

**Output:** Clean separation between platform-neutral and platform-specific code.
**Estimated scope:** ~15 files modified, 3-5 new protocol definition files.

### Phase 1: Linux Support
**Goal:** MacTerm builds and runs on Linux with serial port functionality.

#### 1a. Serial Backend for Linux
- Implement `SerialPortProvider` using `/dev/ttyUSB*`, `/dev/ttyACM*` scanning (or libudev)
- Implement `SerialPortConnection` using POSIX termios (90% shared with macOS, minus `IOSSIOSPEED`)
- Linux-specific: `BOTHER` flag for custom baud rates via `termios2`
- Port modem signal ioctls (`TIOCMGET` etc. — identical on Linux)

#### 1b. UI for Linux
- **If web-based:** Build Tauri app with xterm.js — one implementation covers Linux + Windows
- **If native:** Build GTK4 UI with VTE terminal widget (libvte)
- Implement sidebar, connection dialog, settings, toolbar
- Map all macOS keyboard shortcuts to Linux equivalents

#### 1c. System Integration
- Foundation `Process` works on Swift for Linux — SSH/shell launch should work
- Unix domain sockets work identically — scripting bridge needs no changes
- Adjust temp paths (`/tmp/` works on Linux)
- Package as `.deb`, `.rpm`, AppImage, and/or Flatpak

### Phase 2: Windows Support
**Goal:** MacTerm builds and runs on Windows with serial port functionality.

#### 2a. Serial Backend for Windows
- Implement `SerialPortProvider` using `SetupDiGetClassDevs` to enumerate COM ports
- Implement `SerialPortConnection` using Win32 serial API:
  - `CreateFile("\\\\.\\COM3")` for port open
  - `DCB` struct + `SetCommState()` for configuration
  - `ReadFile` / `WriteFile` for I/O (overlapped for async)
  - `GetCommModemStatus` / `EscapeCommFunction` for modem signals
  - `SetCommBreak` / `ClearCommBreak` for break signal
- Handle COM port naming differences (`COM1` vs `/dev/cu.usbserial-*`)

#### 2b. UI for Windows
- **If web-based:** Same Tauri + xterm.js app — already done in Phase 1b
- **If native:** Build WinUI 3 or WPF UI with Windows Terminal control
- Adapt file dialogs, menus, keyboard shortcuts (Ctrl vs Cmd)

#### 2c. System Integration
- Foundation `Process` on Windows: test thoroughly, fall back to `CreateProcess` if needed
- Unix domain sockets: supported on Windows 10 1803+ (test edge cases)
- Alternative IPC: named pipes (`\\.\pipe\macterm-{id}`) as fallback
- Adjust paths: `%TEMP%` instead of `/tmp/`, `%USERPROFILE%` instead of `~`
- SSH: rely on OpenSSH for Windows (bundled since Win10 1809)
- Package as `.msi` installer and/or MSIX, plus winget manifest

### Phase 3: CI/CD & Release Pipeline
**Goal:** Automated builds, tests, and releases for all three platforms.

- GitHub Actions matrix: macOS, Ubuntu, Windows runners
- Per-platform build scripts (xcodebuild, swift build, cargo build)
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

---

## 5. Effort Estimates (Rough Order of Magnitude)

| Phase | Scope | Relative Effort |
|-------|-------|----------------|
| Phase 0 — Abstraction Layer | Protocol definitions, refactor existing code | Small |
| Phase 1a — Linux Serial | termios port + device scanning | Small–Medium |
| Phase 1b — Linux UI (web) | Tauri + xterm.js full UI | Large |
| Phase 1b — Linux UI (native GTK) | GTK4 + VTE full UI | Very Large |
| Phase 1c — Linux System | Packaging, paths, testing | Small |
| Phase 2a — Windows Serial | Win32 serial API | Medium |
| Phase 2b — Windows UI (web) | Already done if Tauri | Minimal |
| Phase 2b — Windows UI (native) | WinUI full UI | Very Large |
| Phase 2c — Windows System | Packaging, paths, IPC fallbacks | Medium |
| Phase 3 — CI/CD | Build matrix, signing, packaging | Medium |
| Phase 4 — Polish | Parity, accessibility, auto-update | Large |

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

- [ ] MacTerm launches and connects to a serial port on Ubuntu 22.04+
- [ ] MacTerm launches and connects to a serial port on Windows 10+
- [ ] All protocol decoders work identically on all platforms
- [ ] XMODEM/YMODEM/ZMODEM transfers work on all platforms
- [ ] Python scripting bridge works on all platforms
- [ ] SSH connections work on all platforms
- [ ] Local shell sessions work on all platforms (bash on Linux, cmd/PowerShell on Windows)
- [ ] Automated CI builds produce installable artifacts for all 3 platforms
