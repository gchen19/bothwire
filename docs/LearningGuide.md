# Learning Rust + TypeScript Through Bothwire

> **Last updated:** 2026-04-11
>
> A guided tour of the Bothwire Tauri codebase for learning Rust and TypeScript/React.
> All code lives in `bothwire-ui/`.

## How to Use This Guide

1. Read each file in the order listed below — they go from simple to complex
2. Read the tests alongside the code (usually at the bottom of each `.rs` file)
3. Modify something, run the tests, see what happens
4. Use the concept tables to know what to pay attention to in each file

## Quick Commands

```bash
# Run a specific module's Rust tests
cd bothwire-ui/src-tauri && cargo test settings
cd bothwire-ui/src-tauri && cargo test hex_store
cd bothwire-ui/src-tauri && cargo test decoders::at

# Run all Rust tests (skip slow PTY tests)
cargo test --lib -- --skip pty --skip shell --skip ssh

# Run TypeScript tests
cd bothwire-ui && npm run test

# Run a specific TS test file
npx vitest run src/__tests__/StatusBar.test.tsx

# Build and launch the app (hot-reload)
cd bothwire-ui && npx tauri dev

# Build the Rust CLI
cd bothwire-ui/src-tauri && cargo build --bin bothwire
./target/debug/bothwire --help
```

---

## Part 1: Rust Backend

All Rust source is in `bothwire-ui/src-tauri/src/`.

### Level 1: Data Models (start here)

#### `settings.rs` — Simplest module (~100 lines of logic)

**What it does:** Saves/loads user preferences to a JSON file.

**Concepts you'll learn:**
- Structs with `#[derive(Serialize, Deserialize, Clone, Debug)]`
- `#[serde(default)]` for graceful handling of missing JSON fields
- `impl Default` for providing default values
- File I/O with `std::fs::read_to_string` / `std::fs::write`
- `Result` return types and `.map_err()` for error conversion
- Unit tests with `#[cfg(test)]` and `#[test]`

**Read:** The struct definition, `load()`, `save()`, then the tests at the bottom.

```bash
cargo test settings
```

#### `profiles.rs` — Same patterns + collections

**What it does:** Manages saved serial port configurations.

**New concepts:**
- `Vec<T>` operations (push, retain, iter, find, sort_by)
- `Option<T>` handling (`if let Some(x)`, `.map()`, `.unwrap_or()`)
- Closures in `.sort_by()` and `.find()`
- `chrono` crate for timestamps
- Case-insensitive string comparison (`.to_lowercase()`)

**Read:** `add()`, `list()` (sorting logic), `get_by_name()`.

```bash
cargo test profiles
```

#### `macros.rs` — String processing + callbacks

**What it does:** Defines macros (command sequences with delays) and runs them.

**New concepts:**
- String escape processing (`\r`, `\n`, `\t`, `\xHH` → bytes)
- `impl Fn(&[u8]) -> Result<(), String>` — functions as parameters
- `std::thread::sleep` for delays
- Hex string parsing (`u8::from_str_radix`)
- `PathBuf` for cross-platform file paths

**Read:** `process_escapes()` (interesting string parsing), `run()` (callback pattern).

```bash
cargo test macros
```

---

### Level 2: Data Processing

#### `hex_store.rs` — Byte formatting + ring buffer

**What it does:** Accumulates serial data and formats it as hex+ASCII lines.

**New concepts:**
- Byte slicing (`&[u8]` / `Vec<u8>`)
- `chunks()` iterator for splitting data into 16-byte lines
- Ring buffer pattern (evict oldest when at capacity)
- Formatting bytes as hex (`format!("{:02X}", byte)`)
- ASCII printability check (`b.is_ascii_graphic() || b == b' '`)

**Read:** `append_rx()` (line splitting), `format_hex_line()`, the ring buffer eviction in `append_line()`.

```bash
cargo test hex_store
```

#### `logger.rs` — File handles + buffering

**What it does:** Logs serial data to a file, either raw or with timestamps.

**New concepts:**
- `std::fs::File` and `FileHandle` for persistent file I/O
- Write buffering (accumulate until newline, then flush)
- The `Write` trait (`file.write_all()`, `file.flush()`)
- Safety flush pattern (flush at 16KB even without newline)
- `match` on enums for behavior branching

**Read:** `log()` → `write_log()` (how raw vs timestamped diverge), the 16KB safety flush.

```bash
cargo test logger
```

---

### Level 3: Concurrency + I/O

#### `serial.rs` — The core. Threads, Arc, Mutex.

**What it does:** Opens serial ports, reads/writes data, controls modem signals.

**New concepts:**
- `serialport` crate — `serialport::new()`, `.open()`
- `Arc<Mutex<T>>` for sharing data between threads
- `AtomicBool` / `AtomicU64` for lock-free shared state
- `std::thread::spawn` with `move` closures
- `Ordering::Relaxed` / `Ordering::SeqCst` for atomic operations
- `Box<dyn SerialPort + Send>` — trait objects for type erasure
- Callback pattern: `on_data: impl Fn(&[u8]) + Send + 'static`

