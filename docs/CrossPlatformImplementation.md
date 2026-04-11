# Cross-Platform Implementation Guide

> **Last updated:** 2026-04-11
>
> **Status:** The Tauri migration (Rust + TypeScript) is **essentially complete**. All major features have been ported from Swift to Rust backend + React frontend. The Swift CLI also compiles and runs on Linux (743 tests pass). The Rust `serialport` crate replaces all platform-specific serial code. What remains: UI polish, Modbus active client, and Windows testing. See [TauriMigration.md](TauriMigration.md) for the Tauri-specific details and [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md) for the overall sequencing.

## 1. Linux Implementation

### 1.1 Serial Port Discovery

Linux serial ports appear as device nodes under `/dev/`. Unlike macOS which uses IOKit for enumeration, Linux relies on the sysfs virtual filesystem for device metadata.

**Port patterns to scan:**

| Pattern | Typical Device |
|---------|---------------|
| `/dev/ttyUSB*` | FTDI, CH340, CP210x USB-to-serial adapters |
| `/dev/ttyACM*` | Arduino, STM32 CDC ACM devices |
| `/dev/ttyS*` | Built-in (legacy) RS-232 ports |
| `/dev/ttyAMA*` | Raspberry Pi UART |
| `/dev/rfcomm*` | Bluetooth serial (SPP) |

**Discovery implementation:**

```swift
class LinuxSerialPortEnumerator: SerialPortEnumerator {
    func refresh() {
        let patterns = ["ttyUSB", "ttyACM", "ttyS", "ttyAMA", "rfcomm"]
        let devContents = try? FileManager.default.contentsOfDirectory(atPath: "/dev")
        availablePorts = (devContents ?? [])
            .filter { name in patterns.contains(where: { name.hasPrefix($0) }) }
            .sorted()
            .map { SerialPortDescriptor(
                systemPath: "/dev/\($0)",
                displayName: friendlyName(for: $0)
            )}
    }
}
```

**Getting friendly names via sysfs:**

```
/sys/class/tty/ttyUSB0/device/
├── ../../../manufacturer    → "FTDI"
├── ../../../product         → "FT232R USB UART"
├── ../../../idVendor        → "0403"
├── ../../../idProduct       → "6001"
```

Walk up from `/sys/class/tty/{port}/device/` to the USB device parent to read `manufacturer`, `product`, `idVendor`, `idProduct`.

**Alternative: libudev** — Provides hotplug notifications (device added/removed events) instead of polling. Requires linking against `libudev.so` via C interop or a Swift wrapper.

```c
// C interop sketch
struct udev *udev = udev_new();
struct udev_enumerate *enumerate = udev_enumerate_new(udev);
udev_enumerate_add_match_subsystem(enumerate, "tty");
udev_enumerate_scan_devices(enumerate);
// iterate results...
```

**Recommendation:** Start with `/dev` scanning (simple, no external dependencies). Add libudev hotplug later as an enhancement.

### 1.2 Serial Port I/O

Linux termios is nearly identical to macOS. The `POSIXSerialConnection` class can be shared between macOS and Linux with two differences:

**Difference 1: Custom baud rates**

macOS uses the `IOSSIOSPEED` ioctl (0x80045402). Linux uses `termios2` with the `BOTHER` flag:

```swift
#if os(Linux)
private func setCustomBaudRate(_ rate: Int) -> Bool {
    // Linux: use termios2 with BOTHER flag
    var tty2 = termios2()
    guard ioctl(fileDescriptor, UInt(TCGETS2), &tty2) == 0 else { return false }
    tty2.c_cflag &= ~UInt32(CBAUD)
    tty2.c_cflag |= UInt32(BOTHER)
    tty2.c_ispeed = UInt32(rate)
    tty2.c_ospeed = UInt32(rate)
    return ioctl(fileDescriptor, UInt(TCSETS2), &tty2) == 0
}
#elseif os(macOS)
private func setCustomBaudRate(_ rate: Int) -> Bool {
    var speed = speed_t(rate)
    return ioctl(fileDescriptor, 0x80045402, &speed) == 0
}
#endif
```

**Difference 2: Baud rate constants**

