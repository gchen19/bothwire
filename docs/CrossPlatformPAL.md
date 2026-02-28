# Platform Abstraction Layer (PAL) — Design Document

## 1. Overview

The Platform Abstraction Layer defines Swift protocols that isolate all platform-specific code behind clean interfaces. The existing macOS implementation becomes one backend; Linux and Windows backends implement the same protocols with native system calls.

The goal of Phase 0 is to introduce these protocols and refactor the current code behind them **without changing any behavior**. All existing tests must continue to pass.

---

## 2. Protocol Definitions

### 2.1 SerialPortEnumerator

Replaces: `SerialPortManager` (IOKit + `/dev` scanning)

```swift
/// Discovers serial ports available on the system.
protocol SerialPortEnumerator: ObservableObject {
    /// Currently available serial port identifiers.
    /// On macOS/Linux: paths like "/dev/cu.usbserial-1410"
    /// On Windows: names like "COM3"
    var availablePorts: [SerialPortDescriptor] { get }

    /// Refresh the port list immediately.
    func refresh()

    /// Begin polling for port changes at the given interval.
    func startMonitoring(interval: TimeInterval)

    /// Stop polling.
    func stopMonitoring()

    /// Query detailed info about a specific port (driver name, max speed).
    func portInfo(for port: SerialPortDescriptor) -> PortInfo?
}

/// Platform-neutral port identifier.
struct SerialPortDescriptor: Hashable, Identifiable, CustomStringConvertible {
    /// System identifier (e.g., "/dev/cu.usbserial-1410" or "COM3")
    let systemPath: String

    /// Human-readable display name (e.g., "USB Serial Port (COM3)")
    let displayName: String

    var id: String { systemPath }
    var description: String { displayName }
}

struct PortInfo {
    var driverName: String?
    var ratedSpeed: Int?
    var maximumSpeed: Int?
}
```

**Platform backends:**

| Platform | Implementation |
|----------|---------------|
| macOS | Scan `/dev/cu.*` + `/dev/tty.*`; IOKit for `portInfo()` |
| Linux | Scan `/dev/ttyUSB*`, `/dev/ttyACM*`, `/dev/ttyS*`; read `/sys/class/tty/*/device/` for info |
| Windows | `SetupDiGetClassDevs(GUID_DEVINTERFACE_COMPORT)` to enumerate COM ports; registry for friendly names |

### 2.2 SerialPortConnection

Replaces: `SerialConnection` (POSIX termios + Darwin ioctls)

```swift
/// A connection to a serial port. Handles open/close, configuration,
/// read/write, and modem signal control.
protocol SerialPortConnection: ObservableObject {
    var isConnected: Bool { get }
    var bytesSent: Int { get }
    var bytesReceived: Int { get }

    var portDescriptor: SerialPortDescriptor { get }
    var config: SerialPortConfig { get set }

    /// Data delivery callbacks (same semantics as current SerialConnection)
    var onDataReceived: ((Data) -> Void)? { get set }
    var dataInterceptor: ((Data) -> Void)? { get set }
    var dataObservers: [(Data) -> Void] { get set }
    var onDisconnected: ((Error?) -> Void)? { get set }

    /// Open the port and apply configuration.
    func connect() throws

    /// Close the port.
    func disconnect()

    /// Send raw bytes.
    func send(_ data: Data) throws

    /// Send a UTF-8 string.
    func send(_ string: String) throws

    /// Send a break signal.
    func sendBreak()

    /// Update configuration while connected.
    func updateConfig(_ newConfig: SerialPortConfig) throws

    /// Control DTR line.
    func setDTR(_ enabled: Bool)

    /// Control RTS line.
    func setRTS(_ enabled: Bool)

    /// Read modem status lines.
    func modemStatus() -> ModemStatus
}

struct ModemStatus {
    var cts: Bool = false
    var dsr: Bool = false
    var dcd: Bool = false
    var ri: Bool = false
}
```

**Platform-specific details:**

