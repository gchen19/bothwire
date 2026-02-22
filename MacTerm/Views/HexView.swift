import SwiftUI

/// Displays binary data in a hex dump format (offset | hex bytes | ASCII).
///
/// Similar to `hexdump -C` or TeraTerm's hex display mode.
struct HexView: View {
    @ObservedObject var store: HexDataStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(store.lines.enumerated()), id: \.offset) { index, line in
                        HexLineView(line: line)
                            .id(index)
                    }
                }
                .padding(8)
            }
            .onChange(of: store.lines.count) { _, _ in
                if autoScroll, let last = store.lines.indices.last {
                    proxy.scrollTo(last, anchor: .bottom)
                }
            }
        }
        .font(.system(size: max(appearance.fontSize - 2, 8), design: .monospaced))
        .background(appearance.backgroundColor)
        .foregroundStyle(appearance.defaultTextColor)
        .overlay(alignment: .topTrailing) {
            Toggle("Auto-scroll", isOn: $autoScroll)
                .toggleStyle(.switch)
                .controlSize(.small)
                .padding(8)
                .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 6))
                .padding(8)
        }
    }
}

struct HexLineView: View {
    let line: HexLine

    var body: some View {
        HStack(spacing: 0) {
            // Offset
            Text(line.offsetString)
                .foregroundStyle(.gray)

            Text("  ")

            // Hex bytes
            Text(line.hexString)
                .foregroundStyle(.cyan)

            Text("  ")

            // ASCII representation
            Text(line.asciiString)
                .foregroundStyle(.green)
        }
        .padding(.vertical, 1)
    }
}

// MARK: - Data Model

struct HexLine {
    let offset: Int
    let bytes: [UInt8]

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
            if i == 7 { parts.append("") } // extra space at midpoint
        }
        return parts.joined(separator: " ")
    }

    var asciiString: String {
        "|" + bytes.map { byte in
            (0x20...0x7E).contains(byte) ? String(UnicodeScalar(byte)) : "."
        }.joined() + "|"
    }
}

/// Accumulates received bytes and produces hex dump lines.
class HexDataStore: ObservableObject {
    @Published var lines: [HexLine] = []
    private var totalBytes = 0
    private var pendingBytes: [UInt8] = []

    /// Appends new data and generates hex lines.
    func append(_ data: Data) {
        pendingBytes.append(contentsOf: data)

        while pendingBytes.count >= 16 {
            let lineBytes = Array(pendingBytes.prefix(16))
            lines.append(HexLine(offset: totalBytes, bytes: lineBytes))
            totalBytes += 16
            pendingBytes.removeFirst(16)
        }
    }

    /// Flushes any remaining bytes as a partial line.
    func flush() {
        if !pendingBytes.isEmpty {
            lines.append(HexLine(offset: totalBytes, bytes: pendingBytes))
            totalBytes += pendingBytes.count
            pendingBytes.removeAll()
        }
    }

    func clear() {
        lines.removeAll()
        totalBytes = 0
        pendingBytes.removeAll()
    }

    var totalByteCount: Int {
        totalBytes + pendingBytes.count
    }
}