Standard baud rate constants (`B9600`, `B115200`, etc.) exist on both platforms. Linux additionally defines `B460800`, `B500000`, `B576000`, `B921600`, `B1000000`, `B1500000`, `B2000000`, `B2500000`, `B3000000`, `B3500000`, `B4000000` as standard constants, while macOS treats anything above `B230400` as custom.

**Everything else is identical:**
- `open()`, `close()`, `read()`, `write()` — same
- `TIOCEXCL`, `TIOCNXCL` — same
- `TIOCMGET`, `TIOCMBIS`, `TIOCMBIC` — same
- `TIOCM_DTR`, `TIOCM_RTS`, `TIOCM_CTS`, `TIOCM_DSR`, `TIOCM_CD`, `TIOCM_RI` — same
- `tcsendbreak()` — same
- `tcflush()` — same
- `CRTSCTS`, `IXON`, `IXOFF` — same
- `VMIN`, `VTIME` — same

### 1.3 User Permissions

Linux serial ports are typically owned by `root:dialout`. Users must be in the `dialout` group:

```bash
sudo usermod -a -G dialout $USER
# Log out and back in for group change to take effect
```

**Provide a udev rules file** for the installer:

```
# /etc/udev/rules.d/99-macterm.rules
SUBSYSTEM=="tty", MODE="0666"
```

Or, more conservatively, just document the `dialout` group requirement.

### 1.4 Process Management

Foundation `Process` works on Swift for Linux (swift-corelibs-foundation). The `ssh` binary is available on virtually all Linux systems. Python 3 is also universally available.

**Paths to adjust:**
- Default shell: `/bin/bash` or `$SHELL` (same logic as macOS)
- SSH: `/usr/bin/ssh` (same)
- Python: `/usr/bin/python3` or `python3` from `$PATH`
- SSH keys: `~/.ssh/` (same)

### 1.5 IPC (Scripting Bridge)

Unix domain sockets work identically on Linux. The `/tmp/macterm-{id}.sock` path works without changes. The `poll()` system call is also identical.

No changes needed to `ScriptServer` or `ScriptReceiveBuffer`.

### 1.6 Linux UI Options

#### Option A: GTK4 + VTE (Native Linux)

| Component | Widget |
|-----------|--------|
| Application window | `GtkApplicationWindow` |
| Sidebar | `GtkListBox` or `GtkTreeView` |
| Terminal | `VteTerminal` (libvte — used by GNOME Terminal, Tilix) |
| Toolbar | `GtkHeaderBar` with `GtkButton` |
| Dialogs | `GtkDialog`, `GtkFileChooserDialog` |
| Preferences | `GtkPreferencesWindow` (libadwaita) |
| Hex view | `GtkTextView` with monospace font |
| Decoder pane | `GtkTreeView` with expandable rows |

