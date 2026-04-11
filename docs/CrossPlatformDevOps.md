# Cross-Platform DevOps Strategy

> **Last updated:** 2026-04-11
>
> **Related docs:** [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md) | [CrossPlatformPAL.md](CrossPlatformPAL.md) | [CrossPlatformImplementation.md](CrossPlatformImplementation.md) | [TauriMigration.md](TauriMigration.md)

This document covers the development infrastructure, CI/CD pipeline, icon licensing, and day-to-day workflow for building and maintaining MacTerm across macOS, Linux, and Windows.

---

## 1. Build System — Three Build Paths

The project has three build paths: the macOS native app (xcodegen + Xcode), the Swift CLI on Linux (SwiftPM), and the Tauri cross-platform app (Cargo + Vite).

| Platform | Build file | Build command | What it builds |
|----------|-----------|---------------|----------------|
| macOS (native GUI + CLI) | `project.yml` | `xcodegen generate && xcodebuild build` | SwiftUI app + Swift CLI |
| macOS (Swift CLI only) | `Package.swift` | `swift build` | Swift CLI + shared models |
| Linux (Swift CLI only) | `Package.swift` | `swift build` | Swift CLI + shared models |
| All platforms (Tauri app) | `macterm-ui/src-tauri/Cargo.toml` | `cd macterm-ui && cargo tauri build` | Rust backend + React frontend |
| All platforms (Rust CLI) | `macterm-ui/src-tauri/Cargo.toml` | `cd macterm-ui/src-tauri && cargo build` | Rust CLI binary |

### Source sharing

**Swift:** `Package.swift` and `project.yml` coexist in the repo root. Both include model files from `MacTerm/Models/`. `#if MACTERM_GUI` guards SwiftUI references; `#if os(Linux)` / `#if os(macOS)` guards platform backends.

**Rust/TypeScript:** The Tauri app in `macterm-ui/` is self-contained with its own Cargo.toml and package.json. The Rust backend reimplements all features natively using the `serialport` crate for cross-platform serial I/O.

---

## 2. Repository Structure

```
MacTerm/
├── Package.swift                  ← SwiftPM (Linux/macOS Swift CLI)
├── project.yml                    ← xcodegen (macOS native GUI + CLI)
├── .github/workflows/
│   └── build.yml                  ← CI: 4 jobs (Tauri, Linux Swift, macOS Build, macOS Tests)
│
├── MacTerm/Models/                ← shared Swift model layer
│   ├── (decoders, transfers, stores, engines...)
│   └── Platform/                  ← #if os() guards for macOS/Linux
│
├── MacTerm/Views/                 ← macOS SwiftUI (not built on Linux)
├── MacTermCLI/                    ← Swift CLI (macOS + Linux)
├── MacTermTests/                  ← Swift model + GUI tests
├── MacTermCLITests/               ← Swift CLI tests
│
└── macterm-ui/                    ← Tauri cross-platform app
    ├── src/                       ← React + TypeScript frontend (13 components)
    ├── src-tauri/
    │   ├── src/                   ← Rust backend (serial, decoders, hex, logging, transfers, router, scripting, macros, profiles, settings)
    │   ├── bin/macterm.rs         ← Rust CLI (8 clap subcommands)
    │   └── Cargo.toml
    ├── package.json
    └── vite.config.ts
```

---

## 3. CI/CD Pipeline

### Current: 4-Job GitHub Actions Pipeline

The CI pipeline runs 4 jobs on every push/PR:

| Job | Runner | What it does | Test count |
|-----|--------|-------------|------------|
| **Tauri Rust+TS** | ubuntu-24.04 | `cargo test` + `npm test` in `macterm-ui/` | ~300+ Rust, ~100+ TS |
| **Linux Swift** | ubuntu-24.04 (swift:6.0-noble) | `swift build` + `swift test` | 743 Swift tests |
| **macOS Build** | macos-14 | `xcodegen generate` + `xcodebuild build` (app + CLI) | Build only |
| **macOS Tests** | macos-14 | `xcodebuild test` (MacTerm + MacTermCLI schemes) | Full Swift test suite |

