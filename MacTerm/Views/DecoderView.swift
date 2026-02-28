import SwiftUI

/// Parallel decoder pane showing protocol-decoded messages.
/// Modeled on HexView — scrollable, filterable, with auto-scroll.
struct DecoderView: View {
    @ObservedObject var engine: DecoderEngine
    @ObservedObject var store: DecoderStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var searchText = ""
    @State private var filterDecoder = "All"
    @State private var showSettings = false

    var body: some View {
        VStack(spacing: 0) {
            // Toolbar
            decoderToolbar

            Divider()

            // Messages list
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(filteredMessages) { message in
                            DecoderMessageRow(message: message)
                                .id(message.id)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                }
                .onChange(of: engine.messages.count) { _ in
                    if autoScroll, let last = filteredMessages.last {
                        proxy.scrollTo(last.id, anchor: .bottom)
                    }
                }
            }
            .background(appearance.backgroundColor)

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
            // Search
            TextField("Search", text: $searchText)
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 200)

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
            Button(action: { engine.clear() }) {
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

    private var filteredMessages: [DecodedMessage] {
        engine.messages.filter { message in
            if filterDecoder != "All" && message.decoderName != filterDecoder {
                return false
            }
            if !searchText.isEmpty {
                let text = searchText.lowercased()
                return message.summary.lowercased().contains(text) ||
                       message.fields.contains { $0.value.lowercased().contains(text) }
            }
            return true
        }
    }
}

// MARK: - Message Row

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