| Operation | macOS | Linux | Windows |
|-----------|-------|-------|---------|
| Open | `open(path, O_RDWR \| O_NOCTTY \| O_NONBLOCK)` | Same | `CreateFile("\\\\.\\COM3", GENERIC_READ \| GENERIC_WRITE, ...)` |
| Exclusive | `ioctl(fd, TIOCEXCL)` | `ioctl(fd, TIOCEXCL)` | `CreateFile` with `dwShareMode=0` |
| Configure | `termios` + `tcsetattr` | `termios` + `tcsetattr` | `DCB` + `SetCommState` |
| Custom baud | `IOSSIOSPEED` (0x80045402) | `termios2` with `BOTHER` | `DCB.BaudRate = customValue` |
| Read | `read(fd, ...)` on background thread | Same | `ReadFile(hComm, ...)` overlapped |
| Write | `write(fd, ...)` | Same | `WriteFile(hComm, ...)` overlapped |
| Modem get | `ioctl(fd, TIOCMGET)` | Same | `GetCommModemStatus(hComm, ...)` |
| DTR/RTS set | `ioctl(fd, TIOCMBIS/TIOCMBIC)` | Same | `EscapeCommFunction(hComm, SETDTR/CLRDTR)` |
| Break | `tcsendbreak(fd, 0)` | Same | `SetCommBreak` / `ClearCommBreak` |
| Flush | `tcflush(fd, TCIOFLUSH)` | Same | `PurgeComm(hComm, PURGE_RXCLEAR \| PURGE_TXCLEAR)` |
| Close | `close(fd)` | Same | `CloseHandle(hComm)` |

### 2.3 IPCTransport

Replaces: Raw socket code in `ScriptServer` (`AF_UNIX`, `sockaddr_un`, `bind`, `listen`, `accept`, `poll`)

```swift
/// Abstraction over inter-process communication for the scripting bridge.
protocol IPCTransport {
    /// A unique address for clients to connect to (path or URL).
    var address: String { get }

    /// Start listening for connections. Calls handler when a client connects.
    func start(onClientConnected: @escaping (IPCClientConnection) -> Void) throws

    /// Stop listening and close all connections.
    func stop()
}

/// A single client connection on the IPC channel.
protocol IPCClientConnection {
    /// Read a newline-delimited message. Returns nil on disconnect.
    func readLine() async throws -> String?

    /// Write a response string.
    func write(_ data: Data) throws

    /// Close this client connection.
    func close()
}
```

**Platform backends:**

| Platform | Implementation |
|----------|---------------|
| macOS/Linux | Unix domain socket at `/tmp/macterm-{id}.sock` (current implementation) |
| Windows | Unix domain socket (Win10 1803+) at `%TEMP%\macterm-{id}.sock`, or named pipe `\\.\pipe\macterm-{id}` as fallback |

### 2.4 ProcessLauncher

Replaces: Direct use of Foundation `Process` in `ScriptEngine` and `SSHKeyManager`

```swift
/// Launches and manages external processes (Python, ssh-keygen, etc.).
protocol ProcessLauncher {
    /// Launch a process with the given executable, arguments, and environment.
    func launch(
        executablePath: String,
        arguments: [String],
        environment: [String: String]?,
        workingDirectory: String?,
        stdout: @escaping (Data) -> Void,
        stderr: @escaping (Data) -> Void,
        onExit: @escaping (Int32) -> Void
    ) throws -> ProcessHandle
}

/// Handle to a running process.
protocol ProcessHandle {
    var isRunning: Bool { get }
    func terminate()
    func waitUntilExit()
}
```

This is a thin wrapper. On macOS and Linux, Foundation `Process` works. On Windows, it may need a `CreateProcess` fallback if Foundation is unreliable.

### 2.5 PlatformPaths

Replaces: Hardcoded paths (`/tmp/`, `~`, `/dev/`)

