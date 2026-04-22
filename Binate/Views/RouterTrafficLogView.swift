import SwiftUI
import UniformTypeIdentifiers

/// Displays router traffic entries in a scrollable hex+ASCII log.
struct RouterTrafficLogView: View {
    @ObservedObject var store: RouterTrafficStore
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var searchText = ""
    @State private var directionFilter: DirectionFilter = .both
    @State private var displayMode: TrafficDisplayMode = .hex
    @State private var showExportPanel = false

    enum DirectionFilter: String, CaseIterable {
        case both = "Both"
        case aToB = "A\u{2192}B"
        case bToA = "B\u{2192}A"
    }

    var body: some View {
        VStack(spacing: 0) {
            trafficToolbar
            Divider()
            trafficContent
            Divider()
            trafficStatusBar
        }
        .fileExporter(
            isPresented: $showExportPanel,
            document: TrafficExportDocument(entries: filteredEntries),
            contentType: .plainText,
            defaultFilename: "router-traffic-\(formattedDate()).txt"
        ) { _ in }
    }

    // MARK: - Content

    private var trafficContent: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(filteredEntries) { entry in
                        TrafficEntryRow(entry: entry, displayMode: displayMode)
                            .id(entry.id)
                    }
                }
                .padding(8)
            }
            .onChange(of: store.entries.count) { _, _ in
                if autoScroll, let last = filteredEntries.last {
                    proxy.scrollTo(last.id, anchor: .bottom)
                }
            }
        }
        .font(.system(size: max(appearance.fontSize - 2, 8), design: .monospaced))
        .background(appearance.backgroundColor)
    }

    private var filteredEntries: [TrafficEntry] {
        var result = store.entries

        // Direction filter
        switch directionFilter {
        case .both: break
        case .aToB: result = result.filter { $0.direction == .aToB }
        case .bToA: result = result.filter { $0.direction == .bToA }
        }

        // Search filter
        if !searchText.isEmpty {
            let query = searchText.uppercased()
            result = result.filter { entry in
                entry.hexString.uppercased().contains(query) ||
                entry.asciiString.uppercased().contains(query)
            }
        }

        return result
    }

    // MARK: - Toolbar

    private var trafficToolbar: some View {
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

            // Direction filter
            Picker("", selection: $directionFilter) {
                ForEach(DirectionFilter.allCases, id: \.self) { filter in
                    Text(filter.rawValue).tag(filter)
                }
            }
            .pickerStyle(.segmented)
            .frame(width: 180)

            Spacer()

            // Direction legend
            HStack(spacing: 8) {
                HStack(spacing: 3) {
                    Circle().fill(LogPalette.trafficAtoB.color).frame(width: 6, height: 6)
                    Text("A\u{2192}B").font(.caption2)
                }
                HStack(spacing: 3) {
                    Circle().fill(LogPalette.trafficBtoA.color).frame(width: 6, height: 6)
                    Text("B\u{2192}A").font(.caption2)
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
            .help("Clear traffic log")

            Button { copyToClipboard() } label: {
                Image(systemName: "doc.on.doc")
            }
            .controlSize(.small)
            .help("Copy to clipboard")

            Button { showExportPanel = true } label: {
                Image(systemName: "square.and.arrow.up")
            }
            .controlSize(.small)
            .help("Export to file")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.bar)
    }

    // MARK: - Status Bar

    private var trafficStatusBar: some View {
        HStack(spacing: 16) {
            Text("\(store.entries.count) entries")
                .font(.caption)
                .foregroundStyle(.secondary)

            Text("A\u{2192}B: \(formatBytes(store.bytesAtoB))")
                .font(.caption)
                .foregroundStyle(LogPalette.trafficAtoB.color)

            Text("B\u{2192}A: \(formatBytes(store.bytesBtoA))")
                .font(.caption)
                .foregroundStyle(LogPalette.trafficBtoA.color)

            Spacer()

            if store.isPaused {
                Label("Paused", systemImage: "pause.circle.fill")
                    .font(.caption)
                    .foregroundStyle(.yellow)
            }

            if store.evictedCount > 0 {
                Text("\(store.evictedCount) evicted")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if !searchText.isEmpty {
                Text("\(filteredEntries.count) of \(store.entries.count)")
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
        let text = filteredEntries.map { formatEntry($0) }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func formatEntry(_ entry: TrafficEntry) -> String {
        "\(entry.timestampString) \(entry.directionLabel) \(entry.hexString)  \(entry.asciiString)"
    }

    private func formatBytes(_ count: Int) -> String {
        if count < 1024 { return "\(count) B" }
        if count < 1024 * 1024 { return String(format: "%.1fK", Double(count) / 1024.0) }
        return String(format: "%.1fM", Double(count) / (1024.0 * 1024.0))
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}

// MARK: - Traffic Entry Row

struct TrafficEntryRow: View {
    let entry: TrafficEntry
    let displayMode: TrafficDisplayMode

    var body: some View {
        HStack(spacing: 0) {
            // Timestamp
            Text(entry.timestampString)
                .foregroundStyle(LogPalette.offset.color)
                .frame(width: 90, alignment: .leading)

            // Direction arrow
            Text(entry.directionLabel)
                .foregroundStyle(entry.directionColor)
                .frame(width: 36, alignment: .leading)

            Text(" ")

            // Content based on display mode
            switch displayMode {
            case .hex:
                hexContent
                Text("  ")
                Text(entry.asciiString)
                    .foregroundStyle(LogPalette.ascii.color)
            case .ascii:
                Text(entry.asciiString)
                    .foregroundStyle(.primary)
            case .rawHex:
                Text(entry.hexString)
                    .foregroundStyle(LogPalette.bytePrint.color)
            }
        }
        .padding(.vertical, 1)
    }

    private var hexContent: some View {
        HStack(spacing: 0) {
            ForEach(Array(entry.hexParts.enumerated()), id: \.offset) { _, part in
                Text(part.text)
                    .foregroundStyle(part.color)
            }
        }
    }
}

// MARK: - Export Document

struct TrafficExportDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.plainText] }

    let content: String

    init(entries: [TrafficEntry]) {
        content = entries.map { entry in
            "\(entry.timestampString) \(entry.directionLabel) \(entry.hexString)  \(entry.asciiString)"
        }.joined(separator: "\n")
    }

    init(configuration: ReadConfiguration) throws {
        content = ""
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: content.data(using: .utf8) ?? Data())
    }
}
