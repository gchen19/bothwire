# Learning Swift Through MacTerm

> **Last updated:** 2026-04-11
>
> A guided tour of the MacTerm Swift codebase for learning Swift and SwiftUI.
> The Swift app lives in `MacTerm/` (GUI) and `MacTermCLI/` (command-line tool).

## How to Use This Guide

1. Read each file in the order listed below — they go from simple to complex
2. Read the matching test file alongside each source file (tests are in `MacTermTests/`)
3. Modify something, run the tests, see what happens
4. Use the concept tables to know what to pay attention to in each file

## Quick Commands

```bash
# Generate the Xcode project (required after adding/removing .swift files)
xcodegen generate

# Run all GUI unit tests
xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS'

# Run all CLI tests
xcodebuild test -project MacTerm.xcodeproj -scheme MacTermCLI -destination 'platform=macOS'

# Build the app
xcodebuild -project MacTerm.xcodeproj -scheme MacTerm -destination 'platform=macOS' build

# Build the CLI
xcodebuild -project MacTerm.xcodeproj -scheme MacTermCLI -destination 'platform=macOS' build

# Open in Xcode (for breakpoints, code completion, jump-to-definition)
open MacTerm.xcodeproj
```

> **Tip:** Xcode gives you autocomplete, inline errors, and Cmd+Click jump-to-definition. Use it alongside this guide — it's the best way to explore Swift types.

---

## Part 1: Models (Business Logic)

All model source is in `MacTerm/Models/`. These files contain no UI code and are shared between the GUI app and the CLI.

### Level 1: Data Types (start here)

#### `ProtocolDecoder.swift` — Enums, protocols, computed properties

**What it does:** Defines the core types used by every protocol decoder — directions, colors, messages, and the decoder interface.