```swift
/// Platform-appropriate file system paths.
enum PlatformPaths {
    /// Temporary directory for IPC sockets, scratch files.
    static var tempDirectory: String { ... }

    /// User's home directory.
    static var homeDirectory: String { ... }

    /// Application support directory for config/profiles.
    static var appSupportDirectory: String { ... }

    /// SSH directory (~/.ssh on Unix, %USERPROFILE%\.ssh on Windows).
    static var sshDirectory: String { ... }

    /// Default shell executable.
    static var defaultShell: String { ... }

    /// SSH executable path.
    static var sshExecutable: String { ... }
}
```

---

## 3. SerialPortConfig Portability

`SerialPortConfig` is already mostly portable. The one macOS-specific piece is `DataBits.cflag` which returns `CS5`/`CS6`/`CS7`/`CS8` constants from termios. These exist identically on Linux.

For Windows, the config struct itself is portable — the translation to `DCB` fields happens inside the Windows `SerialPortConnection` implementation.

**Recommendation:** Keep `SerialPortConfig` as-is. Move the `cflag` computed property behind a `#if os(Windows)` conditional or into the platform backend.

---

## 4. Migration Strategy

### Relationship to CLI `MacTermCore` Framework

The [CLI Planning Document](CLI-Planning.md) Phase 3 calls for extracting a `MacTermCore` shared framework so both the GUI app and CLI binary can link the same model code. The PAL protocols should live **inside** `MacTermCore`, with platform backends as separate source groups:

```
MacTermCore/                        # Shared framework (CLI Phase 3)
├── Models/                         # Platform-neutral models (already portable)
│   ├── SerialPortConfig.swift
│   ├── Session.swift
│   ├── ConnectionProfile.swift
│   ├── all decoders, transfers, stores...
│   └── ScriptReceiveBuffer.swift
├── Platform/                       # PAL (Cross-Platform Phase 0)
│   ├── Protocols/
│   │   ├── SerialPortEnumerator.swift
│   │   ├── SerialPortConnectionProtocol.swift
│   │   ├── IPCTransport.swift
│   │   └── ProcessLauncher.swift
│   ├── Darwin/                     # macOS backend
│   ├── Linux/                      # Linux backend (XP Phase 1)
│   ├── Windows/                    # Windows backend (XP Phase 2)
│   ├── PlatformFactory.swift
│   └── PlatformPaths.swift
```

This means the CLI `MacTermCore` extraction and the PAL protocol introduction can happen **in the same refactor** or sequentially. The CLI work naturally creates the framework boundary; the PAL adds the platform boundary within it.

### Step 1: Define protocols (new files)

Create the protocol files inside `MacTermCore/Platform/Protocols/`:

```
MacTermCore/Platform/Protocols/
├── SerialPortEnumerator.swift
├── SerialPortConnectionProtocol.swift
├── IPCTransport.swift
├── ProcessLauncher.swift
├── PlatformPaths.swift
```

### Step 2: Conform existing classes

Make the current implementations conform to the protocols:

| Current Class | Conforms To | Changes |
|--------------|-------------|---------|
| `SerialPortManager` | `SerialPortEnumerator` | Return `[SerialPortDescriptor]` instead of `[String]` |
| `SerialConnection` | `SerialPortConnection` | Add `portDescriptor` property, extract `ModemStatus` to protocol file |
| `ScriptServer` (socket code) | `IPCTransport` | Extract socket logic into `UnixSocketTransport` class |
| `ScriptEngine` (Process usage) | `ProcessLauncher` | Extract into `FoundationProcessLauncher` class |

### Step 3: Update consumers

All code that currently creates `SerialConnection(portPath:)` or `SerialPortManager()` directly should receive them via dependency injection or a factory:

```swift
/// Factory that creates platform-appropriate implementations.
enum PlatformFactory {
    static func makeSerialEnumerator() -> any SerialPortEnumerator {
        #if os(macOS)
        return DarwinSerialPortEnumerator()
        #elseif os(Linux)
        return LinuxSerialPortEnumerator()
        #elseif os(Windows)
        return WindowsSerialPortEnumerator()
        #endif
    }

    static func makeSerialConnection(
        port: SerialPortDescriptor,
        config: SerialPortConfig
    ) -> any SerialPortConnection {
        #if os(macOS) || os(Linux)
        return POSIXSerialConnection(port: port, config: config)
        #elseif os(Windows)
        return Win32SerialConnection(port: port, config: config)
        #endif
    }
}
```

