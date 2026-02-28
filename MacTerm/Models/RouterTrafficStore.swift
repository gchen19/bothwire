import Foundation
import SwiftUI

enum RouterDirection {
    case aToB, bToA
}

enum TrafficDisplayMode {
    case hex, ascii, rawHex
}

struct TrafficEntry: Identifiable {
    let id = UUID()
    let timestamp: Date
    let direction: RouterDirection
    let data: Data

    var hexString: String {
        data.map { String(format: "%02X", $0) }.joined(separator: " ")
    }

    var asciiString: String {
        data.map { byte in
            (0x20...0x7E).contains(byte) ? String(UnicodeScalar(byte)) : "."
        }.joined()
    }

    var hexParts: [HexBytePart] {
        data.map { byte in
            let hex = String(format: "%02X ", byte)
            let color: Color
            if (0x20...0x7E).contains(byte) {
                color = .cyan
            } else if byte < 0x20 || byte == 0x7F {
                color = .red
            } else {
                color = .yellow
            }
            return HexBytePart(text: hex, color: color)
        }
    }

    var directionLabel: String {
        switch direction {
        case .aToB: return "A\u{2192}B"
        case .bToA: return "B\u{2192}A"
        }
    }

    var directionColor: Color {
        switch direction {
        case .aToB: return .blue
        case .bToA: return .green
        }
    }

    var timestampString: String {
        Self.timestampFormatter.string(from: timestamp)
    }

    private static let timestampFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()
}

/// Accumulates traffic entries for the router sniffer view.
/// Uses a ring buffer with batched flushing at ~30fps.
class RouterTrafficStore: ObservableObject {
    @Published var entries: [TrafficEntry] = []
    @Published var isPaused = false

    /// Optional callback fired when entries are flushed to the published array. Used by companion logger.
    var onEntriesFlushed: (([TrafficEntry]) -> Void)?

    let maxEntries: Int
    private(set) var evictedCount = 0
    private(set) var bytesAtoB = 0
    private(set) var bytesBtoA = 0

    private var pendingEntries: [TrafficEntry] = []
    private var coalesceBuffer: Data = Data()
    private var coalesceDirection: RouterDirection?
    private var coalesceTimestamp: Date?
    private let coalesceWindow: TimeInterval = 0.01  // 10ms

    private var flushTimer: Timer?

    init(maxEntries: Int = 100_000) {
        self.maxEntries = maxEntries
        flushTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
            self?.flush()
        }
    }

    deinit {
        flushTimer?.invalidate()
    }

    func append(data: Data, direction: RouterDirection) {
        guard !isPaused else { return }

        switch direction {
        case .aToB: bytesAtoB += data.count
        case .bToA: bytesBtoA += data.count
        }

        let now = Date()

        // Coalesce same-direction data within the time window
        if direction == coalesceDirection,
           let ts = coalesceTimestamp,
           now.timeIntervalSince(ts) < coalesceWindow {
            coalesceBuffer.append(data)
            return
        }

        // Flush any previous coalesced data
        flushCoalesceBuffer()

        // Start new coalesce group
        coalesceBuffer = data
        coalesceDirection = direction
        coalesceTimestamp = now
    }

    func clear() {
        entries.removeAll()
        pendingEntries.removeAll()
        coalesceBuffer = Data()
        coalesceDirection = nil
        coalesceTimestamp = nil
        evictedCount = 0
        bytesAtoB = 0
        bytesBtoA = 0
    }

    var totalBytes: Int {
        bytesAtoB + bytesBtoA
    }

    // MARK: - Internal

    func flush() {
        flushCoalesceBuffer()

        guard !pendingEntries.isEmpty else { return }

        let batch = pendingEntries
        pendingEntries.removeAll()

        onEntriesFlushed?(batch)

        entries.append(contentsOf: batch)

        // Ring buffer eviction
        if entries.count > maxEntries {
            let overflow = entries.count - maxEntries
            entries.removeFirst(overflow)
            evictedCount += overflow
        }
    }

    private func flushCoalesceBuffer() {
        guard !coalesceBuffer.isEmpty, let direction = coalesceDirection else { return }
        let entry = TrafficEntry(
            timestamp: coalesceTimestamp ?? Date(),
            direction: direction,
            data: coalesceBuffer
        )
        pendingEntries.append(entry)
        coalesceBuffer = Data()
        coalesceDirection = nil
        coalesceTimestamp = nil
    }
}
