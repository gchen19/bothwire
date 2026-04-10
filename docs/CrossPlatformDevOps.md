# Cross-Platform DevOps Strategy

> **Last updated:** 2026-04-09
>
> **Related docs:** [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md) | [CrossPlatformPAL.md](CrossPlatformPAL.md) | [CrossPlatformImplementation.md](CrossPlatformImplementation.md)

This document covers the development infrastructure, CI/CD pipeline, icon licensing, and day-to-day workflow for building and maintaining MacTerm across macOS, Linux, and Windows.

---

## 1. Build System — Dual Build Files

The macOS GUI app continues to use `xcodegen` + Xcode. Linux and Windows use SwiftPM. Both point at the same source files.

| Platform | Build file | Build command | What it builds |
|----------|-----------|---------------|----------------|
| macOS (GUI + CLI) | `project.yml` | `xcodegen generate && xcodebuild build` | Full app + CLI |
| macOS (CLI only) | `Package.swift` | `swift build` | CLI + shared models |
| Linux | `Package.swift` | `swift build` | CLI + shared models |
| Windows | `Package.swift` | `swift build` | CLI + shared models |

`Package.swift` and `project.yml` coexist in the repo root. Neither replaces the other.

### Source sharing

Both build systems include the same model files from `MacTerm/Models/`. Platform-specific code is resolved at compile time:

- **`#if MACTERM_GUI`** — guards SwiftUI references in 8 model files (defined by `project.yml` for app/test targets, not defined for CLI or SwiftPM builds)
- **`#if os(Linux)`** / **`#if os(macOS)`** — guards platform backends (serial enumeration, custom baud rates)
- **`#if os(Windows)`** — future Win32 serial backend

---

## 2. Repository Structure

```
MacTerm/
├── Package.swift                  ← SwiftPM (Linux/Windows/macOS CLI)
├── project.yml                    ← xcodegen (macOS GUI + CLI)
├── .github/workflows/
│   └── build.yml                  ← CI matrix (macOS + Linux + Windows)
│
├── MacTerm/Models/                ← shared model layer
│   ├── (decoders, transfers, stores, engines...)
│   └── Platform/                  ← PAL (new)
│       ├── Protocols/             ← SerialPortEnumerator, SerialPortConnection, etc.
│       ├── POSIX/                 ← shared macOS+Linux termios serial I/O
│       ├── Darwin/                ← IOKit enumeration, IOSSIOSPEED
│       ├── Linux/                 ← sysfs enumeration, termios2 BOTHER
│       ├── Windows/               ← SetupDi, Win32 serial (future)
│       ├── PlatformFactory.swift
│       └── PlatformPaths.swift
│
├── MacTerm/Views/                 ← macOS SwiftUI (not built on Linux/Windows)
├── MacTermCLI/                    ← CLI (built on all platforms)
├── MacTermTests/                  ← model + GUI tests
└── MacTermCLITests/               ← CLI tests
```

---

## 3. CI/CD Pipeline

### GitHub Actions matrix

```yaml
name: Build & Test
on: [push, pull_request]

jobs:
  macos:
    runs-on: macos-14
    steps:
      - uses: actions/checkout@v4
      - name: Build & test (xcodegen)
        run: |
          xcodegen generate
          xcodebuild test -project MacTerm.xcodeproj \
            -scheme MacTerm -destination 'platform=macOS'
          xcodebuild test -project MacTerm.xcodeproj \
            -scheme MacTermCLI -destination 'platform=macOS'
      - name: Verify Package.swift
        run: swift build && swift test

  linux:
    runs-on: ubuntu-24.04
    container: swift:6.0-noble
    steps:
      - uses: actions/checkout@v4
      - run: swift build
      - run: swift test

  windows:                          # enable when Phase 2 begins
    runs-on: windows-2022
    steps:
      - uses: actions/checkout@v4
      - uses: compnerd/gha-setup-swift@main
        with:
          branch: swift-6.0-release
          tag: 6.0-RELEASE
      - run: swift build
      - run: swift test
```

### Test tiers

| Tier | What | Runs on | Notes |
|------|------|---------|-------|
| Model/decoder unit tests | Protocol decoders, data models, stores, hex formatting | All platforms | Pure Swift, no platform deps |
| Serial connection tests | PTY-based loopback, connect/disconnect, byte counters | macOS + Linux | Uses `openpty()` / `forkpty()` |
| Serial connection tests | COM port pair via `com0com` virtual null-modem | Windows | Future |
| CLI command tests | Argument parsing, socket client, headless session | All platforms | PTY tests macOS+Linux only |
| GUI tests | SwiftUI views, AppKit integration | macOS only | `xcodebuild test` only |

### Branch protection

- PRs to `main` require all CI checks to pass
- macOS CI is mandatory from day one
- Linux CI becomes mandatory once Phase 1a is complete
- Windows CI becomes mandatory once Phase 2a is complete

---

## 4. Development Workflow

### Primary development (macOS)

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

### Linux development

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
swift test
# Once serial backend is implemented:
.build/debug/macterm direct /dev/ttyUSB0 --baud 115200
```

Serial port permissions:

```bash
sudo usermod -a -G dialout $USER
# Log out and back in
```

### Windows development (future)

Install Swift from [swift.org Windows downloads](https://www.swift.org/install/windows/). Then:

```powershell
swift build
swift test
.build\debug\macterm.exe direct COM3 --baud 115200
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

1. ~~**Install Swift on Linux**~~ — Swift 6.0.3 installed on Ubuntu 24.04
2. ~~**Create `Package.swift`**~~ — library target (`MacTerm`) + executable (`macterm-cli`) + test target
3. ~~**`swift build` on Linux**~~ — 30 files modified (CombineShim, termios fixes, socket shims, platform guards)
4. ~~**`swift test` on Linux**~~ — 743 tests pass
5. ~~**Serial I/O verified**~~ — FTDI FT232R loopback test (TX/RX byte counters, socket protocol, modem signals)
6. ~~**Port discovery**~~ — sysfs-based enumeration with friendly names, VID/PID, driver info

### Next Steps

1. **Set up GitHub Actions** — macOS + Linux CI matrix to prevent regressions
2. **Verify remaining CLI features on Linux** — interactive mode, `--reconnect`, `macterm follow`, Python scripting bridge
3. **Implement custom baud rates on Linux** — `termios2` with `BOTHER` flag
4. **Fix HexDataStore flush on Linux** — timer-based flush may need RunLoop
5. **Linux GUI** — scaffold Tauri + xterm.js proof-of-concept (separate workstream)
6. **Merge `feature/linux-port` to main** — once CI is green
