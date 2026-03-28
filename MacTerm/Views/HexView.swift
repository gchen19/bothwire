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

    /// Reference to the underlying NSTextView for copy/export operations.
    @State private var textViewRef: NSTextView?

    var body: some View {
        VStack(spacing: 0) {
            // Toolbar
            hexToolbar

            Divider()

            // Native NSTextView-based hex content
            HexTextView(
                store: store,
                appearance: appearance,
                autoScroll: $autoScroll,
                textViewRef: $textViewRef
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
                textViewRef?.textStorage?.setAttributedString(NSAttributedString())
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
        let text = textViewRef?.string ?? store.lines.map { $0.fullString }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}

// MARK: - Native NSTextView Wrapper

/// NSViewRepresentable wrapping NSScrollView + NSTextView for high-performance hex display.
/// Receives new hex lines via linesFlushedObservers and appends directly to NSTextStorage,
/// bypassing SwiftUI diffing entirely.
struct HexTextView: NSViewRepresentable {
    @ObservedObject var store: HexDataStore
    @ObservedObject var appearance: TerminalAppearance
    @Binding var autoScroll: Bool
    @Binding var textViewRef: NSTextView?

    /// Maximum character count before trimming oldest half.
    private static let maxCharacterCount = 2_000_000

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder

        let textView = NSTextView()
        textView.isEditable = false
        textView.isSelectable = true
        textView.isRichText = true
        textView.drawsBackground = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isContinuousSpellCheckingEnabled = false

        // Use Cmd+F find bar
        textView.usesFindBar = true
        textView.isIncrementalSearchingEnabled = true

        // Layout: wrap to scroll view width
        textView.isHorizontallyResizable = false
        textView.isVerticallyResizable = true
        textView.autoresizingMask = [.width]
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude)

        // Initial appearance
        let nsFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
        textView.font = nsFont
        textView.backgroundColor = NSColor(appearance.backgroundColor)
        textView.textColor = NSColor(appearance.defaultTextColor)
        textView.insertionPointColor = NSColor(appearance.cursorColor)

        scrollView.documentView = textView

        // Store reference for copy/export/clear
        DispatchQueue.main.async {
            self.textViewRef = textView
        }

        // Keep reference in coordinator and register observer
        context.coordinator.textView = textView
        context.coordinator.scrollView = scrollView
        context.coordinator.registerObserver()

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = context.coordinator.textView else { return }

        // Update appearance settings
        let nsFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
        if textView.font != nsFont {
            textView.font = nsFont
        }
        let bgColor = NSColor(appearance.backgroundColor)
        if textView.backgroundColor != bgColor {
            textView.backgroundColor = bgColor
        }

        context.coordinator.autoScroll = autoScroll
        context.coordinator.isPaused = store.isPaused

        // Handle clear: if store was cleared but text view still has content
        if store.lines.isEmpty && (textView.textStorage?.length ?? 0) > 0 {
            textView.textStorage?.setAttributedString(NSAttributedString())
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(store: store, appearance: appearance, autoScroll: autoScroll)
    }

    class Coordinator {
        weak var textView: NSTextView?
        weak var scrollView: NSScrollView?
        var store: HexDataStore
        var appearance: TerminalAppearance
        var autoScroll: Bool
        var isPaused: Bool = false
        private var observerToken: UUID?

        init(store: HexDataStore, appearance: TerminalAppearance, autoScroll: Bool) {
            self.store = store
            self.appearance = appearance
            self.autoScroll = autoScroll
        }

        deinit {
            if let token = observerToken {
                store.linesFlushedObservers.removeValue(forKey: token)
            }
        }

        func registerObserver() {
            let token = UUID()
            self.observerToken = token
            store.linesFlushedObservers[token] = { [weak self] newLines in
                guard let self = self else { return }
                self.appendLines(newLines)
            }
        }

        func appendLines(_ newLines: [HexLine]) {
            guard let textView = textView,
                  let textStorage = textView.textStorage else { return }

            // When paused, skip appending
            if isPaused { return }

            let attributed = NSMutableAttributedString()
            let monoFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
            let defaultColor = NSColor(appearance.defaultTextColor)

            for line in newLines {
                // Direction prefix
                let dirStr = line.direction == .tx ? "TX " : "RX "
                let dirColor = line.direction == .tx
                    ? NSColor(red: 1.0, green: 0.584, blue: 0.0, alpha: 1.0)  // orange
                    : NSColor(red: 0.333, green: 0.831, blue: 1.0, alpha: 1.0)  // cyan
                let dirAttrs: [NSAttributedString.Key: Any] = [.font: monoFont, .foregroundColor: dirColor]
                attributed.append(NSAttributedString(string: dirStr, attributes: dirAttrs))

                // Offset
                let offsetStr = line.offsetString + "  "
                let offsetColor = NSColor(red: 0.533, green: 0.533, blue: 0.533, alpha: 1.0)  // gray
                let offsetAttrs: [NSAttributedString.Key: Any] = [.font: monoFont, .foregroundColor: offsetColor]
                attributed.append(NSAttributedString(string: offsetStr, attributes: offsetAttrs))

                // Hex bytes with per-byte coloring
                for i in 0..<16 {
                    if i == 8 {
                        attributed.append(NSAttributedString(string: " ", attributes: [.font: monoFont, .foregroundColor: defaultColor]))
                    }
                    if i < line.bytes.count {
                        let byte = line.bytes[i]
                        let byteColor = Self.nsByteColor(byte)
                        let hexStr = String(format: "%02X ", byte)
                        let hexAttrs: [NSAttributedString.Key: Any] = [.font: monoFont, .foregroundColor: byteColor]
                        attributed.append(NSAttributedString(string: hexStr, attributes: hexAttrs))
                    } else {
                        attributed.append(NSAttributedString(string: "   ", attributes: [.font: monoFont, .foregroundColor: defaultColor]))
                    }
                }

                // ASCII
                let asciiColor = NSColor(red: 0.333, green: 1.0, blue: 0.333, alpha: 1.0)  // green
                let asciiAttrs: [NSAttributedString.Key: Any] = [.font: monoFont, .foregroundColor: asciiColor]
                attributed.append(NSAttributedString(string: " " + line.asciiString + "\n", attributes: asciiAttrs))
            }

            // Append to text storage
            let wasAtBottom = self.isScrolledToBottom()
            textStorage.beginEditing()
            textStorage.append(attributed)

            // Cap text storage size
            if textStorage.length > HexTextView.maxCharacterCount {
                let removeCount = textStorage.length / 2
                textStorage.deleteCharacters(in: NSRange(location: 0, length: removeCount))
            }
            textStorage.endEditing()

            // Auto-scroll
            if autoScroll && wasAtBottom {
                textView.scrollToEndOfDocument(nil)
            }
        }

        private func isScrolledToBottom() -> Bool {
            guard let scrollView = scrollView else { return true }
            let clipView = scrollView.contentView
            let docView = scrollView.documentView!
            let visibleHeight = clipView.bounds.height
            let totalHeight = docView.frame.height
            let scrollY = clipView.bounds.origin.y
            return scrollY + visibleHeight >= totalHeight - 20
        }

        /// Returns NSColor for a byte value, matching LogPalette byte classification.
        static func nsByteColor(_ byte: UInt8) -> NSColor {
            if (0x20...0x7E).contains(byte) {
                return NSColor(red: 0.333, green: 0.831, blue: 1.0, alpha: 1.0)  // cyan - printable
            } else if byte < 0x20 || byte == 0x7F {
                return NSColor(red: 1.0, green: 0.333, blue: 0.333, alpha: 1.0)  // red - control
            } else {
                return NSColor(red: 1.0, green: 1.0, blue: 0.333, alpha: 1.0)  // yellow - high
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