```yaml
name: Build & Test
on: [push, pull_request]

jobs:
  tauri:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v4
      - name: Rust tests
        run: cd macterm-ui/src-tauri && cargo test
      - name: TypeScript tests
        run: cd macterm-ui && npm ci && npm test

  linux-swift:
    runs-on: ubuntu-24.04
    container: swift:6.0-noble
    steps:
      - uses: actions/checkout@v4
      - run: swift build
      - run: swift test

  macos-build:
    runs-on: macos-14
    steps:
      - uses: actions/checkout@v4
      - name: Build (xcodegen)
        run: |
          xcodegen generate
          xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build
          xcodebuild -project MacTerm.xcodeproj -scheme MacTermCLI -destination 'platform=macOS' build

  macos-tests:
    runs-on: macos-14
    steps:
      - uses: actions/checkout@v4
      - name: Test (xcodegen)
        run: |
          xcodegen generate
          xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS'
          xcodebuild test -project MacTerm.xcodeproj -scheme MacTermCLI -destination 'platform=macOS'
```

### Test tiers

| Tier | What | Runs on | Notes |
|------|------|---------|-------|
| Rust unit tests | Serial, decoders, hex, transfers, router, scripting | Tauri CI job | ~300+ tests |
| TypeScript tests | React components, state management | Tauri CI job | ~100+ tests |
| Swift model/decoder tests | Protocol decoders, data models, stores, hex formatting | macOS + Linux | Pure Swift |
| Swift serial connection tests | PTY-based loopback, connect/disconnect, byte counters | macOS + Linux | Uses `openpty()` / `forkpty()` |
| Swift CLI command tests | Argument parsing, socket client, headless session | macOS + Linux | PTY tests macOS+Linux only |
| Swift GUI tests | SwiftUI views, AppKit integration | macOS only | `xcodebuild test` only |

### Branch protection

- PRs to `main` require all 4 CI jobs to pass
- macOS CI and Tauri CI are mandatory
- Linux Swift CI is mandatory
- Windows CI job not yet added (Tauri builds for Windows but untested)

---

## 4. Development Workflow

### Tauri development (cross-platform — primary path)

```bash
cd macterm-ui
npm install                    # Frontend deps (once)
cargo tauri dev                # Dev mode with hot-reload
cargo tauri build              # Release build for current platform
```

Run tests:

```bash
cd macterm-ui/src-tauri && cargo test    # Rust tests (~300+)
cd macterm-ui && npm test                # TypeScript tests (~100+)
```

### macOS native app development

Nothing changes for macOS GUI development:

```bash
xcodegen generate
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm build
```

After touching shared model code, verify cross-platform compatibility:

```bash
swift build    # catches #if guard issues, missing imports
swift test     # runs model tests via SwiftPM
```

### Linux Swift CLI development

Install Swift toolchain (Ubuntu 24.04):

```bash
# From swift.org — download the Ubuntu 24.04 tarball
wget https://download.swift.org/swift-6.0-release/ubuntu2404/swift-6.0-RELEASE/swift-6.0-RELEASE-ubuntu24.04.tar.gz
tar xzf swift-6.0-RELEASE-ubuntu24.04.tar.gz
export PATH=$PWD/swift-6.0-RELEASE-ubuntu24.04/usr/bin:$PATH
```

Build and test:

```bash
swift build
swift test    # 743 tests
.build/debug/macterm direct /dev/ttyUSB0 --baud 115200
```

Serial port permissions:

```bash
sudo usermod -a -G dialout $USER
# Log out and back in
```

### Windows development

The Tauri app builds for Windows but has not been tested with real hardware:

```powershell
cd macterm-ui
cargo tauri build    # Produces .msi and .exe
```

---