The CLI's `HeadlessSession` (CLI Phase 3) and the GUI's `SessionContainerView` both use `PlatformFactory` — neither knows which platform backend is active.

### Step 4: Verify

- All existing unit tests pass without modification
- No behavioral changes observable by the user
- `SerialConnectionTests` still work against the protocol-conforming class
- CLI `macterm direct` still works via `PlatformFactory`

---

## 5. File Organization (Post-Refactor)

After both the CLI `MacTermCore` extraction and PAL introduction:

```
MacTermCore/                               # Shared framework (no SwiftUI/AppKit)
├── Models/
│   ├── SerialPortConfig.swift             # Portable config struct
│   ├── Session.swift                      # ConnectionType, SessionConfig
│   ├── ConnectionProfile.swift            # Profile model + ProfileStore
│   ├── Macro.swift                        # Macro model + MacroStore
│   ├── XmodemTransfer.swift               # XMODEM protocol engine
│   ├── YmodemTransfer.swift               # YMODEM protocol engine
│   ├── ZmodemTransfer.swift               # ZMODEM protocol engine
│   ├── ProtocolDecoder.swift              # Core decoder types
│   ├── ATCommandDecoder.swift             # AT decoder
│   ├── NMEADecoder.swift                  # NMEA decoder
│   ├── FrameDecoder.swift                 # Binary frame decoder
│   ├── ModbusPDU.swift                    # Modbus utilities
│   ├── ModbusRTUDecoder.swift             # Modbus RTU decoder
│   ├── ModbusASCIIDecoder.swift           # Modbus ASCII decoder
│   ├── JSONPluginDecoder.swift            # JSON rule decoder
│   ├── DecoderStore.swift                 # Decoder registry
│   ├── DecoderEngine.swift                # Per-session decoder engine
│   ├── HexDataStore.swift                 # Hex view data
│   ├── ScriptReceiveBuffer.swift          # Script RX buffer
│   ├── ScriptServer.swift                 # Uses IPCTransport protocol
│   ├── ScriptEngine.swift                 # Uses ProcessLauncher protocol
│   ├── RouterConfig.swift                 # Router session config
│   ├── RouterEngine.swift                 # Bidirectional forwarding
│   └── RouterTrafficStore.swift           # Traffic ring buffer
├── Platform/
│   ├── Protocols/
│   │   ├── SerialPortEnumerator.swift     # Protocol definition
│   │   ├── SerialPortConnectionProtocol.swift  # Protocol definition
│   │   ├── IPCTransport.swift             # Protocol definition
│   │   └── ProcessLauncher.swift          # Protocol definition
│   ├── Darwin/
│   │   ├── DarwinSerialPortEnumerator.swift    # IOKit scanning
│   │   ├── POSIXSerialConnection.swift         # termios (shared macOS+Linux)
│   │   └── DarwinCustomBaud.swift              # IOSSIOSPEED
│   ├── Linux/
│   │   ├── LinuxSerialPortEnumerator.swift     # /dev/ttyUSB* + sysfs
│   │   └── LinuxCustomBaud.swift               # termios2 BOTHER
│   ├── Windows/
│   │   ├── WindowsSerialPortEnumerator.swift   # SetupDi COM enumeration
│   │   └── Win32SerialConnection.swift         # CreateFile/DCB/ReadFile
│   ├── PlatformFactory.swift
│   └── PlatformPaths.swift

MacTerm/                                   # macOS GUI app (links MacTermCore)
├── MacTermApp.swift
├── Models/
│   ├── SessionStore.swift                 # Observable session list (SwiftUI)
│   ├── AppControlServer.swift             # App-level socket (CLI Phase 0)
│   └── TerminalAppearance.swift           # NSColor/NSFont (macOS-only)
└── Views/
    └── (all SwiftUI views)

MacTermCLI/                                # CLI binary (links MacTermCore)
├── main.swift
├── Commands/
│   └── (Swift Argument Parser commands)
├── HeadlessSession.swift                  # Direct serial without GUI
├── SocketClient.swift                     # Connects to app/session sockets
└── OutputFormatter.swift                  # Human-readable vs JSON
```

