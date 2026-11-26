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

        /// Pre-formatted lines — the table data source.
        /// Stores text for copy/export and raw bytes for per-byte coloring.
        struct DisplayLine {
            let text: String
            let rawBytes: ArraySlice<UInt8>  // the 1-16 data bytes
            let direction: HexDirection
        }
        var lines: [DisplayLine] = []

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
            return indices.compactMap { $0 < lines.count ? lines[$0].text : nil }.joined(separator: "\n")
        }

        // MARK: - NSTableViewDataSource

        func numberOfRows(in tableView: NSTableView) -> Int {
            lines.count
        }

        // MARK: - NSTableViewDelegate

        // Pre-allocated NSColor instances for per-byte coloring
        private static let dirTXColor = NSColor(red: 1.0, green: 0.584, blue: 0.0, alpha: 1.0)
        private static let dirRXColor = NSColor(red: 0.333, green: 0.831, blue: 1.0, alpha: 1.0)
        private static let offsetColor = NSColor(red: 0.533, green: 0.533, blue: 0.533, alpha: 1.0)
        private static let asciiColor = NSColor(red: 0.333, green: 1.0, blue: 0.333, alpha: 1.0)
        private static let bytePrintColor = NSColor(red: 0.333, green: 0.831, blue: 1.0, alpha: 1.0)
        private static let byteCtrlColor = NSColor(red: 1.0, green: 0.333, blue: 0.333, alpha: 1.0)
        private static let byteHighColor = NSColor(red: 1.0, green: 1.0, blue: 0.333, alpha: 1.0)

        /// Pre-built 256-entry table: NSColor per byte value.
        private static let byteColorTable: [NSColor] = (0...255).map { byte in
            if (0x20...0x7E).contains(byte) { return bytePrintColor }
            if byte < 0x20 || byte == 0x7F { return byteCtrlColor }
            return byteHighColor
        }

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
                cell.allowsExpansionToolTips = false
            }
            guard row < lines.count else { return cell }
            let line = lines[row]

            // Build attributed string with per-segment coloring
            let str = line.text
            let attr = NSMutableAttributedString(string: str, attributes: [
                .font: monoFont,
                .foregroundColor: textColor
            ])

            let utf16 = str.utf16
            let len = utf16.count

            // Direction: first 2 chars (TX/RX)
            if len >= 2 {
                let dirColor = line.direction == .tx ? Self.dirTXColor : Self.dirRXColor
                attr.addAttribute(.foregroundColor, value: dirColor, range: NSRange(location: 0, length: 2))
            }

            // Offset: chars 3-10
            if len >= 11 {
                attr.addAttribute(.foregroundColor, value: Self.offsetColor, range: NSRange(location: 3, length: 8))
            }

            // Hex bytes: start at char 13, each byte is 3 chars (HH ), with extra space at byte 8
            let hexStart = 13
            var charPos = hexStart
            for i in 0..<line.rawBytes.count {
                if i == 8 { charPos += 1 } // gap space
                if charPos + 2 <= len {
                    let color = Self.byteColorTable[Int(line.rawBytes[line.rawBytes.startIndex + i])]
                    attr.addAttribute(.foregroundColor, value: color, range: NSRange(location: charPos, length: 2))
                }
                charPos += 3
            }

            // ASCII: last 18 chars ("|................|")
            let asciiStart = len - line.rawBytes.count - (16 - line.rawBytes.count) - 2
            if asciiStart > 0 && asciiStart + 18 <= len {
                attr.addAttribute(.foregroundColor, value: Self.asciiColor, range: NSRange(location: asciiStart, length: len - asciiStart))
            }

            cell.attributedStringValue = attr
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

            var newLines: [DisplayLine] = []
            newLines.reserveCapacity((rxData.count + txData.count + 15) / 16)

            formatLines(rxData, direction: .rx, offset: &rxOffset, into: &newLines)
            formatLines(txData, direction: .tx, offset: &txOffset, into: &newLines)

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

        private func formatLines(_ data: Data, direction: HexDirection, offset: inout Int, into lines: inout [DisplayLine]) {
            let lookup = Self.hexLookup
            let prefix: String = direction == .tx ? "TX" : "RX"
            var pos = 0
            let count = data.count

            while pos < count {
                let lineLen = min(16, count - pos)
                let rawSlice = data[(data.startIndex + pos)..<(data.startIndex + pos + lineLen)]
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

                lines.append(DisplayLine(
                    text: String(bytes: utf8, encoding: .utf8)!,
                    rawBytes: ArraySlice(rawSlice),
                    direction: direction
                ))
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
