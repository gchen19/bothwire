import Foundation
#if canImport(Combine)
import Combine
#endif

// MARK: - Hex Direction

enum HexDirection {
    case tx, rx
}

// MARK: - Hex Line

struct HexLine: Identifiable {
    let id = UUID()
    let offset: Int
    let bytes: [UInt8]
    let direction: HexDirection
    let timestamp: Date

    var offsetString: String {
        String(format: "%08X", offset)
    }

    var hexString: String {
        var parts: [String] = []
        for i in 0..<16 {
            if i < bytes.count {
                parts.append(String(format: "%02X", bytes[i]))
            } else {
                parts.append("  ")
            }
            if i == 7 { parts.append("") }
        }
        return parts.joined(separator: " ")
    }

    var asciiString: String {
        "|" + bytes.map { byte in
            (0x20...0x7E).contains(byte) ? String(UnicodeScalar(byte)) : "."
        }.joined() + String(repeating: " ", count: max(0, 16 - bytes.count)) + "|"
    }

    var fullString: String {
        let dir = direction == .tx ? "TX" : "RX"
        return "\(dir) \(offsetString)  \(hexString)  \(asciiString)"
    }
}

// MARK: - Hex Data Store

/// Accumulates received/sent bytes and produces hex dump lines.
///
/// Performance: lines are accumulated into a staging buffer and only
/// published to `@Published var lines` at display rate (~15fps) to
/// avoid overwhelming SwiftUI diffs during high-throughput streams.
/// A ring buffer caps total lines to prevent unbounded memory growth.
class HexDataStore: ObservableObject {
    @Published var lines: [HexLine] = []
    @Published var isPaused = false

    /// Maximum number of lines retained in the view. Oldest lines are evicted.
    var maxLines = 50_000

    /// ID of the most recently appended line (for cheap auto-scroll).
    private(set) var lastLineID: UUID?

    /// Callbacks fired when new hex lines are produced. Keyed by UUID for removal.
    var linesFlushedObservers: [UUID: ([HexLine]) -> Void] = [:]

    /// Lightweight callbacks fired with raw bytes before HexLine creation.
    /// Used by NSTextView-based hex view to bypass HexLine allocation overhead.
    var rawDataObservers: [UUID: (Data, HexDirection) -> Void] = [:]

    private var rxOffset = 0
    private var txOffset = 0
    private var rxPending: [UInt8] = []
    private var txPending: [UInt8] = []
    private(set) var rxByteCount = 0
    private(set) var txByteCount = 0

    /// Staging buffer: lines accumulate here and are flushed to `lines` by the display timer.
    private var stagedLines: [HexLine] = []
    private var displayTimer: DispatchSourceTimer?
    private var flushTimer: DispatchSourceTimer?

    init() {
        // Flush partial hex lines every 500ms so they show up promptly
        let flush = DispatchSource.makeTimerSource(queue: .main)
        flush.schedule(deadline: .now(), repeating: .milliseconds(500))
        flush.setEventHandler { [weak self] in
            self?.flushPending()
        }
        flush.resume()
        flushTimer = flush

        // Publish staged lines to SwiftUI at ~15fps
        let display = DispatchSource.makeTimerSource(queue: .main)
        display.schedule(deadline: .now(), repeating: .milliseconds(66))
        display.setEventHandler { [weak self] in
            self?.publishStaged()
        }
        display.resume()
        displayTimer = display
    }

    /// Initializer for testing (no timers).
    init(skipTimers: Bool) {
        // No timers — call flushPending()/publishStaged() manually in tests
    }

    deinit {
        flushTimer?.cancel()
        displayTimer?.cancel()
    }

    /// Append received (RX) data.
    func appendRX(_ data: Data) {
        guard !isPaused else { return }
        rxByteCount += data.count
        for observer in rawDataObservers.values { observer(data, .rx) }
        rxPending.append(contentsOf: data)
        drainPending(buffer: &rxPending, offset: &rxOffset, direction: .rx)
    }

    /// Append transmitted (TX) data.
    func appendTX(_ data: Data) {
        guard !isPaused else { return }
        txByteCount += data.count
        for observer in rawDataObservers.values { observer(data, .tx) }
        txPending.append(contentsOf: data)
        drainPending(buffer: &txPending, offset: &txOffset, direction: .tx)
    }

    /// Legacy: append without direction (treated as RX).
    func append(_ data: Data) {
        appendRX(data)
    }

    func clear() {
        lines.removeAll()
        stagedLines.removeAll()
        rxOffset = 0
        txOffset = 0
        rxPending.removeAll()
        txPending.removeAll()
        rxByteCount = 0
        txByteCount = 0
        lastLineID = nil
    }

    var totalByteCount: Int {
        rxByteCount + txByteCount
    }

    // MARK: - Internal (visible for testing)

    func drainPending(buffer: inout [UInt8], offset: inout Int, direction: HexDirection) {
        var newLines: [HexLine] = []
        while buffer.count >= 16 {
            let lineBytes = Array(buffer.prefix(16))
            let line = HexLine(offset: offset, bytes: lineBytes, direction: direction, timestamp: Date())
            newLines.append(line)
            offset += 16
            buffer.removeFirst(16)
        }
        if !newLines.isEmpty {
            lastLineID = newLines.last!.id
            stagedLines.append(contentsOf: newLines)
            for observer in linesFlushedObservers.values { observer(newLines) }
        }
    }

    func flushPending() {
        var newLines: [HexLine] = []
        if !rxPending.isEmpty {
            let line = HexLine(offset: rxOffset, bytes: rxPending, direction: .rx, timestamp: Date())
            newLines.append(line)
            rxOffset += rxPending.count
            rxPending.removeAll()
        }
        if !txPending.isEmpty {
            let line = HexLine(offset: txOffset, bytes: txPending, direction: .tx, timestamp: Date())
            newLines.append(line)
            txOffset += txPending.count
            txPending.removeAll()
        }
        if !newLines.isEmpty {
            lastLineID = newLines.last!.id
            stagedLines.append(contentsOf: newLines)
            for observer in linesFlushedObservers.values { observer(newLines) }
        }
    }

    /// When false, staged lines are not published to `@Published lines`,
    /// avoiding SwiftUI diffs while the hex view is hidden.
    var isViewVisible = false

    /// Move staged lines into the published `lines` array (called by display timer).
    func publishStaged() {
        guard !stagedLines.isEmpty else { return }
        if isViewVisible {
            lines.append(contentsOf: stagedLines)
            // Ring buffer eviction
            if lines.count > maxLines {
                let excess = lines.count - maxLines
                lines.removeFirst(excess)
            }
        }
        // When hidden, staged lines are discarded (observers already received them).
        stagedLines.removeAll()
    }
}
