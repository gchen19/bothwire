import SwiftUI
import AppKit

/// Displays binary data in a hex dump format (offset | hex bytes | ASCII).
/// Supports TX/RX direction coloring, pause, clear, copy, and export.
///
/// Performance: The scrolling content uses a native NSTextView (via HexTextView)
/// instead of SwiftUI's LazyVStack/ForEach. New hex lines are appended directly
/// to NSTextStorage via a linesFlushedObserver, bypassing SwiftUI diffing entirely.
struct HexView: View {
    @ObservedObject var store: HexDataStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var showExportPanel = false

    /// Reference to the underlying NSTextView (unused with NSTableView, kept for API).
    @State private var textViewRef: NSTextView?
    /// Reference to coordinator for copy.
    @State private var coordinatorRef: HexTextView.Coordinator?

    var body: some View {
        VStack(spacing: 0) {
            // Toolbar
            hexToolbar

            Divider()

            // Native NSTableView-based hex content
            HexTextView(
                store: store,
                appearance: appearance,
                autoScroll: $autoScroll,
                textViewRef: $textViewRef,
                coordinatorRef: $coordinatorRef
            )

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

    // MARK: - Toolbar

    private var hexToolbar: some View {
        HStack(spacing: 12) {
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

            Spacer()

            // Find bar hint
            Text("Cmd+F to search")
                .font(.caption2)
                .foregroundStyle(.tertiary)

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

            Button {
                store.clear()
                coordinatorRef?.clear()
            } label: {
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
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
        .background(.bar)
    }

    // MARK: - Actions

    private func copyToClipboard() {
        let text = coordinatorRef?.copyText() ?? store.lines.map { $0.fullString }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}

// MARK: - Native NSTableView Wrapper

/// NSViewRepresentable wrapping NSTableView for high-performance hex display.
/// Only renders visible rows — O(1) per frame regardless of total row count.
/// Receives raw bytes via rawDataObservers and formats hex lines in a timer callback.
struct HexTextView: NSViewRepresentable {
    @ObservedObject var store: HexDataStore
    @ObservedObject var appearance: TerminalAppearance
    @Binding var autoScroll: Bool
    @Binding var textViewRef: NSTextView?  // unused with NSTableView, kept for API
    @Binding var coordinatorRef: Coordinator?

    /// Maximum number of formatted lines to retain.
    static let maxLines = 10_000

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = false
        scrollView.borderType = .noBorder
        scrollView.backgroundColor = NSColor(appearance.backgroundColor)

        let tableView = NSTableView()
        tableView.headerView = nil
        tableView.style = .plain
        tableView.backgroundColor = NSColor(appearance.backgroundColor)
        tableView.intercellSpacing = NSSize(width: 0, height: 0)
        tableView.usesAlternatingRowBackgroundColors = false
        tableView.selectionHighlightStyle = .regular
        tableView.allowsMultipleSelection = true
        tableView.rowHeight = 14

        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("hex"))
        column.isEditable = false
        tableView.addTableColumn(column)

        tableView.delegate = context.coordinator
        tableView.dataSource = context.coordinator

        scrollView.documentView = tableView

        context.coordinator.tableView = tableView
        context.coordinator.scrollView = scrollView
        context.coordinator.registerObserver()

        DispatchQueue.main.async {
            self.coordinatorRef = context.coordinator
        }

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        let coord = context.coordinator
        coord.autoScroll = autoScroll
        coord.isPaused = store.isPaused

        // Update appearance
        let nsFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
        let bgColor = NSColor(appearance.backgroundColor)
        let textColor = NSColor(appearance.defaultTextColor)
        if coord.monoFont != nsFont {
            coord.monoFont = nsFont
            coord.textColor = textColor
            coord.tableView?.rowHeight = ceil(nsFont.ascender - nsFont.descender + nsFont.leading) + 2
            coord.tableView?.reloadData()
        }
        scrollView.backgroundColor = bgColor
        coord.tableView?.backgroundColor = bgColor
        coord.textColor = textColor

        // Handle clear
        if store.rxByteCount == 0 && store.txByteCount == 0 && !coord.lines.isEmpty {
            coord.clear()
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(store: store, appearance: appearance, autoScroll: autoScroll)
    }

    class Coordinator: NSObject, NSTableViewDelegate, NSTableViewDataSource {
        weak var tableView: NSTableView?
        weak var scrollView: NSScrollView?
        var store: HexDataStore
        var autoScroll: Bool
        var isPaused: Bool = false
        var monoFont: NSFont
        var textColor: NSColor
        private var observerToken: UUID?
        private var flushTimer: Timer?

        /// Pre-formatted line strings — the table data source.
        var lines: [String] = []

        /// Raw byte buffers accumulated from observer callbacks.
        private var pendingRX = Data()
        private var pendingTX = Data()
        private var rxOffset = 0
        private var txOffset = 0

        init(store: HexDataStore, appearance: TerminalAppearance, autoScroll: Bool) {
            self.store = store
            self.autoScroll = autoScroll
            self.monoFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
            self.textColor = NSColor(appearance.defaultTextColor)
            super.init()
        }

        deinit {
            flushTimer?.invalidate()
            if let token = observerToken {
                store.rawDataObservers.removeValue(forKey: token)
            }
        }

        func registerObserver() {
            let token = UUID()
            self.observerToken = token
            store.rawDataObservers[token] = { [weak self] data, direction in
                guard let self = self else { return }
                switch direction {
                case .rx: self.pendingRX.append(data)
                case .tx: self.pendingTX.append(data)
                }
            }
            flushTimer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
                self?.flushPending()
            }
        }

        func clear() {
            lines.removeAll()
            pendingRX.removeAll()
            pendingTX.removeAll()
            rxOffset = 0
            txOffset = 0
            tableView?.reloadData()
        }

        /// Copy selected rows (or all if none selected).
        func copyText() -> String {
            guard let tableView = tableView else { return "" }
            let indices = tableView.selectedRowIndexes.isEmpty
                ? IndexSet(integersIn: 0..<lines.count)
                : tableView.selectedRowIndexes
            return indices.compactMap { $0 < lines.count ? lines[$0] : nil }.joined(separator: "\n")
        }

        // MARK: - NSTableViewDataSource

        func numberOfRows(in tableView: NSTableView) -> Int {
            lines.count
        }

        // MARK: - NSTableViewDelegate

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let id = NSUserInterfaceItemIdentifier("HexCell")
            let cell: NSTextField
            if let reused = tableView.makeView(withIdentifier: id, owner: nil) as? NSTextField {
                cell = reused
            } else {
                cell = NSTextField(labelWithString: "")
                cell.identifier = id
                cell.cell?.truncatesLastVisibleLine = true
                cell.cell?.lineBreakMode = .byClipping
                cell.drawsBackground = false
            }
            cell.font = monoFont
            cell.textColor = textColor
            if row < lines.count {
                cell.stringValue = lines[row]
            }
            return cell
        }

        // MARK: - Hex Formatting

        private static let hexLookup: [UInt8] = {
            var table = [UInt8](repeating: 0, count: 512)
            let hexChars: [UInt8] = Array("0123456789ABCDEF".utf8)
            for i in 0..<256 {
                table[i * 2] = hexChars[i >> 4]
                table[i * 2 + 1] = hexChars[i & 0x0F]
            }
            return table
        }()

        private func flushPending() {
            let hasRX = !pendingRX.isEmpty
            let hasTX = !pendingTX.isEmpty
            guard hasRX || hasTX else { return }
            if isPaused {
                pendingRX.removeAll(keepingCapacity: true)
                pendingTX.removeAll(keepingCapacity: true)
                return
            }

            let rxData = pendingRX
            let txData = pendingTX
            pendingRX.removeAll(keepingCapacity: true)
            pendingTX.removeAll(keepingCapacity: true)

            var newLines: [String] = []
            newLines.reserveCapacity((rxData.count + txData.count + 15) / 16)

            formatLines(rxData, prefix: "RX", offset: &rxOffset, into: &newLines)
            formatLines(txData, prefix: "TX", offset: &txOffset, into: &newLines)

            guard !newLines.isEmpty, let tableView = tableView else { return }

            // Check if scrolled to bottom before appending
            let wasAtBottom: Bool
            if let scrollView = scrollView {
                let clip = scrollView.contentView
                let doc = scrollView.documentView!
                wasAtBottom = clip.bounds.origin.y + clip.bounds.height >= doc.frame.height - 20
            } else {
                wasAtBottom = true
            }

            lines.append(contentsOf: newLines)

            // Evict oldest lines — use suffix to avoid O(n) removeFirst
            if lines.count > HexTextView.maxLines {
                lines = Array(lines.suffix(HexTextView.maxLines))
            }

            // reloadData only touches visible rows — O(visible) not O(total)
            tableView.reloadData()

            if autoScroll && wasAtBottom && !lines.isEmpty {
                tableView.scrollRowToVisible(lines.count - 1)
            }
        }

        private func formatLines(_ data: Data, prefix: String, offset: inout Int, into lines: inout [String]) {
            let lookup = Self.hexLookup
            var pos = 0
            let count = data.count

            while pos < count {
                let lineLen = min(16, count - pos)
                var utf8 = [UInt8]()
                utf8.reserveCapacity(78)

                // Prefix
                utf8.append(contentsOf: prefix.utf8)
                utf8.append(0x20)

                // Offset
                utf8.append(lookup[(offset >> 24 & 0xFF) * 2])
                utf8.append(lookup[(offset >> 24 & 0xFF) * 2 + 1])
                utf8.append(lookup[(offset >> 16 & 0xFF) * 2])
                utf8.append(lookup[(offset >> 16 & 0xFF) * 2 + 1])
                utf8.append(lookup[(offset >> 8 & 0xFF) * 2])
                utf8.append(lookup[(offset >> 8 & 0xFF) * 2 + 1])
                utf8.append(lookup[(offset & 0xFF) * 2])
                utf8.append(lookup[(offset & 0xFF) * 2 + 1])
                utf8.append(0x20); utf8.append(0x20)

                // Hex bytes
                for i in 0..<16 {
                    if i == 8 { utf8.append(0x20) }
                    if i < lineLen {
                        let b = Int(data[data.startIndex + pos + i])
                        utf8.append(lookup[b * 2])
                        utf8.append(lookup[b * 2 + 1])
                        utf8.append(0x20)
                    } else {
                        utf8.append(0x20); utf8.append(0x20); utf8.append(0x20)
                    }
                }

                // ASCII
                utf8.append(0x20); utf8.append(0x7C)
                for i in 0..<lineLen {
                    let b = data[data.startIndex + pos + i]
                    utf8.append((0x20...0x7E).contains(b) ? b : 0x2E)
                }
                for _ in lineLen..<16 { utf8.append(0x20) }
                utf8.append(0x7C)

                lines.append(String(bytes: utf8, encoding: .utf8)!)
                offset += lineLen
                pos += lineLen
            }
        }
    }
}

// MARK: - Hex Byte Part (used by RouterTrafficLogView)

struct HexBytePart: Sendable {
    let text: String
    let color: Color
}

// MARK: - Attributed String Rendering

extension HexLine {
    /// Single AttributedString for the entire line with per-segment coloring.
    /// Used by RouterTrafficLogView and tests. The main HexView uses NSTextView directly.
    var attributedString: AttributedString {
        var result = AttributedString()

        // Direction
        var dir = AttributedString(direction == .tx ? "TX " : "RX ")
        dir.foregroundColor = direction == .tx ? LogPalette.hexTX.color : LogPalette.hexRX.color
        result.append(dir)

        // Offset
        var offset = AttributedString(offsetString + "  ")
        offset.foregroundColor = LogPalette.offset.color
        result.append(offset)

        // Hex bytes with per-byte coloring
        for i in 0..<16 {
            if i == 8 {
                result.append(AttributedString(" "))
            }
            if i < bytes.count {
                let byte = bytes[i]
                var hex = AttributedString(String(format: "%02X ", byte))
                hex.foregroundColor = LogPalette.byteColor(byte).color
                result.append(hex)
            } else {
                result.append(AttributedString("   "))
            }
        }

        // ASCII
        result.append(AttributedString(" "))
        var ascii = AttributedString(asciiString)
        ascii.foregroundColor = LogPalette.ascii.color
        result.append(ascii)

        return result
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
