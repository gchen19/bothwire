# Display Latency Optimization Plan

Reduce display lag and ensure zero data loss when hex view, decoder view, terminal, and session logging are all active — especially at extreme throughput (USB-serial at 2+ Mbps, Ethernet-over-USB).

## Problem Statement

All data processing currently happens on the **main thread**, synchronously, inside the `onDataReceived` callback:

```
SerialConnection read thread (4096-byte chunks)
    → DispatchQueue.main.async
        → DecoderEngine.processData()        ← CPU work on main thread
        → TerminalView.feed()                ← UI update on main thread
        → SessionLogger.log()                ← synchronous file I/O on main thread
        → HexDataStore.appendRX()            ← array ops on main thread
        → CompanionLogger (decoder/hex/HTML)  ← more file I/O on main thread
        → dataObservers (scripting)           ← callback on main thread
```

At 115200 baud (~11.5 KB/s), this works fine. At 2 Mbps (~250 KB/s) it starts lagging. At Ethernet-over-USB speeds (10+ MB/s), the main thread is overwhelmed: UI freezes, events queue up, and the app becomes unresponsive.

## Root Causes

### 1. Synchronous file I/O on main thread
`SessionLogger.log()` and all `CompanionLogger` writes call `FileHandle.write()` directly on the main thread. Disk I/O is unpredictable (especially on HFS+ or when the system is under memory pressure), and each write blocks the main RunLoop.

### 2. Per-chunk SwiftUI state mutations
Every 4096-byte read chunk triggers:
- `HexDataStore.lines.append()` — `@Published`, fires `objectWillChange`
- `DecoderEngine.messages.append()` — `@Published`, fires `objectWillChange`
- `SerialConnection.bytesReceived += N` — `@Published`, fires `objectWillChange`

Each `objectWillChange` schedules a SwiftUI view diff. When chunks arrive faster than the display refresh rate (~60 Hz), the RunLoop becomes saturated with redundant view updates.

### 3. Unbounded array growth in hot path
`HexDataStore.lines` grows without limit. At 10 MB/s that's ~625,000 hex lines per second. `Array.append` amortizes to O(1) but eventually triggers multi-megabyte reallocation and copy. `DecoderEngine` caps at 10,000 messages but uses `removeFirst(excess)` which is O(n) on a contiguous array.

### 4. No back-pressure from display to data pipeline
The read thread never slows down; there's no mechanism for the UI layer to signal "I'm behind, skip display updates." Data keeps queueing on the main thread via `DispatchQueue.main.async`, building up an ever-growing backlog of closures.

### 5. Computed properties rerun on every view update
`DecoderView.filteredMessages` re-filters the entire 10,000-message array on every `@Published` change. Same for hex view filtering by direction.

---

## Optimization Plan

### Phase A: Move file I/O off the main thread

**Impact: High | Effort: Low | Risk: Low**

Create a dedicated serial `DispatchQueue` for all log writes:

```swift
class SessionLogger {
    private static let writeQueue = DispatchQueue(label: "com.macterm.logger", qos: .utility)

    func log(_ data: Data) {
        let dataCopy = data  // Data is value type, cheap CoW
        Self.writeQueue.async { [weak self] in
            self?.writeToFile(dataCopy)
        }
    }
}
```

Apply the same pattern to all `CompanionLogger` instances. The write queue serializes all file writes, keeps them ordered, and frees the main thread immediately.

**For SessionLogger timestamped mode**: the `lineBuffer` accumulation must also move to the write queue, since it's stateful. Move the entire `lineBuffer` + newline scanning logic into the async block.

**Guarantee**: log data is never lost — it's captured by value before dispatch and the serial queue preserves ordering. Even if the app is terminated, `FileHandle` writes are durable once the kernel receives them.

### Phase B: Batch and throttle SwiftUI updates

**Impact: High | Effort: Medium | Risk: Low**

