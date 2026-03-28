import Foundation
import Combine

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
class HexDataStore: ObservableObject {
    @Published var lines: [HexLine] = []
    @Published var isPaused = false

    /// Callbacks fired when new hex lines are produced. Keyed by UUID for removal.
    var linesFlushedObservers: [UUID: ([HexLine]) -> Void] = [:]

    private var rxOffset = 0
    private var txOffset = 0
    private var rxPending: [UInt8] = []
    private var txPending: [UInt8] = []
    private(set) var rxByteCount = 0
    private(set) var txByteCount = 0

    private var flushTimer: Timer?

    init() {
        // Flush partial lines every 500ms so they show up promptly
        flushTimer = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            self?.flushPending()
        }
    }

    deinit {
        flushTimer?.invalidate()
    }

    /// Append received (RX) data.
    func appendRX(_ data: Data) {
        guard !isPaused else { return }
        rxByteCount += data.count
        rxPending.append(contentsOf: data)
        drainPending(buffer: &rxPending, offset: &rxOffset, direction: .rx)
    }

    /// Append transmitted (TX) data.
    func appendTX(_ data: Data) {
        guard !isPaused else { return }
        txByteCount += data.count
        txPending.append(contentsOf: data)
        drainPending(buffer: &txPending, offset: &txOffset, direction: .tx)
    }

    /// Legacy: append without direction (treated as RX).
    func append(_ data: Data) {
        appendRX(data)
    }

    func clear() {
        lines.removeAll()
        rxOffset = 0
        txOffset = 0
        rxPending.removeAll()
        txPending.removeAll()
        rxByteCount = 0
        txByteCount = 0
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
            lines.append(contentsOf: newLines)
            for observer in linesFlushedObservers.values { observer(newLines) }
        }
    }

    func flushPending() {
        var newLines: [HexLine] = []
        if !rxPending.isEmpty {
            let line = HexLine(offset: rxOffset, bytes: rxPending, direction: .rx, timestamp: Date())
            lines.append(line)
            newLines.append(line)
            rxOffset += rxPending.count
            rxPending.removeAll()
        }
        if !txPending.isEmpty {
            let line = HexLine(offset: txOffset, bytes: txPending, direction: .tx, timestamp: Date())
            lines.append(line)
            newLines.append(line)
            txOffset += txPending.count
            txPending.removeAll()
        }
        if !newLines.isEmpty {
            for observer in linesFlushedObservers.values { observer(newLines) }
            objectWillChange.send()
        }
    }
}