## 5. SF Symbols — Licensing & Replacement

### The problem

MacTerm uses **67 unique SF Symbols** across 25 Swift files. Apple's license **explicitly restricts SF Symbols to Apple platforms only** — they cannot be extracted, redistributed, or rendered on Linux or Windows. The same restriction applies to SF Pro and SF Compact fonts.

Two model-layer files reference SF Symbol names directly:
- `MacTerm/Models/Session.swift` — `ConnectionType.systemImage` (5 symbols)
- `MacTerm/Models/ModbusClientConfig.swift` — `ModbusTransportType.systemImage` (2 symbols)

All other usage is in `MacTerm/Views/` (SwiftUI views, macOS-only).

### Current SF Symbol inventory

**67 unique symbols** used across the codebase:

| Category | Symbols |
|----------|---------|
| Navigation | `arrow.clockwise`, `arrow.counterclockwise`, `arrow.left.arrow.right`, `chevron.down`, `chevron.right` |
| Document/file | `doc`, `doc.text`, `doc.text.fill`, `doc.on.doc`, `doc.arrow.up`, `arrow.down.doc`, `arrow.up.doc`, `folder`, `folder.fill`, `folder.badge.questionmark` |
| Playback | `play.fill`, `play.circle.fill`, `pause.fill`, `pause.circle`, `pause.circle.fill`, `stop.fill`, `stop.circle`, `stop.circle.fill`, `forward.frame.fill` |
| Status | `circle`, `circle.fill`, `checkmark`, `checkmark.circle.fill`, `exclamationmark.triangle`, `exclamationmark.triangle.fill`, `xmark`, `xmark.circle`, `xmark.circle.fill`, `xmark.octagon` |
| Actions | `plus`, `minus.circle.fill`, `trash`, `pencil`, `repeat`, `magnifyingglass` |
| Hardware/network | `cable.connector`, `antenna.radiowaves.left.and.right`, `network`, `terminal`, `waveform`, `waveform.circle.fill`, `waveform.badge.magnifyingglass`, `bolt.fill` |
| UI | `gearshape`, `paintbrush`, `info.circle`, `key`, `number`, `number.square`, `number.square.fill`, `list.bullet.rectangle`, `list.bullet.rectangle.fill`, `rectangle.fill`, `rectangle.split.2x1` |
| Transfer | `square.and.arrow.down`, `square.and.arrow.up`, `arrow.down.to.line`, `arrow.down.to.line.compact`, `arrow.counterclockwise.circle`, `arrow.counterclockwise.circle.fill` |
| Other | `paperplane.fill`, `applescript`, `gauge.with.dots.needle.33percent`, `doc.text.magnifyingglass`, `text.line.first.and.arrowtriangle.forward` |

### Recommended replacement: Phosphor Icons

| Icon set | Icons | License | Swift package | Weight variants |
|----------|-------|---------|---------------|-----------------|
| **Phosphor Icons** | ~7,000 | MIT | Yes (`phosphor-swift`) | 6 (thin, light, regular, bold, fill, duotone) |
| Tabler Icons | ~5,200 | MIT | No | 1 (configurable stroke) |
| Material Symbols | ~2,500 | Apache 2.0 | No (official) | Variable |
| Lucide | ~1,500 | ISC | No | 1 |
| Feather | ~287 | MIT | No | 1 |

**Phosphor Icons is the best fit** for MacTerm because:

1. **Official SwiftUI package** — `phosphor-swift` provides native `Image` integration; only major icon set with this
2. **7,000+ icons** — coverage for all 67 SF Symbols used, including domain-specific ones like terminal, waveform, cable
3. **6 weight variants** — matches SF Symbols' weight flexibility (thin through fill)
4. **MIT license** — no platform restrictions, commercial use allowed
5. **Active maintenance** — regularly updated
6. **Cross-platform** — also available for React, Vue, Flutter, and as raw SVGs for any UI framework

### SF Symbol → Phosphor mapping (key icons)