Replace per-chunk `@Published` mutations with timer-coalesced batch updates, similar to the existing `RouterTrafficStore` pattern (30 FPS flush).

#### B1: HexDataStore batching

```swift
class HexDataStore {
    // Internal accumulator (not @Published)
    private var pendingLines: [HexLine] = []
    private var displayTimer: Timer?

    private static let displayInterval: TimeInterval = 1.0 / 30.0  // 30 FPS

    init() {
        displayTimer = Timer.scheduledTimer(withTimeInterval: Self.displayInterval, repeats: true) { [weak self] in
            self?.flushToDisplay()
        }
    }

    func appendRX(_ data: Data) {
        // Accumulate into pendingLines (no @Published mutation)
        // Notify file-logging observers immediately (they don't need throttling)
    }

    private func flushToDisplay() {
        guard !pendingLines.isEmpty else { return }
        let batch = pendingLines
        pendingLines.removeAll(keepingCapacity: true)
        lines.append(contentsOf: batch)  // Single @Published mutation per frame
    }
}
```

This limits `objectWillChange` to at most 30 times/second regardless of data rate.

#### B2: DecoderEngine batching

Same pattern: accumulate decoded messages in a private buffer, flush to `@Published messages` at 30 FPS.

#### B3: Byte counter batching

`SerialConnection.bytesReceived` currently fires `objectWillChange` on every chunk. Instead, accumulate in a non-published `var _bytesReceived` and copy to `@Published bytesReceived` on a 500ms timer (status bar doesn't need real-time updates).

### Phase C: Cap hex view lines (ring buffer)

**Impact: High at extreme throughput | Effort: Medium | Risk: Low**

Replace the unbounded `lines: [HexLine]` array with a ring buffer:

```swift
class HexDataStore {
    static let maxDisplayLines = 50_000  // ~800 KB of hex data

    private func flushToDisplay() {
        lines.append(contentsOf: batch)
        if lines.count > Self.maxDisplayLines {
            let excess = lines.count - Self.maxDisplayLines
            lines.removeFirst(excess)
        }
    }
}
```

At 10 MB/s, 50,000 lines represents ~13 seconds of data. Users scrolled far back will see lines disappear, which is acceptable — the log files have everything.

**Alternative**: use a `Deque` (from swift-collections) for O(1) `removeFirst`. Or maintain a simple circular buffer with a read offset.

### Phase D: Graceful degradation under load

**Impact: Critical for extreme baud rates | Effort: Medium | Risk: Low**

Add a load-shedding mechanism that prioritizes **recording** over **display**:

#### D1: Display skip counter

```swift
class HexDataStore {
    private var pendingBytes = 0
    static let displaySkipThreshold = 1_000_000  // 1 MB pending

    func appendRX(_ data: Data) {
        // ALWAYS notify log observers (never skip recording)
        for observer in linesFlushedObservers.values { observer(newLines) }

        pendingBytes += data.count
        if pendingBytes > Self.displaySkipThreshold {
            // Skip display accumulation; data is still logged
            skippedBytes += data.count
            return
        }
        // Normal display accumulation...
    }
}
```

When the display backlog exceeds a threshold, hex lines are **still logged to files** but **not added to the display array**. A UI indicator shows "Display paused — logging continues" with the number of skipped bytes.

#### D2: Decoder engine load shedding

```swift
class DecoderEngine {
    private var pendingMessageCount = 0
    static let decoderSkipThreshold = 5_000  // messages per flush cycle

    func processData(_ data: Data, direction: DataDirection) -> Data {
        // ALWAYS call observers (companion loggers)
        // Skip messages array accumulation if over threshold
        if pendingMessageCount > Self.decoderSkipThreshold {
            // Notify observers for logging, but don't add to display
            return data  // Return un-colorized to reduce CPU
        }
        // Normal processing...
    }
}
```

#### D3: Terminal view throttling

At extreme data rates, `TerminalView.feed()` itself becomes a bottleneck (VT100 parsing is CPU-intensive). Add a feed coalescing buffer:

```swift
class TerminalFeedBuffer {
    private var pending = Data()
    private var feedTimer: Timer?
    private static let maxFeedRate: TimeInterval = 1.0 / 60.0  // 60 FPS

    func enqueue(_ data: Data) {
        pending.append(data)
    }

    private func flush() {
        guard !pending.isEmpty else { return }
        // Feed at most N bytes per frame to keep UI responsive
        let chunk = pending.prefix(65536)  // 64 KB max per frame
        terminalView?.feed(byteArray: ArraySlice([UInt8](chunk)))
        pending.removeFirst(chunk.count)
    }
}
```

This caps terminal rendering at 64 KB/frame (3.84 MB/s at 60 FPS). Excess data accumulates and drains when the data rate drops. If the buffer grows too large (>10 MB), switch to tail mode — discard old data and only show the latest.

### Phase E: Replace O(n) operations with efficient data structures

**Impact: Medium | Effort: Low | Risk: Low**

#### E1: DecoderEngine message trimming

Replace `removeFirst(excess)` (O(n) copy) with a `Deque` or circular index:

```swift
// Before: O(n) — copies entire array
messages.removeFirst(excess)

// After: O(1) amortized with Deque
import DequeModule
var messages: Deque<DecodedMessage> = []
// Deque.removeFirst() is O(1)
```

#### E2: HexDataStore.drainPending

Replace `buffer.removeFirst(16)` (O(n)) with index tracking:

```swift
// Before: shifts entire array on each 16-byte line
buffer.removeFirst(16)

// After: track consumed offset, compact periodically
var consumed = 0
while buffer.count - consumed >= 16 {
    let lineBytes = Array(buffer[consumed..<consumed+16])
    consumed += 16
}
buffer.removeFirst(consumed)  // Single shift at end
```

### Phase F: Decouple observer callbacks from display path

**Impact: Medium | Effort: Low | Risk: Low**

Currently, `linesFlushedObservers` and `messagesDecodedObservers` are called inline during data processing. Companion loggers (file I/O) should be dispatched to the write queue, not called synchronously:

```swift
// Before: synchronous call on main thread
for observer in linesFlushedObservers.values { observer([line]) }

// After: observers declare their dispatch preference
struct ObserverEntry {
    let queue: DispatchQueue?  // nil = call inline
    let callback: ([HexLine]) -> Void
}

// Companion loggers register with queue: .logWriteQueue
// UI observers register with queue: nil (inline, already on main)
```

This prevents companion log file I/O from blocking the display pipeline.

### Phase G: Data pipeline architecture for extreme throughput (10+ MB/s)

**Impact: Critical for Ethernet-over-USB | Effort: High | Risk: Medium**

For truly extreme throughput (Ethernet-over-USB, USB 3.0 bulk transfer), the current architecture of dispatching every chunk to the main thread won't scale. Redesign the pipeline:

```
Read Thread (background)
    ├→ Log Writer Queue (background, serial)
    │   ├→ SessionLogger.log()
    │   ├→ CompanionLogger (hex/decoder/HTML)
    │   └→ Never blocks, never drops
    │
    ├→ Processing Queue (background, serial)
    │   ├→ DecoderEngine.processData()
    │   ├→ HexDataStore line construction
    │   └→ ScriptReceiveBuffer.feed()
    │
    └→ Main Thread (display only, throttled)
        ├→ TerminalView.feed() — coalesced, capped per frame
        ├→ HexDataStore.lines — batch update at 30 FPS
        └→ DecoderEngine.messages — batch update at 30 FPS
```

Key changes:
1. **Read thread dispatches to two queues** instead of one: log writer (guaranteed delivery) and processing (can shed load)
2. **Processing queue** does decoder/hex work off the main thread; results are batched to main thread at display refresh rate
3. **Main thread only does view updates** — no computation, no I/O
4. **SerialConnection read buffer** increases from 4096 to 65536 bytes to reduce dispatch overhead at high data rates

#### Thread safety considerations

- `DecoderEngine` decoders would need to be thread-safe or pinned to the processing queue
- `HexDataStore` line construction (offset tracking, pending buffers) moves to processing queue; `@Published lines` stays on main thread
- `SessionLogger` is already isolated once moved to write queue (Phase A)
- `ScriptReceiveBuffer` uses locks internally — safe for background dispatch

### Phase H: UI indicators for degraded mode

**Impact: UX polish | Effort: Low | Risk: None**

When the system sheds load, clearly communicate this to the user:

1. **Status bar indicator**: "Display throttled — logging OK" with a yellow dot
2. **Hex view banner**: "Showing latest 50,000 lines of N total (log file has all data)"
3. **Decoder view banner**: "Decoder display paused at high data rate — log file recording continues"
4. **Byte rate display**: Show current throughput (e.g., "2.4 MB/s") in the status bar so users understand why throttling is active
5. **Resume indicator**: When data rate drops below threshold, automatically resume full display and show "Display resumed"

---

## Priority & Sequencing

| Phase | Impact | Effort | Dependencies | Priority |
|-------|--------|--------|-------------|----------|
| A: File I/O off main thread | High | Low | None | **P0 — Do first** |
| B: Batch SwiftUI updates | High | Medium | None | **P0 — Do first** |
| C: Ring buffer cap | High | Medium | B | P1 |
| D: Graceful degradation | Critical | Medium | A, B | **P1** |
| E: Efficient data structures | Medium | Low | None | P1 |
| F: Observer dispatch queues | Medium | Low | A | P2 |
| G: Full pipeline redesign | Critical | High | A, B, C, D | P2 (only if D is insufficient) |
| H: UI indicators | UX | Low | D | P2 |

**Recommended approach**: Implement A + B first — these two changes alone should handle up to ~1 MB/s comfortably. Then add C + D + E for the 1–10 MB/s range. Phase G is only needed if targeting sustained 10+ MB/s (Ethernet-over-USB class devices).

## Recording Guarantee

**The #1 invariant**: log files never miss data, regardless of display state.

This is ensured by:
1. Log writes happen on a dedicated serial queue (Phase A) — they don't compete with display
2. Load shedding (Phase D) only affects display arrays, never observer callbacks to loggers
3. `FileHandle.write()` on a serial queue guarantees ordering and completeness
4. The write queue drains independently of the main RunLoop — even if the UI is frozen, logs keep writing
5. On app termination, flush the write queue synchronously in `applicationWillTerminate` to capture final bytes

## Testing Strategy

### Synthetic load test (no hardware needed)
Create a PTY-based test that feeds data at controlled rates:
```swift
func testHighThroughput() {
    let pty = openpty(...)
    // Write 10 MB at full speed to the PTY master
    // Verify: logger captured all 10 MB
    // Verify: hex store has <= maxDisplayLines
    // Verify: UI didn't crash or deadlock
}
```

### Metrics to track
- **Main thread frame time**: should stay under 16ms (60 FPS) even at 2 MB/s
- **Log completeness**: `wc -c logfile` == total bytes received
- **Memory**: should plateau (ring buffers), not grow linearly
- **Time-to-interactive**: after a 10-second burst at 10 MB/s, how quickly does the UI respond to clicks?

### Baud rate test matrix

| Rate | Bytes/sec | Expected behavior |
|------|-----------|-------------------|
| 115200 | ~11.5 KB/s | Full display, no throttling |
| 921600 | ~92 KB/s | Full display, batched updates |
| 2 Mbps | ~250 KB/s | Batched, may start ring buffer eviction |
| 5 Mbps | ~625 KB/s | Display throttling likely active |
| 12 Mbps (USB FS) | ~1.5 MB/s | Display in reduced mode, logs OK |
| 480 Mbps (USB HS) | ~60 MB/s theoretical | Display paused, log-only mode, Phase G required |