**Read:** `open()` (how config maps to serialport API), `start_reader()` (the background thread), `write()` (mutex locking).

**This is the most important Rust file in the project.** Take your time with it.

```bash
cargo test serial -- --skip pty
```

---

### Level 4: Traits + Polymorphism

#### `decoders/at.rs` — Byte-level parsing

**What it does:** Detects AT commands, OK/ERROR responses, and URCs in serial data.

**New concepts:**
- Line buffering (accumulate bytes until CR/LF)
- `starts_with()` / `contains()` for classification
- Building `Vec<DecodedMessage>` from parsed data
- The `ProtocolDecoder` trait implementation

**Read:** `process()` (the main parsing loop), the classification logic.

```bash
cargo test decoders::at
```

#### `decoders/mod.rs` — Traits + dynamic dispatch

**What it does:** Defines the `ProtocolDecoder` trait and `DecoderEngine` that routes data to multiple decoders.

**New concepts:**
- `pub trait ProtocolDecoder: Send` — defining interfaces
- `Box<dyn ProtocolDecoder>` — trait objects (like interfaces in other languages)
- `Vec<(Box<dyn ProtocolDecoder>, bool)>` — heterogeneous collections
- The engine pattern: iterate decoders, collect results

**Read:** The trait definition, `DecoderEngine::new()` (how decoders are registered), `process()` (routing).

```bash
cargo test decoders
```

---

### Level 5: Networking + Protocol

#### `script_server.rs` — Unix sockets + JSON protocol

**What it does:** Runs a socket server that accepts Python script commands.

**New concepts:**
- `std::os::unix::net::UnixListener` — Unix domain sockets
- Non-blocking accept with poll loop
- Newline-delimited JSON protocol
- `serde_json::Value` for dynamic JSON
- `regex::Regex` for pattern matching
- `ReceiveBuffer` with `wait_for()` — polling with timeout
- Thread coordination with `Arc<AtomicBool>` for shutdown

**This is the most complex module.** Read it after you're comfortable with concurrency.

```bash
cargo test script_server
```

---

### Level 6: Enums + Composition

#### `session.rs` — Enums with data

**What it does:** Wraps serial and PTY sessions in a unified type.

**New concepts:**
- `enum SessionBackend { Serial(SerialSession), Pty(PtySession) }` — Rust's most powerful feature
- `match` for exhaustive handling of variants
- Delegation pattern (methods on SessionEntry delegate to backend)
- `HashMap<String, SessionEntry>` for multi-session management

**Read:** `SessionBackend` enum, `write()` (how it delegates), `shutdown()`.

```bash
cargo test session -- --skip pty
```

---

### Level 7: Integration

#### `lib.rs` — How it all wires together

**What it does:** Defines Tauri commands that connect the frontend to all backend modules.

**New concepts:**
- `#[tauri::command]` — Tauri's command system
- `State<AppState>` — dependency injection via Tauri
- `AppHandle` + `Emitter` — pushing events to the frontend
- How all modules are composed into one `AppState` struct
- The reader callback chain (serial → hex store → decoder → logger → receive buffer → frontend event)

**Read:** `AppState` struct, `connect()` (the wiring), any command function.

#### `bin/bothwire.rs` — Standalone CLI binary

**What it does:** A complete CLI that reuses all backend modules.

**New concepts:**
- `clap` derive API for argument parsing
- `#[derive(Parser)]`, `#[derive(Subcommand)]`, `#[derive(Args)]`
- Raw terminal mode via `crossterm`
- Signal handling with `ctrlc`
- How a binary crate uses a library crate (`app_lib::serial::*`)

```bash
cargo build --bin bothwire
./target/debug/bothwire --help
```

---

### Level 8: Protocol Implementation

#### `transfer/xmodem.rs` — Classic protocol in Rust

**What it does:** XMODEM file transfer with checksum and CRC modes.

**New concepts:**
- Protocol state machines
- Closure-based I/O abstraction (`send_fn`, `recv_fn`, `progress_fn`)
- Block construction with padding
- CRC computation
- Error handling in protocol code (retries, timeouts)
- Loopback testing pattern (connect sender to receiver via channels)

```bash
cargo test transfer::xmodem
```

---

## Part 2: TypeScript / React Frontend

All TypeScript source is in `bothwire-ui/src/`.

### Level 1: Simple Components

#### `components/StatusBar.tsx`

**Concepts:** Props interface, conditional rendering, CSS classes.

```tsx
// Key pattern: props-driven component
interface StatusBarProps {
  connected: boolean;
  txBytes: number;
  rxBytes: number;
}
```

#### `components/Sidebar.tsx`

**Concepts:** List rendering with `.map()`, click handlers, conditional CSS.

```tsx
// Key pattern: rendering a list
{sessions.map(s => (
  <div key={s.id} onClick={() => onSelect(s.id)}>
    {s.portName}
  </div>
))}
```

---

### Level 2: Tauri Integration

#### `components/HexView.tsx`

**Concepts:** `invoke()` for calling Rust, `useEffect` for polling, `useState` for state.