**Swift bindings:** Use [SwiftGtk](https://github.com/AparokshaUI/swift-cross-ui) or call GTK via C interop.

**Pros:** Native look-and-feel, VTE is battle-tested, GPU-accelerated rendering.
**Cons:** GTK Swift bindings are unofficial and may lag behind.

#### Option B: Tauri + xterm.js (Web-based, Cross-Platform)

| Component | Implementation |
|-----------|---------------|
| Application shell | Tauri (Rust + system webview) |
| Terminal | xterm.js |
| UI framework | React/Svelte/Vue or vanilla JS |
| Serial I/O | Rust `serialport` crate, exposed via Tauri commands |
| IPC | Tauri's built-in IPC (webview ↔ Rust) |

**Architecture:**

```
┌─────────────────────────────────────┐
│         Web Frontend (JS/TS)        │
│  xterm.js  │  React UI  │  CSS     │
├─────────────────────────────────────┤
│         Tauri IPC Bridge            │
├─────────────────────────────────────┤
│         Rust Backend                │
│  serialport crate  │  serial logic  │
│  tokio async       │  IPC server    │
├─────────────────────────────────────┤
│  Swift Model Layer (FFI or process) │
│  Decoders, XMODEM, Macros, Stores  │
└─────────────────────────────────────┘
```

**Key question:** How to integrate the existing Swift model layer with a Rust backend? Options:
1. **Swift as a C library** — Compile Swift models into a C-callable shared library, link into Rust
2. **Subprocess** — Run Swift model code as a separate process, communicate via JSON
3. **Rewrite in Rust** — Port the decoders/transfers to Rust (they're pure logic, not too large)
4. **Keep Swift, add Rust serial backend** — Rust handles serial I/O, Swift handles everything else

### 1.7 Linux Packaging

| Format | Tool | Distribution |
|--------|------|-------------|
| `.deb` | `dpkg-deb` | Debian, Ubuntu, Mint |
| `.rpm` | `rpmbuild` | Fedora, RHEL, openSUSE |
| AppImage | `appimagetool` | Universal, no install |
| Flatpak | `flatpak-builder` | Sandboxed, Flathub |
| Snap | `snapcraft` | Ubuntu Snap Store |

**Recommended:** Start with AppImage (zero dependencies, single file download) and `.deb` (covers Ubuntu).

---

## 2. Windows Implementation

### 2.1 Serial Port Discovery

Windows serial ports are COM ports (`COM1`, `COM3`, etc.). Enumeration uses the SetupAPI:

```c
// Pseudocode for COM port enumeration
HDEVINFO hDevInfo = SetupDiGetClassDevs(
    &GUID_DEVINTERFACE_COMPORT,
    NULL, NULL,
    DIGCF_PRESENT | DIGCF_DEVICEINTERFACE
);

SP_DEVINFO_DATA devInfoData;
devInfoData.cbSize = sizeof(SP_DEVINFO_DATA);

DWORD i = 0;
while (SetupDiEnumDeviceInfo(hDevInfo, i++, &devInfoData)) {
    // Get friendly name from registry
    TCHAR friendlyName[256];
    SetupDiGetDeviceRegistryProperty(
        hDevInfo, &devInfoData,
        SPDRP_FRIENDLYNAME,
        NULL, (PBYTE)friendlyName, sizeof(friendlyName), NULL
    );
    // friendlyName = "USB Serial Port (COM3)"

    // Get COM port number from registry
    HKEY hKey = SetupDiOpenDevRegKey(
        hDevInfo, &devInfoData,
        DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ
    );
    // Read "PortName" value = "COM3"
}
```

**Swift on Windows:** This requires calling Win32 APIs via C interop or a C/C++ helper library.

**Alternative:** Query WMI (`Win32_SerialPort`) via PowerShell or COM automation. Simpler but slower.

**Hotplug detection:** Register for `WM_DEVICECHANGE` messages with `DBT_DEVICEARRIVAL` / `DBT_DEVICEREMOVECOMPLETE` to get USB plug/unplug notifications.

### 2.2 Serial Port I/O

Windows serial I/O is fundamentally different from POSIX. It uses file handles, DCB structures, and overlapped I/O.

**Opening a port:**

```c
HANDLE hComm = CreateFile(
    "\\\\.\\COM3",           // Port path (\\.\COMn for COM10+)
    GENERIC_READ | GENERIC_WRITE,
    0,                        // No sharing (exclusive access)
    NULL,                     // No security attributes
    OPEN_EXISTING,
    FILE_FLAG_OVERLAPPED,     // Async I/O
    NULL
);
```

**Configuration (DCB):**

```c
DCB dcb;
dcb.DCBlength = sizeof(DCB);
GetCommState(hComm, &dcb);

dcb.BaudRate = 115200;       // Any value — no IOSSIOSPEED needed
dcb.ByteSize = 8;            // 5, 6, 7, or 8
dcb.StopBits = ONESTOPBIT;   // ONESTOPBIT, ONE5STOPBITS, TWOSTOPBITS
dcb.Parity   = NOPARITY;     // NOPARITY, ODDPARITY, EVENPARITY

// Flow control
dcb.fOutxCtsFlow = TRUE;     // CTS flow control
dcb.fRtsControl = RTS_CONTROL_HANDSHAKE;
dcb.fOutX = TRUE;            // XON/XOFF output
dcb.fInX  = TRUE;            // XON/XOFF input

SetCommState(hComm, &dcb);

// Timeouts
COMMTIMEOUTS timeouts;
timeouts.ReadIntervalTimeout = 100;
timeouts.ReadTotalTimeoutMultiplier = 0;
timeouts.ReadTotalTimeoutConstant = 0;
timeouts.WriteTotalTimeoutMultiplier = 0;
timeouts.WriteTotalTimeoutConstant = 0;
SetCommTimeouts(hComm, &timeouts);
```

**Reading (overlapped):**

```c
OVERLAPPED ov = {0};
ov.hEvent = CreateEvent(NULL, TRUE, FALSE, NULL);

DWORD bytesRead;
ReadFile(hComm, buffer, bufferSize, &bytesRead, &ov);

// Wait for completion
WaitForSingleObject(ov.hEvent, INFINITE);
GetOverlappedResult(hComm, &ov, &bytesRead, FALSE);
```

**Modem signals:**

| Operation | POSIX | Win32 |
|-----------|-------|-------|
| Get status | `ioctl(TIOCMGET)` | `GetCommModemStatus(&status)` |
| Check CTS | `status & TIOCM_CTS` | `status & MS_CTS_ON` |
| Check DSR | `status & TIOCM_DSR` | `status & MS_DSR_ON` |
| Check DCD | `status & TIOCM_CD` | `status & MS_RLSD_ON` |
| Check RI | `status & TIOCM_RI` | `status & MS_RING_ON` |
| Set DTR | `ioctl(TIOCMBIS, TIOCM_DTR)` | `EscapeCommFunction(hComm, SETDTR)` |
| Clear DTR | `ioctl(TIOCMBIC, TIOCM_DTR)` | `EscapeCommFunction(hComm, CLRDTR)` |
| Set RTS | `ioctl(TIOCMBIS, TIOCM_RTS)` | `EscapeCommFunction(hComm, SETRTS)` |
| Clear RTS | `ioctl(TIOCMBIC, TIOCM_RTS)` | `EscapeCommFunction(hComm, CLRRTS)` |
| Break | `tcsendbreak(fd, 0)` | `SetCommBreak` → sleep → `ClearCommBreak` |
| Flush | `tcflush(TCIOFLUSH)` | `PurgeComm(PURGE_RXCLEAR \| PURGE_TXCLEAR)` |

### 2.3 Swift on Windows Considerations

Swift has official Windows support since Swift 5.9, but the ecosystem is less mature:

- **swift-corelibs-foundation:** Works, but some APIs behave differently (file paths, process management)
- **Win32 interop:** Call Win32 APIs via `import WinSDK` (available in Swift toolchain for Windows)
- **Build system:** Use SwiftPM (`swift build`) — no Xcode, no xcodegen
- **No AppKit/SwiftUI:** Must use Win32, WinUI 3, or web-based UI

**Import pattern for Win32:**

```swift
#if os(Windows)
import WinSDK

func openPort(_ path: String) throws -> HANDLE {
    let handle = CreateFileW(
        path.withCString(encodedAs: UTF16.self) { $0 },
        DWORD(GENERIC_READ | GENERIC_WRITE),
        0,
        nil,
        DWORD(OPEN_EXISTING),
        DWORD(FILE_FLAG_OVERLAPPED),
        nil
    )
    guard handle != INVALID_HANDLE_VALUE else {
        throw SerialError.cannotOpen(path, Int32(GetLastError()))
    }
    return handle
}
#endif
```

### 2.4 IPC on Windows

**Unix domain sockets** are supported on Windows 10 version 1803 and later. The `sockaddr_un` structure and `AF_UNIX` constant are available. However:

- Max path length is 108 characters (same as POSIX)
- Socket path must be under `%TEMP%` or another writable directory
- `poll()` is not available — use `WSAPoll()` instead
- File permissions don't apply the same way

**Named pipes as alternative:**

```c
HANDLE hPipe = CreateNamedPipe(
    "\\\\.\\pipe\\macterm-{session-id}",
    PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE,
    1,           // Max instances
    4096, 4096,  // Buffer sizes
    0, NULL
);
ConnectNamedPipe(hPipe, &overlapped);
```

Named pipes are more idiomatic on Windows and don't have the path length limitation. The Python client would use `open("\\\\.\\pipe\\macterm-{id}", "r+b")` or `win32pipe` module.

**Recommendation:** Support both. Try `AF_UNIX` first (simpler, cross-platform Python client code), fall back to named pipes.

### 2.5 Process Management on Windows

| Concern | macOS/Linux | Windows |
|---------|-------------|---------|
| SSH binary | `/usr/bin/ssh` | `C:\Windows\System32\OpenSSH\ssh.exe` (bundled since Win10 1809) |
| Python | `python3` from `$PATH` | `python.exe` or `python3.exe` from `%PATH%` |
| Shell | `/bin/bash`, `/bin/zsh` | `cmd.exe`, `powershell.exe`, `pwsh.exe` |
| PTY | `forkpty()` / `openpty()` | `CreatePseudoConsole()` (ConPTY, Win10 1809+) |
| Home dir | `NSHomeDirectory()` | `%USERPROFILE%` via `GetEnvironmentVariable` |

**ConPTY:** Windows pseudo-console API is needed for proper terminal emulation in local shell sessions. ConPTY creates a pseudo-terminal that handles VT100 sequences. This is what Windows Terminal uses internally.

### 2.6 Windows UI Options

#### Option A: WinUI 3 (Native Windows)

Modern Windows UI framework (successor to UWP/WPF). Requires C++ or C#.

| Component | Widget |
|-----------|--------|
| Application | `Microsoft.UI.Xaml.Application` |
| Terminal | Windows Terminal control or custom XAML canvas |
| Navigation | `NavigationView` (sidebar) |
| Settings | `SettingsCard` (WinUI Community Toolkit) |

**Con:** Can't use Swift directly. Would need a C++ or C# shell calling Swift via FFI.

#### Option B: Tauri + xterm.js (Same as Linux)

If the Tauri approach is chosen for Linux, Windows gets the same UI for free. WebView2 (Chromium-based) is included in Windows 10/11.

#### Option C: Qt (C++)

Qt works on Windows with full native look-and-feel. `QSerialPort` handles serial I/O natively, eliminating the need for a custom Win32 serial backend.

### 2.7 Windows Packaging

| Format | Tool | Distribution |
|--------|------|-------------|
| `.msi` | WiX Toolset | Traditional installer |
| MSIX | MSIX Packaging Tool | Microsoft Store, sideload |
| Portable `.exe` | N/A | No install, single executable |
| winget | `winget` manifest | `winget install macterm` |
| Chocolatey | `.nuspec` | `choco install macterm` |
| Scoop | JSON manifest | `scoop install macterm` |

**Recommended:** Start with portable `.exe` (simplest) + `.msi` installer (corporate-friendly). Add winget manifest for discoverability.

---

## 3. Build System & CI/CD

### 3.1 Build System Changes

| Platform | Current | Cross-Platform |
|----------|---------|---------------|
| macOS | xcodegen → Xcode → xcodebuild | Keep as-is (GUI app + CLI) |
| Linux | N/A | SwiftPM (`swift build`) — CLI only initially |
| Windows | N/A | SwiftPM (`swift build`) or CMake |

**Current state:** No `Package.swift` exists. The macOS build uses `project.yml` (xcodegen) exclusively, with the CLI target sharing `MacTerm/Models/` via source entries. A `Package.swift` must be created for cross-platform builds. It will coexist with `project.yml`:

> **Note:** The `Package.swift` example below assumes the PAL protocols from [CrossPlatformPAL.md](CrossPlatformPAL.md) have been implemented and the code reorganized into `MacTermCore/` directories. Until then, a simpler `Package.swift` pointing at the existing `MacTerm/Models/` and `MacTermCLI/` directories can be used as a starting point.

```swift
// Package.swift
import PackageDescription

let package = Package(
    name: "MacTerm",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "macterm", targets: ["MacTermCLI"]),
        .library(name: "MacTermCore", targets: ["MacTermCore"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.2.0"),
        // SwiftTerm only needed for macOS GUI target (not part of Package.swift)
    ],
    targets: [
        // Shared model layer — platform-neutral decoders, transfers, stores
        .target(
            name: "MacTermCore",
            path: "MacTermCore/Models"
        ),

        // Platform backends — conditionally compiled per OS
        .target(
            name: "MacTermPlatform",
            dependencies: ["MacTermCore"],
            path: "MacTermCore/Platform",
            sources: {
                var sources = ["Protocols/", "PlatformFactory.swift", "PlatformPaths.swift"]
                #if os(macOS)
                sources.append("Darwin/")
                #elseif os(Linux)
                sources.append("Linux/")
                #elseif os(Windows)
                sources.append("Windows/")
                #endif
                // POSIXSerialConnection is shared between macOS and Linux
                #if os(macOS) || os(Linux)
                sources.append("POSIX/")
                #endif
                return sources
            }()
        ),

        // CLI binary — compiles on all platforms
        .executableTarget(
            name: "MacTermCLI",
            dependencies: [
                "MacTermCore",
                "MacTermPlatform",
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
            ],
            path: "MacTermCLI"
        ),

        // Tests — model tests run on all platforms
        .testTarget(
            name: "MacTermTests",
            dependencies: ["MacTermCore", "MacTermPlatform"],
            path: "MacTermTests"
        ),
    ]
)
```

> **Note:** The macOS GUI app continues to build via `xcodegen` + `project.yml` and links `MacTermCore` as a framework target. The `Package.swift` is for CLI and cross-platform CI only.

### 3.2 CI Matrix

```yaml
# .github/workflows/build.yml
name: Build & Test
on: [push, pull_request]

jobs:
  build:
    strategy:
      matrix:
        include:
          - os: macos-14
            swift: "5.9"
            build_cmd: "xcodegen generate && xcodebuild test ..."
          - os: ubuntu-22.04
            swift: "5.9"
            build_cmd: "swift test"
          - os: windows-2022
            swift: "5.9"
            build_cmd: "swift test"

    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - uses: swift-actions/setup-swift@v2
        with:
          swift-version: ${{ matrix.swift }}
      - run: ${{ matrix.build_cmd }}
```

### 3.3 Cross-Platform Test Strategy

| Test Category | Where It Runs | Notes |
|--------------|---------------|-------|
| Model/decoder unit tests | All platforms | Pure Swift, zero platform deps |
| Serial connection tests | macOS + Linux | PTY-based loopback |
| Serial connection tests | Windows | `com0com` virtual null-modem |
| UI tests | Platform-specific | Different framework per platform |
| Integration tests (full app) | macOS only initially | Expand as UIs are built |
| Python scripting bridge | All platforms | Needs Python 3 in CI |

---

## 4. Migration Checklist

### Foundation: CLI — COMPLETE

All 5 CLI phases are done:
- [x] CLI Phase 0: `AppControlServer` socket for session management
- [x] CLI Phase 1: `macterm` CLI binary with Swift Argument Parser (17 commands)
- [x] CLI Phase 2: Extended per-session socket protocol (hex, decoder, log, config, script)
- [x] CLI Phase 3: `HeadlessSession` + headless mode (`macterm direct`)
- [x] CLI Phase 4: Streaming/follow mode (subscribe/unsubscribe, `StreamingSocketClient`)
- [x] CLI Phase 5: Shell completions, CLI config, settings command

**Code sharing:** `project.yml` source entries (macOS GUI) + `Package.swift` (Linux/Windows CLI). `#if MACTERM_GUI` guards SwiftUI in 8 model files. `CombineShim.swift` stubs `ObservableObject`/`@Published` on non-Apple platforms.

### XP Phase 0: Platform Abstraction Layer + Package.swift — COMPLETE

**Done (via `#if os()` guards instead of formal protocols):**
- [x] Create `Package.swift` that builds CLI + shared models via `swift build`
- [x] `CombineShim.swift` for `ObservableObject`/`@Published` on Linux
- [x] `#if canImport(Combine)` guards on all 20 model files
- [x] `TermFlag` typealias bridging termios `UInt` vs `tcflag_t`
- [x] Glibc socket shims (`SOCK_STREAM`, `close`, `connect`)
- [x] `#if os(macOS)` guards for IOKit, IOSSIOSPEED, CFStream, security-scoped resources
- [x] Verify `swift build` + `swift test` work on Linux via `Package.swift`

**Note:** Formal PAL protocols (`SerialPortEnumerator`, `PlatformFactory`, etc.) were not needed. The Tauri migration uses Rust's `serialport` crate for all platform abstraction, making Swift PAL protocols unnecessary.

### Tauri Migration — COMPLETE (April 2026)

All major features ported from Swift to Rust + TypeScript:

- [x] Rust backend: serial.rs, pty_session.rs, session.rs, decoders/ (AT, NMEA, Modbus RTU/ASCII, Frame), hex_store.rs, logger.rs, transfer/ (XMODEM/YMODEM/ZMODEM + CRC), macros.rs, script_server.rs, profiles.rs, settings.rs, router.rs
- [x] Rust CLI: 8 clap subcommands (ports, direct, send, hex, decoders, settings, info, status)
- [x] React frontend: 13 components (Sidebar, ConnectionDialog, StatusBar, HexView, DecoderPane, ScriptPanel, MacroEditor, MacroList, ProfileManager, SettingsPanel, RouterView, TransferProgress)
- [x] Multi-session support with per-session isolation
- [x] SSH/Shell sessions via portable-pty crate
- [x] Connection profiles with persistence
- [x] Settings persistence (~/.config/macterm/)
- [x] ~300+ Rust tests, ~100+ TypeScript tests
- [x] CI: 4 GitHub Actions jobs (Tauri Rust+TS, Linux Swift, macOS Build, macOS Tests)

### XP Phase 1: Linux — COMPLETE

#### 1a. Swift CLI on Linux — COMPLETE (April 2026)

Tested on Ubuntu 24.04 / Swift 6.0.3 with FTDI FT232R hardware.

- [x] Install Swift toolchain on target Linux machine (Ubuntu 24.04)
- [x] Run `swift build` for shared models + `MacTermCLI` on Ubuntu
- [x] Fix swift-corelibs-foundation incompatibilities (Combine → CombineShim, Darwin → Glibc)
- [x] Implement Linux port discovery (`/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`, `/dev/ttyAMA*`) with sysfs friendly names
- [x] Filter phantom ttyS* ports (sysfs type > 0)
- [x] Verify serial I/O works on Linux (termios open/configure/read/write, loopback confirmed)
- [x] Verify Unix domain sockets work on Linux (ScriptServer, SocketClient, StreamingSocketClient)
- [x] Verify modem signal control works on Linux (TIOCMGET/TIOCMBIS/TIOCMBIC)
- [x] Run full test suite on Linux — 743 tests pass (`swift test`)
- [x] Test `macterm direct /dev/ttyUSB0 --baud 115200` end-to-end — TX/RX loopback verified
- [x] Test `macterm ports` — FTDI detected with manufacturer, product, VID/PID, driver via sysfs
- [x] Test socket protocol — session_info, send, hex_dump, decoder_list, modem_status, get_config all working

**Lower-priority Swift CLI items not yet verified on Linux:**
- [ ] `macterm direct` interactive mode (without `--background`)
- [ ] `--reconnect` flag (USB hotplug re-enumeration)
- [ ] `macterm follow`, `macterm hex dump --follow`, `macterm decoders messages --follow`
- [ ] Python scripting bridge on Linux (`macterm script run/batch`)
- [ ] Custom baud rates (`termios2` BOTHER — needs implementation)
- [ ] Router engine with real dual-port hardware
- [ ] HexDataStore timer-based flush (may need RunLoop on Linux)
- [ ] Write udev rules for serial port permissions (`dialout` group)

#### 1b. Tauri GUI on Linux — COMPLETE
- [x] Tauri app with React + xterm.js (single codebase for all platforms)
- [x] 13 React components covering all major views
- [x] Rust backend with all features
- [x] `.deb` and `.AppImage` packaging via Tauri build

### XP Phase 2: Windows — IN PROGRESS

#### 2a. Tauri on Windows — BUILDS, UNTESTED
- [x] Tauri app compiles for Windows (`.msi` and `.exe` produced)
- [x] Rust `serialport` crate handles Win32 serial abstraction
- [ ] End-to-end testing with real serial hardware on Windows
- [ ] Verify COM port enumeration and connection
- [ ] Verify modem signal control
- [ ] Test SSH/Shell sessions
- [ ] Test Python scripting bridge

#### 2b. GUI on Windows — COMPLETE (same Tauri app)
- [x] Same React + xterm.js app — built once, runs everywhere

### XP Phase 3: Polish — IN PROGRESS

- [ ] UI polish (styling, resizable panels, keyboard shortcuts, context menus)
- [ ] Modbus active client (polling mode — passive decoding is complete)
- [ ] Windows end-to-end testing with real serial hardware
- [ ] Platform-appropriate keyboard shortcuts
- [ ] Native file dialogs per platform
- [ ] Auto-update mechanism per platform
- [ ] Accessibility testing per platform
- [ ] Performance benchmarking (high baud rates, large transfers, router throughput)
- [ ] Documentation: installation guides per platform
- [ ] Homebrew / apt / winget / scoop package manifests
