import SwiftUI
import AppKit

/// Parallel decoder pane showing protocol-decoded messages.
///
/// Performance: The scrolling content uses a native NSTextView (via DecoderTextView)
/// instead of SwiftUI's LazyVStack/ForEach. New messages are appended directly
/// to NSTextStorage via a messagesDecodedObserver, bypassing SwiftUI diffing entirely.
struct DecoderView: View {
    @ObservedObject var engine: DecoderEngine
    @ObservedObject var store: DecoderStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var filterDecoder = "All"
    @State private var showSettings = false

    /// Reference to the underlying NSTextView for copy/export operations.
    @State private var textViewRef: NSTextView?

    var body: some View {
        VStack(spacing: 0) {
            // Toolbar
            decoderToolbar

            Divider()

            // Native NSTextView-based decoder content
            DecoderTextView(
                engine: engine,
                appearance: appearance,
                autoScroll: $autoScroll,
                filterDecoder: $filterDecoder,
                textViewRef: $textViewRef
            )

            Divider()

            // Status bar
            HStack {
                Text("\(engine.messages.count) messages")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                if engine.isPaused {
                    Text("PAUSED")
                        .font(.caption.bold())
                        .foregroundStyle(.orange)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(.bar)
        }
    }

    private var decoderToolbar: some View {
        HStack(spacing: 8) {
            // Find bar hint
            Text("Cmd+F to search")
                .font(.caption2)
                .foregroundStyle(.tertiary)

            // Filter by decoder
            Picker("Decoder", selection: $filterDecoder) {
                Text("All").tag("All")
                ForEach(engine.decoderNames, id: \.self) { name in
                    Text(name).tag(name)
                }
            }
            .frame(maxWidth: 150)

            Spacer()

            // Auto-scroll toggle
            Button(action: { autoScroll.toggle() }) {
                Image(systemName: autoScroll ? "arrow.down.to.line.compact" : "arrow.down.to.line")
                    .foregroundStyle(autoScroll ? .blue : .secondary)
            }
            .buttonStyle(.borderless)
            .help("Auto-scroll to latest")

            // Pause/resume
            Button(action: { engine.isPaused.toggle() }) {
                Image(systemName: engine.isPaused ? "play.fill" : "pause.fill")
                    .foregroundStyle(engine.isPaused ? .green : .secondary)
            }
            .buttonStyle(.borderless)
            .help(engine.isPaused ? "Resume capture" : "Pause capture")

            // Clear
            Button(action: {
                engine.clear()
                textViewRef?.textStorage?.setAttributedString(NSAttributedString())
            }) {
                Image(systemName: "trash")
            }
            .buttonStyle(.borderless)
            .help("Clear all messages")

            // Decoder settings
            Button(action: { showSettings.toggle() }) {
                Image(systemName: "gearshape")
                    .foregroundStyle(showSettings ? .blue : .secondary)
            }
            .buttonStyle(.borderless)
            .help("Decoder settings")
            .popover(isPresented: $showSettings) {
                DecoderSettingsView(store: store) {
                    engine.rebuildDecoders()
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(.bar)
    }
}

// MARK: - Native NSTextView Wrapper for Decoder

/// NSViewRepresentable wrapping NSScrollView + NSTextView for high-performance decoder display.
/// Receives new messages via messagesDecodedObservers and appends directly to NSTextStorage.
struct DecoderTextView: NSViewRepresentable {
    @ObservedObject var engine: DecoderEngine
    @ObservedObject var appearance: TerminalAppearance
    @Binding var autoScroll: Bool
    @Binding var filterDecoder: String
    @Binding var textViewRef: NSTextView?

    /// Maximum character count before trimming oldest half.
    private static let maxCharacterCount = 2_000_000

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()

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

        // Layout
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

        scrollView.documentView = textView

        DispatchQueue.main.async {
            self.textViewRef = textView
        }

        context.coordinator.textView = textView
        context.coordinator.scrollView = scrollView
        context.coordinator.registerObserver()

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = context.coordinator.textView else { return }

        let nsFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
        if textView.font != nsFont {
            textView.font = nsFont
        }
        let bgColor = NSColor(appearance.backgroundColor)
        if textView.backgroundColor != bgColor {
            textView.backgroundColor = bgColor
        }

        context.coordinator.autoScroll = autoScroll
        context.coordinator.isPaused = engine.isPaused

        // Handle filter change: rebuild from engine.messages
        let newFilter = filterDecoder
        if context.coordinator.currentFilter != newFilter {
            context.coordinator.currentFilter = newFilter
            context.coordinator.rebuildFromMessages(engine.messages)
        }

        // Handle clear
        if engine.messages.isEmpty && (textView.textStorage?.length ?? 0) > 0 {
            textView.textStorage?.setAttributedString(NSAttributedString())
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(engine: engine, appearance: appearance, autoScroll: autoScroll, filterDecoder: filterDecoder)
    }

    class Coordinator {
        weak var textView: NSTextView?
        weak var scrollView: NSScrollView?
        var engine: DecoderEngine
        var appearance: TerminalAppearance
        var autoScroll: Bool
        var isPaused: Bool = false
        var currentFilter: String
        private var observerToken: UUID?

        init(engine: DecoderEngine, appearance: TerminalAppearance, autoScroll: Bool, filterDecoder: String) {
            self.engine = engine
            self.appearance = appearance
            self.autoScroll = autoScroll
            self.currentFilter = filterDecoder
        }

        deinit {
            if let token = observerToken {
                engine.messagesDecodedObservers.removeValue(forKey: token)
            }
        }

        func registerObserver() {
            let token = UUID()
            self.observerToken = token
            engine.messagesDecodedObservers[token] = { [weak self] newMessages in
                guard let self = self else { return }
                self.appendMessages(newMessages)
            }
        }

        func appendMessages(_ newMessages: [DecodedMessage]) {
            guard let textView = textView,
                  let textStorage = textView.textStorage else { return }
            if isPaused { return }

            // Filter messages
            let filtered: [DecodedMessage]
            if currentFilter == "All" {
                filtered = newMessages
            } else {
                filtered = newMessages.filter { $0.decoderName == currentFilter }
            }
            guard !filtered.isEmpty else { return }

            let attributed = Self.formatMessages(filtered, appearance: appearance)

            let wasAtBottom = isScrolledToBottom()
            textStorage.beginEditing()
            textStorage.append(attributed)

            if textStorage.length > DecoderTextView.maxCharacterCount {
                let removeCount = textStorage.length / 2
                textStorage.deleteCharacters(in: NSRange(location: 0, length: removeCount))
            }
            textStorage.endEditing()

            if autoScroll && wasAtBottom {
                textView.scrollToEndOfDocument(nil)
            }
        }

        /// Rebuild entire text view content from message array (used on filter change).
        func rebuildFromMessages(_ messages: [DecodedMessage]) {
            guard let textView = textView,
                  let textStorage = textView.textStorage else { return }

            let filtered: [DecodedMessage]
            if currentFilter == "All" {
                filtered = messages
            } else {
                filtered = messages.filter { $0.decoderName == currentFilter }
            }

            let attributed = Self.formatMessages(filtered, appearance: appearance)
            textStorage.setAttributedString(attributed)

            if autoScroll {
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

        /// Format an array of decoded messages into a single NSAttributedString.
        static func formatMessages(_ messages: [DecodedMessage], appearance: TerminalAppearance) -> NSAttributedString {
            let result = NSMutableAttributedString()
            let monoFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .regular)
            let boldMonoFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 2, 8), weight: .bold)
            let smallFont = NSFont.monospacedSystemFont(ofSize: max(appearance.fontSize - 3, 7), weight: .regular)

            let metaColor = NSColor(red: 0.749, green: 0.549, blue: 0.851, alpha: 1.0)  // light magenta
            let txColor = NSColor(red: 0.333, green: 0.667, blue: 1.0, alpha: 1.0)  // blue
            let rxColor = NSColor(red: 1.0, green: 0.584, blue: 0.0, alpha: 1.0)  // orange
            let fieldColor = NSColor(red: 0.533, green: 0.533, blue: 0.533, alpha: 1.0)  // gray

            for message in messages {
                // Direction
                let dirStr = message.direction.rawValue + " "
                let dirColor = message.direction == .tx ? txColor : rxColor
                result.append(NSAttributedString(string: dirStr, attributes: [
                    .font: boldMonoFont, .foregroundColor: dirColor
                ]))

                // Timestamp
                let timeStr = DecoderTextView.timeFormatter.string(from: message.timestamp) + " "
                result.append(NSAttributedString(string: timeStr, attributes: [
                    .font: smallFont, .foregroundColor: metaColor
                ]))

                // Decoder name
                let nameStr = "[" + message.decoderName + "] "
                result.append(NSAttributedString(string: nameStr, attributes: [
                    .font: smallFont, .foregroundColor: metaColor
                ]))

                // Summary with highlight color
                let summaryColor = nsColor(for: message.color)
                result.append(NSAttributedString(string: message.summary, attributes: [
                    .font: monoFont, .foregroundColor: summaryColor
                ]))

                // Fields inline (compact, no expansion toggle in text view)
                if !message.fields.isEmpty {
                    for field in message.fields {
                        let fieldStr = "\n    " + field.name + ": "
                        result.append(NSAttributedString(string: fieldStr, attributes: [
                            .font: smallFont, .foregroundColor: fieldColor
                        ]))
                        let valueColor: NSColor = field.color != nil ? nsColor(for: field.color!) : NSColor(appearance.defaultTextColor)
                        result.append(NSAttributedString(string: field.value, attributes: [
                            .font: smallFont, .foregroundColor: valueColor
                        ]))
                    }
                }

                result.append(NSAttributedString(string: "\n", attributes: [.font: monoFont]))
            }
            return result
        }

        /// Convert ANSIHighlight to NSColor, matching LogPalette values.
        static func nsColor(for highlight: ANSIHighlight) -> NSColor {
            switch highlight {
            case .red:     return NSColor(red: 1.0, green: 0.333, blue: 0.333, alpha: 1.0)
            case .green:   return NSColor(red: 0.333, green: 1.0, blue: 0.333, alpha: 1.0)
            case .yellow:  return NSColor(red: 1.0, green: 1.0, blue: 0.333, alpha: 1.0)
            case .cyan:    return NSColor(red: 0.333, green: 0.831, blue: 1.0, alpha: 1.0)
            case .magenta: return NSColor(red: 1.0, green: 0.333, blue: 1.0, alpha: 1.0)
            case .white:   return NSColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
            case .gray:    return NSColor(red: 0.533, green: 0.533, blue: 0.533, alpha: 1.0)
            }
        }
    }
}

// MARK: - Message Row (SwiftUI, used by DecoderSimulatorView)

/// SwiftUI view for a single decoded message row with expandable fields.
/// Used by DecoderSimulatorView; the main DecoderView uses NSTextView directly.
struct DecoderMessageRow: View {
    let message: DecodedMessage
    @State private var isExpanded = false

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            // Summary row
            HStack(spacing: 6) {
                // Direction indicator
                Text(message.direction.rawValue)
                    .font(.caption2.monospaced().bold())
                    .foregroundStyle(message.direction == .tx ? LogPalette.decoderTX.color : LogPalette.decoderRX.color)
                    .frame(width: 20)

                // Timestamp
                Text(Self.timeFormatter.string(from: message.timestamp))
                    .font(.caption2.monospaced())
                    .foregroundStyle(LogPalette.meta.color)

                // Decoder name
                Text(message.decoderName)
                    .font(.caption2)
                    .foregroundStyle(LogPalette.meta.color)
                    .lineLimit(1)

                // Summary
                Text(message.summary)
                    .font(.caption.monospaced())
                    .foregroundStyle(message.color.swiftUIColor)
                    .lineLimit(1)

                Spacer()

                // Expand button (if has fields)
                if !message.fields.isEmpty {
                    Button(action: { isExpanded.toggle() }) {
                        Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                            .font(.caption2)
                    }
                    .buttonStyle(.borderless)
                }
            }

            // Expanded fields
            if isExpanded {
                VStack(alignment: .leading, spacing: 1) {
                    ForEach(message.fields) { field in
                        HStack(spacing: 4) {
                            Text(field.name + ":")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .frame(width: 80, alignment: .trailing)
                            Text(field.value)
                                .font(.caption2.monospaced())
                                .foregroundStyle(field.color?.swiftUIColor ?? .primary)
                                .lineLimit(1)
                                .textSelection(.enabled)
                        }
                    }
                }
                .padding(.leading, 26)
                .padding(.vertical, 2)
            }
        }
        .padding(.vertical, 1)
    }
}