```tsx
// Key pattern: polling Rust backend
useEffect(() => {
  const interval = setInterval(async () => {
    const data = await invoke("hex_dump");
    setEntries(data.entries);
  }, 200);
  return () => clearInterval(interval);
}, []);
```

---

### Level 3: Forms + State

#### `components/ConnectionDialog.tsx`

**Concepts:** Tabs, controlled inputs, form validation, conditional field rendering.

```tsx
// Key pattern: tab-based UI
const [activeTab, setActiveTab] = useState<"serial" | "ssh" | "shell">("serial");

// Key pattern: controlled input
<select value={baudRate} onChange={e => setBaudRate(Number(e.target.value))}>
```

---

### Level 4: Complex State Management

#### `components/DecoderPane.tsx`

**Concepts:** Expandable rows, search filtering, multiple data sources.

#### `components/MacroEditor.tsx`

**Concepts:** CRUD operations, dynamic lists, reordering items.

---

### Level 5: The Orchestrator

#### `App.tsx`

**Concepts:** How everything connects. The most important React file.

- `useEffect` for initialization and event listeners
- `useCallback` for memoized handlers
- `useRef` for terminal and local echo
- Tauri `listen()` for backend → frontend events
- Layout composition with conditional panel rendering

---

## Rust Concept Reference

| Concept | Where you'll see it | What it means |
|---------|-------------------|---------------|
| `let` vs `let mut` | Everywhere | Immutable vs mutable binding |
| `&` vs `&mut` | serial.rs | Borrow vs mutable borrow |
| `String` vs `&str` | macros.rs | Owned vs borrowed string |
| `Vec<T>` | hex_store.rs | Growable array |
| `Option<T>` | profiles.rs | Value that might be absent (like null) |
| `Result<T, E>` | serial.rs | Operation that might fail |
| `match` | decoders/at.rs | Pattern matching (exhaustive switch) |
| `impl Trait` | serial.rs callbacks | Accept any type implementing a trait |
| `Box<dyn Trait>` | decoders/mod.rs | Heap-allocated trait object |
| `Arc<T>` | serial.rs | Thread-safe reference counting |
| `Mutex<T>` | lib.rs | Mutual exclusion lock |
| `AtomicBool` | serial.rs | Lock-free shared boolean |
| `move \|\|` | serial.rs | Closure that takes ownership |
| `'static` | serial.rs callbacks | Lifetime: lives forever |
| `#[derive(...)]` | Every struct | Auto-generate trait implementations |
| `pub` vs private | lib.rs | Visibility control |
| `mod` / `use` | lib.rs | Module system |

## TypeScript/React Concept Reference

| Concept | Where | What it means |
|---------|-------|---------------|
| `useState` | App.tsx | Reactive state variable |
| `useEffect` | App.tsx | Side effect on mount/update |
| `useRef` | App.tsx | Mutable ref that survives re-renders |
| `useCallback` | App.tsx | Memoized function |
| `interface` | StatusBar.tsx | Type definition for props |
| `async/await` | App.tsx | Asynchronous operations |
| `invoke()` | HexView.tsx | Call Rust from TypeScript |
| `listen()` | App.tsx | Receive events from Rust |
| `?.` optional chain | App.tsx | Safe access on nullable |
| `map/filter` | Sidebar.tsx | Array transformation |
| `useState<T[]>` | App.tsx | Typed state with generics |
| JSX `{condition && <X/>}` | App.tsx | Conditional rendering |

## Learning Exercises

Try these modifications to test your understanding:

### Rust exercises
1. **Add a field** to `AppSettings` in settings.rs (e.g., `auto_connect: bool`). Make sure `serde(default)` handles old config files.
2. **Add a decoder** — copy `at.rs`, rename it, change the parsing logic. Register it in `mod.rs`.
3. **Add a CLI command** — add a `bothwire profiles` subcommand to `bin/bothwire.rs`.
4. **Add a test** — write a test for `hex_store.rs` that verifies ASCII display of control characters.

### TypeScript exercises
1. **Add a toolbar button** — add an "About" button that shows a dialog with version info.
2. **Add a component** — create a `ByteCounter.tsx` that just shows TX/RX as a formatted string.
3. **Add a keyboard shortcut** — listen for Ctrl+L to clear the terminal.
4. **Modify the theme** — change the status bar color in `styles.css` and see it hot-reload.

### Integration exercises
1. **Add a Tauri command** — create `get_uptime()` in Rust that returns how long the app has been running, call it from TypeScript.
2. **Add an event** — emit a `"port-disconnected"` event from Rust when serial disconnects, handle it in React to show a notification.

---

## Running Tests as You Learn

Tests are your safety net. After any change:

```bash
# Rust — fast, catches type errors + logic bugs
cargo test settings         # Just this module
cargo test                  # Everything

# TypeScript — catches rendering + integration issues
npm run test                # All tests
npx vitest run src/__tests__/StatusBar.test.tsx  # Just one

# Full app — catches wiring issues
npx tauri dev               # Does it launch?
```

If a test fails, read the error message carefully — Rust's compiler errors are famously helpful. They usually tell you exactly what's wrong and how to fix it.
