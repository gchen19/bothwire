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
                    Circle().fill(LogPalette.hexRX.color).frame(width: 6, height: 6)
                    Text("RX").font(.caption2)
                }
                HStack(spacing: 3) {
                    Circle().fill(LogPalette.hexTX.color).frame(width: 6, height: 6)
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
                .foregroundStyle(LogPalette.hexRX.color)

            Text("TX: \(store.txByteCount)")
                .font(.caption)
                .foregroundStyle(LogPalette.hexTX.color)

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
                .foregroundStyle(line.direction == .tx ? LogPalette.hexTX.color : LogPalette.hexRX.color)
                .frame(width: 24, alignment: .leading)

            // Offset
            Text(line.offsetString)
                .foregroundStyle(LogPalette.offset.color)

            Text("  ")

            // Hex bytes — highlight non-printable differently
            hexBytesView

            Text("  ")

            // ASCII representation
            Text(line.asciiString)
                .foregroundStyle(LogPalette.ascii.color)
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

// MARK: - SwiftUI-dependent Hex Parts

struct HexBytePart: Sendable {
    let text: String
    let color: Color
}

extension HexLine {
    /// Colored hex parts: printable ASCII in default color, control chars in red, high bytes in yellow.
    var hexParts: [HexBytePart] {
        var parts: [HexBytePart] = []
        for i in 0..<16 {
            if i == 8 { parts.append(HexBytePart(text: " ", color: .clear)) }
            if i < bytes.count {
                let byte = bytes[i]
                let hex = String(format: "%02X ", byte)
                let color = LogPalette.byteColor(byte).color
                parts.append(HexBytePart(text: hex, color: color))
            } else {
                parts.append(HexBytePart(text: "   ", color: .clear))
            }
        }
        return parts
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