| SF Symbol | Phosphor equivalent | Used in |
|-----------|-------------------|---------|
| `cable.connector` | `ph.usb` or `ph.plugs` | Session.swift, ModbusClientConfig |
| `network` | `ph.globe` or `ph.wifi` | Session.swift, ModbusClientConfig |
| `terminal` | `ph.terminal.window` | Session.swift |
| `arrow.left.arrow.right` | `ph.arrows.left.right` | Session.swift |
| `gauge.with.dots.needle.33percent` | `ph.gauge` | Session.swift |
| `gearshape` | `ph.gear` | SettingsView |
| `play.fill` | `ph.play.fill` | Multiple views |
| `pause.fill` | `ph.pause.fill` | Multiple views |
| `stop.fill` | `ph.stop.fill` | Multiple views |
| `exclamationmark.triangle` | `ph.warning` | Multiple views |
| `xmark` | `ph.x` | Multiple views |
| `chevron.right` | `ph.caret.right` | Multiple views |
| `trash` | `ph.trash` | Multiple views |
| `magnifyingglass` | `ph.magnifying.glass` | Multiple views |
| `waveform` | `ph.waveform` | DecoderView, HexView |
| `folder` | `ph.folder` | Multiple views |

### Implementation strategy: Icon abstraction layer

Rather than find-and-replace all 67 symbols at once, introduce a thin abstraction that maps semantic names to platform-specific icons:

```swift
/// Platform-agnostic icon identifiers.
enum AppIcon: String {
    case serial, ssh, shell, router, modbusClient
    case settings, play, pause, stop, stepForward
    case warning, error, success, info
    case search, copy, delete, edit, add
    case folder, document, export, importFile
    case waveform, refresh, close
    // ... etc.
}

#if MACTERM_GUI
import SwiftUI
extension AppIcon {
    /// SF Symbol name (macOS only)
    var systemName: String {
        switch self {
        case .serial: return "cable.connector"
        case .ssh: return "network"
        case .shell: return "terminal"
        // ...
        }
    }

    var image: Image { Image(systemName: systemName) }
}
#else
extension AppIcon {
    /// Phosphor icon name (Linux/Windows)
    var phosphorName: String {
        switch self {
        case .serial: return "ph.usb"
        case .ssh: return "ph.globe"
        case .shell: return "ph.terminal.window"
        // ...
        }
    }
}
#endif
```

Model-layer code (`Session.swift`, `ModbusClientConfig.swift`) should return `AppIcon` values instead of raw SF Symbol strings. View-layer code resolves them to platform-specific images.

**Phasing:**
1. **Phase 0 (macOS-only):** Introduce `AppIcon` enum, migrate `systemImage` properties to use it. SF Symbols continue to render. No visual change.
2. **Phase 1 (Linux):** Add Phosphor mappings behind `#if os(Linux)`. Bundle Phosphor SVGs or use `phosphor-swift`.
3. **Phase 2 (Windows):** Same Phosphor mappings. If using Tauri, Phosphor has a web package too.

---

## 6. Platform Feature Flags

Compilation conditions used across the codebase:

| Condition | Defined by | Purpose |
|-----------|-----------|---------|
| `MACTERM_GUI` | `project.yml` (app + test targets) | Guards SwiftUI `Color`, `Image`, AppKit imports |
| `os(macOS)` | Compiler | Darwin-specific APIs (IOKit, IOSSIOSPEED, NSPasteboard) |
| `os(Linux)` | Compiler | Linux serial backends (sysfs, termios2, BOTHER) |
| `os(Windows)` | Compiler | Win32 serial backends (SetupDi, DCB, CreateFile) |

### Files with existing guards