**Concepts you'll learn:**
- `enum` with raw values (`DataDirection: String` → `"TX"`, `"RX"`)
- `enum` with computed properties (`ANSIHighlight.sgrCode` — a `switch` that returns ANSI escape strings)
- `protocol` definition (`ProtocolDecoderType` — Swift's version of an interface)
- `struct` with stored and computed properties (`DecodedMessage`)
- `CaseIterable` — auto-generates an array of all enum cases
- `Codable` — automatic JSON serialization
- `#if MACTERM_GUI` — conditional compilation (include SwiftUI code only in the app target)

**Key pattern: defining an interface**
```swift
protocol ProtocolDecoderType: AnyObject {
    var name: String { get }
    var decoderID: String { get }
    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage]
    func reset()
}
```

**Read:** The `DataDirection` enum, `ANSIHighlight` (trace the `switch` in `sgrCode`), the `ProtocolDecoderType` protocol.

---

#### `Session.swift` — Enums with associated behavior

**What it does:** Defines connection types (Serial, SSH, Shell, Router) and session configuration.

**Concepts you'll learn:**
- `enum` conforming to multiple protocols (`CaseIterable, Identifiable`)
- Computed properties on enums (`systemImage` maps each case to an SF Symbol name)
- `struct` with default values (`baudRate: Int = 115200`)
- `switch` for exhaustive case handling (the compiler forces you to handle every case)
- `UUID()` for automatic unique IDs

**Key pattern: enum with computed property**
```swift
enum ConnectionType: String, CaseIterable, Identifiable {
    case serial = "Serial"
    case ssh = "SSH"
    case shell = "Local Shell"

    var systemImage: String {
        switch self {
        case .serial: return "cable.connector"
        case .ssh:    return "network"
        case .shell:  return "terminal"
        // ...
        }
    }
}
```

**Read:** `ConnectionType` enum, `SessionConfig` struct (note the default values), `processInfo` computed property.

**Test file:** `MacTermTests/SessionConfigTests.swift`

---

#### `LogPalette.swift` — Static data + conditional compilation

**What it does:** A centralized color palette used by hex views, decoder views, and HTML export.

**Concepts you'll learn:**
- Nested `struct` (`LogPalette.ColorDef`)
- `static let` for constants attached to a type
- `#if MACTERM_GUI` to conditionally include SwiftUI `Color` (excluded in CLI builds)
- `String(format:)` for hex formatting (`"#%02x%02x%02x"`)

**Key pattern: one definition, two outputs**
```swift
struct ColorDef {
    let r: UInt8, g: UInt8, b: UInt8

    #if MACTERM_GUI
    var color: Color { Color(red: Double(r)/255, ...) }  // SwiftUI
    #endif

    var hex: String { String(format: "#%02x%02x%02x", r, g, b) }  // HTML
}
```

**Read:** The whole file — it's short. Notice how one `ColorDef` serves both SwiftUI and HTML export.

---

#### `SessionStore.swift` — ObservableObject basics

**What it does:** Manages the list of active sessions and which one is selected.

**Concepts you'll learn:**
- `class` vs `struct` (classes are reference types — needed for `ObservableObject`)
- `ObservableObject` — makes the class observable by SwiftUI views
- `@Published` — property wrapper that triggers UI updates when the value changes
- Array operations: `append`, `removeAll(where:)`, `first(where:)`
- `Optional` chaining (`sessions.last?.id`)

**Key pattern: reactive data store**
```swift
class SessionStore: ObservableObject {
    @Published var sessions: [SessionConfig] = []
    @Published var selectedSessionID: UUID?

    func add(_ config: SessionConfig) {
        sessions.append(config)
        selectedSessionID = config.id  // triggers UI update
    }
}
```

**Read:** All of it (~40 lines). This is the simplest `ObservableObject` in the project.

**Test file:** `MacTermTests/SessionStoreTests.swift`

---

### Level 2: Serialization & Persistence

#### `ConnectionProfile.swift` — Codable + file I/O

**What it does:** Saves and loads connection profiles (serial port settings, SSH hosts) to a JSON file.

**Concepts you'll learn:**
- `Codable` — Swift's automatic JSON encoding/decoding
- `Optional<T>` (`String?`, `Int?`) — fields that may be absent in saved JSON
- `JSONEncoder` / `JSONDecoder` with `outputFormatting: .prettyPrinted`
- File I/O with `Data(contentsOf:)` and `data.write(to:)`
- `do { try ... } catch { ... }` — Swift error handling
- Converting between types (`toSessionConfig()` → `SessionConfig`)

**Read:** The `ConnectionProfile` struct (note all the optionals), `ProfileStore.save()`, `ProfileStore.load()`.

**Test file:** `MacTermTests/ConnectionProfileTests.swift`

```bash
# Run just these tests
xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm \
  -destination 'platform=macOS' -only-testing:MacTermTests/ConnectionProfileTests
```

---

#### `Macro.swift` — Codable with custom decoding + error enums

**What it does:** Defines macro actions (text/file sends with delays) and handles import/export with validation.

**Concepts you'll learn:**
- Custom `Codable` with `CodingKeys` and `decodeIfPresent` (for backward compatibility)
- `enum` with associated values (`MacroImportError.invalidJSON(underlying: String)`)
- `LocalizedError` protocol — custom error descriptions
- `guard let ... else { throw }` — early return on failure
- `compactMap` — transform + filter nils in one step

**Key pattern: backward-compatible decoding**
```swift
init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    delayMs = try c.decodeIfPresent(Int.self, forKey: .delayMs) ?? 100  // default if missing
    type = try c.decodeIfPresent(MacroActionType.self, forKey: .type) ?? .text
}
```

**Read:** `MacroAction` struct + its `Codable` extension, `MacroImportError` enum, the import/export functions.

**Test file:** `MacTermTests/MacroTests.swift`

---

#### `SerialPortConfig.swift` (in `SerialConnection.swift`) — Nested enums with methods

**What it does:** Configures serial port parameters (baud rate, data bits, parity) with POSIX termios flags.

**Concepts you'll learn:**
- Nested enums inside a struct (`SerialPortConfig.DataBits`, `.StopBits`, `.Parity`)
- `CaseIterable` — lets SwiftUI iterate enums in a picker
- `Identifiable` on enums (using `rawValue` as the ID)
- Computed property on an enum returning a C constant (`DataBits.cflag` → `CS5`/`CS6`/etc.)
- Cross-platform type aliases (`typealias TermFlag = ...` differs on macOS vs Linux)

**Read:** `SerialPortConfig` and its nested enums. Notice how each enum case maps to a POSIX `termios` flag.

**Test file:** `MacTermTests/SerialPortConfigTests.swift`

---

### Level 3: Data Processing

#### `HexDataStore.swift` — Byte formatting + throttled publishing

**What it does:** Accumulates serial TX/RX bytes and formats them as hex dump lines (like `hexdump -C`).

**Concepts you'll learn:**
- Working with raw bytes (`[UInt8]`, `Data`)
- `String(format: "%02X", byte)` — format a byte as two-digit hex
- ASCII printability check: `(0x20...0x7E).contains(byte)`
- Ring buffer pattern (evict oldest lines when at capacity)
- `DispatchSourceTimer` for throttled UI updates (~15fps)
- Observer pattern with `[UUID: callback]` dictionaries for multiple subscribers

**Key pattern: hex line formatting**
```swift
var hexString: String {
    var parts: [String] = []
    for i in 0..<16 {
        if i < bytes.count {
            parts.append(String(format: "%02X", bytes[i]))
        } else {
            parts.append("  ")  // padding
        }
    }
    return parts.joined(separator: " ")
}
```

**Read:** `HexLine` struct (all the computed properties), then `HexDataStore.append()` and the display timer.

**Test file:** `MacTermTests/HexLineTests.swift`

---

#### `SessionLogger.swift` — File handles + buffered I/O

**What it does:** Logs serial data to a file — either raw bytes or with ISO-8601 timestamps per line.

**Concepts you'll learn:**
- `FileHandle` for persistent file I/O (open once, write many times)
- `DispatchQueue` for thread-safe I/O (`ioQueue` serializes all writes)
- Line buffering (accumulate bytes until `\n`, then flush with timestamp)
- Safety flush pattern (force flush at 16KB even without a newline)
- `ISO8601DateFormatter` for timestamp formatting
- `deinit` — cleanup when the object is deallocated

**Read:** `start()` (file creation), `log()` (the raw vs timestamped branch), the 16KB safety flush logic.

**Test file:** `MacTermTests/SessionLoggerTests.swift`

---

### Level 4: Protocol Decoders

#### `ATCommandDecoder.swift` — Line-buffered parsing + classification

**What it does:** Decodes AT modem commands — classifies lines as commands, OK, ERROR, or URCs, and optionally injects ANSI colors into the terminal.

**Concepts you'll learn:**
- Implementing a protocol (`ProtocolDecoderType`)
- Line buffering (accumulate bytes in `Data` until CR/LF, then process)
- String classification (`hasPrefix("AT")`, `contains("ERROR")`)
- `compactMap` — transform lines into messages, discarding nils
- ANSI escape codes for terminal coloring

**Key pattern: classify then colorize**
```swift
func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
    let lines = bufferAndSplitLines(data, direction: direction)
    return lines.compactMap { classifyLine($0, direction: direction) }
}
```

**Read:** `decode()` → `bufferAndSplitLines()` → `classifyLine()`. Then read `colorize()` to see how ANSI injection works.

**Test file:** `MacTermTests/ATCommandDecoderTests.swift`

---

#### `DecoderEngine.swift` — Routing + throttled publishing

**What it does:** Routes incoming serial data through all active decoders, collects results, and publishes to the UI at ~15fps.

**Concepts you'll learn:**
- Composition over inheritance (engine *has* decoders, doesn't inherit from them)
- `DispatchSourceTimer` for throttled publishing (same pattern as `HexDataStore`)
- Observer dictionary (`[UUID: callback]`) for multi-subscriber notifications
- Message cap with ring buffer eviction (`maxMessages = 10_000`)
- Weak self in closures (`[weak self]` prevents retain cycles)

**Key pattern: multi-decoder routing**
```swift
func process(_ data: Data, direction: DataDirection) -> Data? {
    var colorized: Data? = nil
    for decoder in decoders where isEnabled(decoder.decoderID) {
        let messages = decoder.decode(data, direction: direction)
        stagedMessages.append(contentsOf: messages)
        // ... collect ANSI-colorized data for terminal injection
    }
    return colorized
}
```

**Read:** `init()` (timer setup), `process()` (routing), `publishStaged()` (throttled UI update).

**Test file:** `MacTermTests/DecoderEngineTests.swift`

---

### Level 5: Low-Level I/O

#### `SerialConnection.swift` — POSIX termios + threading

**What it does:** Opens serial ports, configures them with termios, and reads/writes bytes on a background thread.

**Concepts you'll learn:**
- POSIX C interop (`open()`, `read()`, `write()`, `close()`, `tcsetattr()`)
- `termios` struct configuration (baud rate, data bits, parity, flow control)
- Background read thread with `DispatchQueue` + `DispatchWorkItem`
- `@Published` properties for reactive UI updates (`isConnected`, `bytesSent`)
- Callback closures (`onDataReceived: ((Data) -> Void)?`)
- `DispatchSemaphore` for waiting during disconnect
- Cross-platform code (`#if os(Linux)` for Glibc vs Darwin differences)

**This is the most important Swift file in the project.** It bridges Swift's safe, high-level world with C's unsafe, low-level one.

**Read:** `connect()` (how termios is configured), `startReading()` (the background loop), `send()` (writing bytes). Take your time.

**Test file:** `MacTermTests/SerialConnectionTests.swift` (uses PTY pairs for testing without hardware)

---

### Level 6: Async/Await + Concurrency

#### `ScriptReceiveBuffer.swift` — CheckedContinuation + locks

**What it does:** Accumulates serial data and lets scripts wait for patterns (literal strings or regex) with a timeout.

**Concepts you'll learn:**
- `async/await` — Swift's structured concurrency
- `CheckedContinuation` — bridge between callback-based and async code
- `withCheckedContinuation` — suspends until manually resumed
- `NSLock` for thread-safe access to shared state
- `enum` with associated values for results (`WaitResult.matched(match:buffer:)`)
- `NSRegularExpression` for pattern matching

**Key pattern: bridging sync callbacks to async**
```swift
func waitFor(pattern: String, timeout: TimeInterval) async -> WaitResult {
    // 1. Check if already in buffer (sync)
    // 2. If not, suspend with a continuation
    return await withCheckedContinuation { continuation in
        self.pendingContinuation = continuation
        // Later, when feed() finds a match, it resumes:
        // continuation.resume(returning: .matched(...))
    }
}
```

**Read:** `feed()` (called from data observer), `waitFor()` (the async suspension point), how the continuation bridges them.

**Test file:** `MacTermTests/ScriptBridgeTests.swift`

---

#### `ScriptServer.swift` — Unix sockets + JSON protocol

**What it does:** Runs a Unix domain socket server that accepts JSON commands from Python scripts.

**Concepts you'll learn:**
- Unix domain sockets (`socket()`, `bind()`, `listen()`, `accept()`)
- JSON command dispatch (`serde_json`-like pattern but with `JSONSerialization`)
- `DispatchSource.makeReadSource` for non-blocking I/O
- Pause gate with `CheckedContinuation` (script execution pauses at a gate)
- Subscribe/unsubscribe streaming (push events through an open socket)

**This is the most complex model file.** Read it after you're comfortable with async/await and sockets.

**Test file:** `MacTermTests/ScriptBridgeTests.swift`

---

## Part 2: Views (SwiftUI)

All view source is in `MacTerm/Views/`. These files are GUI-only — they're not shared with the CLI.

### Level 1: Simple Views

#### `AboutView.swift` — Your first SwiftUI view

**What it does:** Displays the About MacTerm window with app icon, version, copyright, and website link.

**Concepts you'll learn:**
- `struct` conforming to `View` protocol
- `var body: some View` — the view builder
- `VStack` layout (vertical stack with spacing)
- View modifiers (`.font()`, `.foregroundStyle()`, `.frame()`, `.padding()`)
- `Bundle.main` for reading app metadata (version string, copyright)
- `if let` for conditional rendering (show icon only if it exists)
- `NSWorkspace.shared.open()` — open a URL in the browser

**Key pattern: a complete SwiftUI view**
```swift
struct AboutView: View {
    var body: some View {
        VStack(spacing: 12) {
            Text("MacTerm")
                .font(.system(size: 24, weight: .bold))
            Text(version)
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
        .padding(32)
        .frame(width: 340)
    }
}
```

**Read:** The entire file (59 lines). This is the simplest view in the project.

---

#### `DecoderSettingsView.swift` — Toggles, lists, and observation

**What it does:** A popover for enabling/disabling protocol decoders per session.

**Concepts you'll learn:**
- `@ObservedObject` — observe an `ObservableObject` from a parent view
- `Toggle` and `Section` for settings UI
- `ForEach` for dynamic lists
- Closures as callbacks (`onChanged: (() -> Void)?`)

---

### Level 2: Forms + State

#### `ConnectionSheet.swift` — Tabs, pickers, and conditional fields

**What it does:** The "New Connection" dialog with tabs for Serial, SSH, Shell, and Router.

**Concepts you'll learn:**
- `@State` — local mutable state in a view
- `@Binding` — two-way connection to parent state
- `Picker` with `ForEach` for dropdowns (baud rate, port selection)
- `TabView` for tabbed interfaces
- Conditional field rendering (serial shows port/baud, SSH shows host/user)
- `.onAppear` for initialization logic
- `@Environment(\.dismiss)` — close the sheet programmatically

---

### Level 3: Complex Views

#### `DecoderView.swift` — Real-time data display

**What it does:** Shows decoded protocol messages in a scrolling list with expandable fields, search, and filtering.

**Concepts you'll learn:**
- `ScrollViewReader` + `scrollTo()` for auto-scrolling
- `@State` for search text, filter selection, expansion state
- `DisclosureGroup` for expandable rows
- `.searchable()` modifier
- Filtering with `.filter { ... }` based on multiple criteria

---

#### `SessionContainerView.swift` — The orchestrator

**What it does:** The main container for a serial session — wires up the terminal, hex view, decoder view, script panel, logging, and file transfers.

**Concepts you'll learn:**
- `@StateObject` — create and own an `ObservableObject`
- `@EnvironmentObject` — access shared state from any view in the hierarchy
- `.onAppear` / `.onDisappear` for lifecycle management
- `NotificationCenter` for decoupled event handling
- `HSplitView` / `VSplitView` for resizable panes
- Toolbar building with `.toolbar { ... }`
- Sheet presentation with `.sheet(isPresented:)`

**This is the most important view file.** It shows how all the model objects are wired together.

**Read:** `.onAppear` (initialization chain), the data observer setup, the `body` layout structure.

---

## Part 3: CLI

The CLI source is in `MacTermCLI/`. It reuses all model files from `MacTerm/Models/` via shared source entries in `project.yml`.

### `MacTermCLI.swift` — ArgumentParser basics

**What it does:** Defines the root CLI command and all subcommands.

**Concepts you'll learn:**
- `ParsableCommand` protocol (from Swift ArgumentParser)
- `@Argument`, `@Option`, `@Flag` property wrappers for CLI arguments
- Nested `Subcommand` enums
- `CommandConfiguration` for help text and subcommand registration

**Read:** The root `MacTermCLI` struct, `GlobalOptions`, then pick any command in `Commands/`.

**Test file:** `MacTermCLITests/CommandTests.swift`

---

### `HeadlessSession.swift` — Model composition without UI

**What it does:** Creates a serial session with hex, decoder, and script support — but no SwiftUI. Used by `macterm direct`.

**Why it's interesting:** It mirrors `SessionContainerView.onAppear` but purely in code. Comparing the two shows you what SwiftUI does vs. what's plain Swift.

**Test file:** `MacTermCLITests/HeadlessSessionTests.swift`

---

## Part 4: The App Entry Point

#### `MacTermApp.swift` — Where everything starts

**What it does:** The `@main` app entry point. Sets up the window, menus, and keyboard shortcuts.

**Concepts you'll learn:**
- `@main struct MacTermApp: App` — SwiftUI app lifecycle
- `@NSApplicationDelegateAdaptor` — bridging to AppKit for features SwiftUI doesn't cover
- `@StateObject` for app-level state (`SessionStore`, `MacroStore`)
- `.commands { ... }` for menu bar items
- `NSEvent.addLocalMonitorForEvents` — AppKit keyboard monitoring
- `NotificationCenter` for macro shortcut dispatch
- `@FocusedValue` — pass actions from the focused view to the menu bar

**Read:** `MacTermApp.body` (the scene/window setup), then `AppDelegate` (keyboard monitoring and menu building).

---

## Swift Concept Reference

| Concept | Where you'll see it | What it means |
|---------|-------------------|---------------|
| `let` vs `var` | Everywhere | Immutable vs mutable binding |
| `struct` vs `class` | Session.swift vs SessionStore.swift | Value type vs reference type |
| `enum` with raw values | `ConnectionType: String` | Enum cases map to strings/ints |
| `enum` with associated values | `WaitResult.matched(match:buffer:)` | Enum cases carry data |
| `protocol` | `ProtocolDecoderType` | Interface definition |
| `Optional<T>` / `T?` | ConnectionProfile.swift | Value that might be nil |
| `guard let ... else` | Macro.swift | Early return if nil |
| `if let` | AboutView.swift | Conditional unwrapping |
| `do/try/catch` | ConnectionProfile.swift | Error handling |
| `throws` / `throw` | ProfileStore.save() | Function that can fail |
| `Codable` | ConnectionProfile, Macro | Auto JSON serialization |
| `@Published` | SessionStore.swift | Property triggers UI updates |
| `ObservableObject` | SessionStore, HexDataStore | Observable data source |
| `@StateObject` | SessionContainerView | Create + own an observable |
| `@ObservedObject` | DecoderSettingsView | Observe without owning |
| `@State` | ConnectionSheet | Local view state |
| `@Binding` | ConnectionSheet sub-views | Two-way state connection |
| `@Environment` | `.dismiss` action | System-provided values |
| `some View` | Every view's `body` | Opaque return type |
| `async/await` | ScriptReceiveBuffer | Structured concurrency |
| `Task { }` | SessionContainerView | Launch async work |
| `[weak self]` | DecoderEngine timer | Prevent retain cycles |
| `DispatchQueue` | SessionLogger | Thread-safe operations |
| `Data` / `[UInt8]` | HexDataStore, SerialConnection | Raw byte buffers |
| `#if MACTERM_GUI` | LogPalette, ProtocolDecoder | Conditional compilation |
| `extension` | MacroAction + Codable | Add capabilities to existing types |

## SwiftUI View Modifiers Reference

| Modifier | Where | What it does |
|----------|-------|-------------|
| `.font()` | AboutView | Set text font |
| `.foregroundStyle()` | AboutView | Set text color |
| `.padding()` | AboutView | Add spacing around a view |
| `.frame()` | AboutView | Set view dimensions |
| `.onAppear {}` | SessionContainerView | Run code when view appears |
| `.sheet()` | ConnectionSheet | Present a modal |
| `.toolbar {}` | SessionContainerView | Add toolbar buttons |
| `.searchable()` | DecoderView | Add a search bar |
| `.onChange(of:)` | ConnectionSheet | React to state changes |
| `.disabled()` | DecoderSettingsView | Conditionally disable controls |

## Learning Exercises

Try these modifications to test your understanding:

### Swift fundamentals
1. **Add an enum case** — Add a `.bluetooth` case to `ConnectionType` in Session.swift. The compiler will show you every `switch` that needs updating.
2. **Add a Codable field** — Add `notes: String?` to `ConnectionProfile`. Use `decodeIfPresent` so old JSON files still load. Write a test.
3. **Add a computed property** — Add a `durationString` to `HexLine` that formats the timestamp as "HH:mm:ss.SSS". Write a test.
4. **Add a decoder** — Copy `ATCommandDecoder.swift`, rename it, change the classification logic. Register it in `DecoderStore`. Write tests.

### SwiftUI
5. **Add a view** — Create a `ByteCounterView.swift` that shows TX/RX byte counts formatted with commas (e.g., "1,234 bytes").
6. **Add a toolbar button** — Add a "Copy" button to `DecoderView` that copies all messages to the clipboard.
7. **Modify a theme** — Change the hex TX/RX colors in `LogPalette.swift` and see the change in the hex view.

### Integration
8. **Add a CLI command** — Create a `PingCommand.swift` that sends "AT\r\n" and waits for "OK". Register it in `MacTermCLI.swift`. Add a parsing test.
9. **Add an observer** — In `HexDataStore`, add a new observer that counts how many lines contain only 0x00 bytes. Wire it up in tests.

---

## Running Tests as You Learn

Tests are your safety net. After any change:

```bash
# GUI tests — covers all model + view logic
xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm \
  -destination 'platform=macOS'

# CLI tests — covers argument parsing + headless session
xcodebuild test -project MacTerm.xcodeproj -scheme MacTermCLI \
  -destination 'platform=macOS'

# Single test class (faster iteration)
xcodebuild test -project MacTerm.xcodeproj -scheme MacTerm \
  -destination 'platform=macOS' \
  -only-testing:MacTermTests/ATCommandDecoderTests

# Run from Xcode — Cmd+U runs all tests, click the diamond next to a test to run just that one
```

If a test fails, Xcode highlights the exact line and shows the expected vs actual values. Swift's type system catches most mistakes at compile time — if it builds, it's usually close to correct.
