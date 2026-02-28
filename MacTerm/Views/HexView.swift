import SwiftUI

/// Displays binary data in a hex dump format (offset | hex bytes | ASCII).
/// Supports TX/RX direction coloring, pause, clear, copy, and export.
struct HexView: View {
    @ObservedObject var store: HexDataStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var showExportPanel = false
    @State private var searchText = ""

    var body: some View {
        VStack(spacing: 0) {
            // Toolbar
            hexToolbar

            Divider()

            // Hex content
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(filteredLines) { line in
                            HexLineView(line: line)
                                .id(line.id)
                        }
                    }
                    .padding(8)
                }
                .onChange(of: store.lines.count) { _, _ in
                    if autoScroll, let last = filteredLines.last {
                        proxy.scrollTo(last.id, anchor: .bottom)
                    }
                }
            }
            .font(.system(size: max(appearance.fontSize - 2, 8), design: .monospaced))
            .background(appearance.backgroundColor)

            Divider()

            // Status bar
            hexStatusBar
        }
        .fileExporter(
            isPresented: $showExportPanel,
            document: HexExportDocument(store: store),
            contentType: .plainText,
            defaultFilename: "hexdump-\(formattedDate()).txt"
        ) { _ in }
    }

    private var filteredLines: [HexLine] {
        if searchText.isEmpty { return store.lines }
        let query = searchText.uppercased()
        return store.lines.filter { line in
            line.hexString.uppercased().contains(query) ||
            line.asciiString.uppercased().contains(query)
        }
    }

    // MARK: - Toolbar

    private var hexToolbar: some View {
        HStack(spacing: 12) {
            // Search
            HStack {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(.secondary)
                TextField("Search hex or ASCII...", text: $searchText)
                    .textFieldStyle(.plain)
                    .font(.caption)
                if !searchText.isEmpty {
                    Button { searchText = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
            .frame(maxWidth: 220)

            Spacer()

            // Direction legend
            HStack(spacing: 8) {
                HStack(spacing: 3) {
                    Circle().fill(.cyan).frame(width: 6, height: 6)
                    Text("RX").font(.caption2)
                }
                HStack(spacing: 3) {
                    Circle().fill(.orange).frame(width: 6, height: 6)
                    Text("TX").font(.caption2)
                }
            }
            .foregroundStyle(.secondary)

            Divider().frame(height: 16)

            Toggle(isOn: $autoScroll) {
                Image(systemName: "arrow.down.to.line")
            }
            .toggleStyle(.button)
            .controlSize(.small)
            .help("Auto-scroll")

            Button { store.isPaused.toggle() } label: {
                Image(systemName: store.isPaused ? "play.fill" : "pause.fill")
            }
            .controlSize(.small)
            .help(store.isPaused ? "Resume capture" : "Pause capture")

            Button { store.clear() } label: {
                Image(systemName: "trash")
            }
            .controlSize(.small)
            .help("Clear hex view")

            Button { copyToClipboard() } label: {
                Image(systemName: "doc.on.doc")
            }
            .controlSize(.small)
            .help("Copy hex dump to clipboard")

            Button { showExportPanel = true } label: {
                Image(systemName: "square.and.arrow.up")
            }
            .controlSize(.small)
            .help("Export hex dump to file")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.bar)
    }

    // MARK: - Status Bar

    private var hexStatusBar: some View {
        HStack(spacing: 16) {
            Text("\(store.totalByteCount) bytes total")
                .font(.caption)
                .foregroundStyle(.secondary)

            Text("RX: \(store.rxByteCount)")
                .font(.caption)
                .foregroundStyle(.cyan)

            Text("TX: \(store.txByteCount)")
                .font(.caption)
                .foregroundStyle(.orange)

            Spacer()

            if store.isPaused {
                Label("Paused", systemImage: "pause.circle.fill")
                    .font(.caption)
                    .foregroundStyle(.yellow)
            }

            if !searchText.isEmpty {
                Text("\(filteredLines.count) of \(store.lines.count) lines")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .background(.bar)
    }

    // MARK: - Actions

    private func copyToClipboard() {
        let text = filteredLines.map { $0.fullString }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}

// MARK: - Hex Line View

struct HexLineView: View {
    let line: HexLine

    var body: some View {
        HStack(spacing: 0) {
            // Direction indicator
            Text(line.direction == .tx ? "TX" : "RX")
                .foregroundStyle(line.direction == .tx ? .orange : .cyan)
                .frame(width: 24, alignment: .leading)

            // Offset
            Text(line.offsetString)
                .foregroundStyle(.gray)

            Text("  ")

            // Hex bytes — highlight non-printable differently
            hexBytesView

            Text("  ")

            // ASCII representation
            Text(line.asciiString)
                .foregroundStyle(.green)
        }
        .padding(.vertical, 1)
    }

    private var hexBytesView: some View {
        let parts = line.hexParts
        return HStack(spacing: 0) {
            ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
                Text(part.text)
                    .foregroundStyle(part.color)
            }
        }
    }
}

// MARK: - Data Model

enum HexDirection {
    case tx, rx
}

struct HexBytePart: Sendable {
    let text: String
    let color: Color
}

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

    /// Colored hex parts: printable ASCII in default color, control chars in red, high bytes in yellow.
    var hexParts: [HexBytePart] {
        var parts: [HexBytePart] = []
        for i in 0..<16 {
            if i == 8 { parts.append(HexBytePart(text: " ", color: .clear)) }
            if i < bytes.count {
                let byte = bytes[i]
                let hex = String(format: "%02X ", byte)
                let color: Color
                if (0x20...0x7E).contains(byte) {
                    color = .cyan
                } else if byte < 0x20 || byte == 0x7F {
                    color = .red        // control characters
                } else {
                    color = .yellow     // high bytes (0x80+)
                }
                parts.append(HexBytePart(text: hex, color: color))
            } else {
                parts.append(HexBytePart(text: "   ", color: .clear))
            }
        }
        return parts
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

/// Accumulates received/sent bytes and produces hex dump lines.
class HexDataStore: ObservableObject {
    @Published var lines: [HexLine] = []
    @Published var isPaused = false

    /// Optional callback fired when new hex lines are produced. Used by companion logger.
    var onLinesFlushed: (([HexLine]) -> Void)?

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
        while buffer.count >= 16 {
            let lineBytes = Array(buffer.prefix(16))
            let line = HexLine(offset: offset, bytes: lineBytes, direction: direction, timestamp: Date())
            lines.append(line)
            onLinesFlushed?([line])
            offset += 16
            buffer.removeFirst(16)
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
            onLinesFlushed?(newLines)
            objectWillChange.send()
        }
    }
}

// MARK: - Export Document

import UniformTypeIdentifiers

struct HexExportDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.plainText] }

    let content: String

    init(store: HexDataStore) {
        content = store.lines.map { $0.fullString }.joined(separator: "\n")
    }

    init(configuration: ReadConfiguration) throws {
        content = ""
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: content.data(using: .utf8) ?? Data())
    }
}