**`#if MACTERM_GUI`** (8 files):
- `LogPalette.swift` — SwiftUI `Color`
- `ProtocolDecoder.swift` — SwiftUI `Color`
- `RouterTrafficStore.swift` — SwiftUI `Color`
- `XmodemTransfer.swift` — SwiftUI dependency
- `YmodemTransfer.swift` — SwiftUI dependency
- `ZmodemTransfer.swift` — SwiftUI dependency
- `Macro.swift` — SwiftUI reference
- `ProtocolDictionaryDecoder.swift` — SwiftUI `Color`

**`#if os()` guards needed** (new, for PAL backends):
- `SerialPortManager.swift` → split into `DarwinSerialPortEnumerator` / `LinuxSerialPortEnumerator`
- `SerialConnection.swift` → shared `POSIXSerialConnection` + `#if os(Linux)` for `termios2`
- `PlatformFactory.swift` — compile-time selection of platform backends
- `PlatformPaths.swift` — `/tmp` vs `%TEMP%`, `/dev` vs `COM`

**Model files needing `#if os()` or abstraction** (currently hardcode SF Symbol names):
- `Session.swift:12` — `ConnectionType.systemImage`
- `ModbusClientConfig.swift:11` — `ModbusTransportType.systemImage`

---

## 7. Release & Packaging

### macOS (current)

```bash
# Build Release
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm \
  -configuration Release -destination 'platform=macOS' build

# Install
cp -R ~/Library/Developer/Xcode/DerivedData/MacTerm-*/Build/Products/Release/MacTerm.app /Applications/
./scripts/install-cli.sh
```

### Linux (target)

| Format | Tool | Distribution | Priority |
|--------|------|-------------|----------|
| Direct binary | `swift build -c release` | Manual install | First |
| `.deb` | `dpkg-deb` | Debian, Ubuntu, Mint | Second |
| AppImage | `appimagetool` | Universal, no install | Second |
| `.rpm` | `rpmbuild` | Fedora, RHEL, openSUSE | Later |
| Flatpak | `flatpak-builder` | Sandboxed, Flathub | Later |
| Homebrew | `macterm-cli.rb` formula | Linuxbrew | Later |

Initial Linux release is CLI-only:

```bash
swift build -c release
sudo cp .build/release/macterm /usr/local/bin/
```

### Windows (future)

| Format | Tool | Distribution | Priority |
|--------|------|-------------|----------|
| Portable `.exe` | `swift build -c release` | Manual | First |
| `.msi` | WiX Toolset | Traditional installer | Second |
| winget | manifest | `winget install macterm` | Later |
| Scoop | JSON manifest | `scoop install macterm` | Later |

---

## 8. Current Status & Next Steps

### Completed (April 2026)

1. ~~**Tauri migration**~~ — All major features ported from Swift to Rust + TypeScript
2. ~~**Rust backend**~~ — serial.rs, decoders/, hex_store.rs, logger.rs, transfer/, macros.rs, script_server.rs, profiles.rs, settings.rs, router.rs (~300+ tests)
3. ~~**React frontend**~~ — 13 components covering all major views (~100+ tests)
4. ~~**Rust CLI**~~ — 8 clap subcommands (ports, direct, send, hex, decoders, settings, info, status)
5. ~~**Swift CLI on Linux**~~ — 19 subcommands, 743 tests pass on Ubuntu 24.04 / Swift 6.0.3
6. ~~**FTDI FT232R hardware verified**~~ — loopback, port discovery via sysfs, modem signals
7. ~~**CI pipeline**~~ — 4 GitHub Actions jobs (Tauri Rust+TS, Linux Swift, macOS Build, macOS Tests)

### Next Steps

1. **UI polish** — styling, resizable panels, keyboard shortcuts, context menus
2. **Modbus active client** — polling mode (passive decoding is complete in both Swift and Rust)
3. **Windows testing** — Tauri builds for Windows but needs end-to-end testing with real serial hardware
4. **Windows CI job** — add a Windows runner to the GitHub Actions pipeline
5. **Package manifests** — winget, Scoop, Homebrew for Tauri builds
6. **Code signing** — macOS notarization, Windows Authenticode