---

## 6. What Does NOT Need Abstraction

These components are already platform-neutral and need no protocol wrapping:

- **Protocol decoders** (AT, NMEA, Modbus, Frame, JSON) — Pure Swift, operate on `Data` byte streams
- **Transfer protocols** (XMODEM, YMODEM, ZMODEM) — Operate on `send`/`receive` closures, no system calls
- **Data models** (Session, SessionConfig, ConnectionProfile, Macro, RouterConfig) — Pure Codable structs
- **Stores** (SessionStore, MacroStore, DecoderStore, ProfileStore) — Use FileManager (portable via swift-corelibs-foundation)
- **Utilities** (HexLine, HexDataStore, ScriptReceiveBuffer, DecoderEngine) — Pure Swift logic
- **RouterEngine** — Uses `SerialConnection` via callbacks; once `SerialConnection` conforms to the protocol, RouterEngine works unchanged

---

## 7. Testing Strategy for PAL

### Protocol-level tests

Write tests against the protocols, not the concrete implementations. This lets the same test suite run against any backend:

```swift
func testSerialConnection(_ connection: any SerialPortConnection) {
    // Generic tests that work with any platform implementation
}
```

### Mock implementations for CI

For CI environments without serial hardware, provide mock implementations:

```swift
class MockSerialConnection: SerialPortConnection {
    // Loopback: echoes sent data back as received data
}

class MockSerialEnumerator: SerialPortEnumerator {
    // Returns a fixed list of fake ports
}
```

### Platform-specific integration tests

Each platform backend should have integration tests that run on real or virtual hardware:

| Platform | Test mechanism |
|----------|---------------|
| macOS | PTY-based loopback (existing `SerialConnectionTests` pattern) |
| Linux | PTY-based loopback (identical to macOS) |
| Windows | COM port pair via `com0com` virtual null-modem driver |

---

## 8. Dependency on UI Strategy

The PAL is **independent** of the UI decision. Whether the UI is SwiftUI, GTK, Tauri, or Qt, the model layer protocols remain the same. This means Phase 0 can proceed immediately regardless of which UI direction is chosen.

The only UI-adjacent protocol is the terminal emulator integration. Currently, `SerialTerminalView` (SwiftUI) directly creates a `SerialConnection`. Post-refactor, the view will receive a `any SerialPortConnection` from its parent, keeping the view layer thin.

### CLI as a UI-Independent Interface

The CLI planning document introduces an important observation: the **socket-based architecture** (`AppControlServer` + per-session `ScriptServer`) effectively acts as a platform-neutral API layer between any UI and the model core. A cross-platform GUI could communicate with `MacTermCore` either by:

1. **Direct linking** — Import `MacTermCore` as a framework and call APIs directly (same process)
2. **Socket IPC** — Connect to the same Unix/named-pipe sockets that the CLI uses (separate process)

Option 2 is particularly interesting for the Tauri/web UI path: a Rust backend could connect to the `MacTermCore` process via sockets, avoiding the complexity of Swift-to-Rust FFI entirely. The existing JSON wire protocol (documented in [PythonScriptingBridge.md](PythonScriptingBridge.md) and [CLI-Planning.md](CLI-Planning.md)) becomes the cross-language integration point.

```
Tauri (Rust) ──socket──→ MacTermCore (Swift process) ──termios──→ Serial Port
     │                         │
     ▼                         ▼
  Web UI                  Decoders, Transfers,
  (xterm.js)              Stores, ScriptBridge
```

This "MacTermCore as a service" model means the Swift model layer doesn't need to be rewritten — it just needs to compile and run on each platform, with platform-specific serial backends behind the PAL protocols.
