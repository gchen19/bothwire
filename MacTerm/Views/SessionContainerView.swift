import SwiftUI

/// Container view for a serial session that provides:
/// - Terminal view (main area)
/// - Optional hex view (split pane)
/// - Status bar with connection info
/// - Toolbar for logging, hex toggle, send file, send break
struct SessionContainerView: View {
    let config: SessionConfig
    @StateObject private var hexStore = HexDataStore()
    @State private var showHexView = false
    @State private var isLogging = false
    @State private var logger: SessionLogger?
    @State private var connectionError: String?
    @State private var showSendFilePanel = false

    var body: some View {
        VStack(spacing: 0) {
            // Main content area — terminal is always mounted to avoid reconnection
            HStack(spacing: 0) {
                serialTerminal

                if showHexView {
                    Divider()
                    HexView(store: hexStore)
                        .frame(minWidth: 300, idealWidth: 500)
                }
            }

            Divider()

            // Status bar
            statusBar
        }
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
                Button(action: toggleHexView) {
                    Label("Hex View", systemImage: showHexView ? "number.square.fill" : "number.square")
                }
                .help("Toggle hex byte display")

                Button(action: toggleLogging) {
                    Label("Log", systemImage: isLogging ? "doc.text.fill" : "doc.text")
                }
                .help(isLogging ? "Stop logging" : "Start logging to file")

                Button(action: sendBreak) {
                    Label("Break", systemImage: "exclamationmark.triangle")
                }
                .help("Send break signal")

                Button(action: { showSendFilePanel = true }) {
                    Label("Send File", systemImage: "doc.arrow.up")
                }
                .help("Send a text file over serial")
            }
        }
        .fileImporter(isPresented: $showSendFilePanel, allowedContentTypes: [.plainText, .data]) { result in
            if case .success(let url) = result {
                sendFile(url)
            }
        }
        .alert("Connection Error", isPresented: .init(
            get: { connectionError != nil },
            set: { if !$0 { connectionError = nil } }
        )) {
            Button("OK") { connectionError = nil }
        } message: {
            Text(connectionError ?? "")
        }
    }

    private var serialTerminal: some View {
        SerialTerminalView(
            portPath: config.serialPort,
            serialConfig: config.serialPortConfig,
            logger: logger,
            hexStore: hexStore
        ) { error in
            if let error {
                connectionError = error.localizedDescription
            }
        }
    }

    // MARK: - Status Bar

    private var statusBar: some View {
        HStack(spacing: 16) {
            // Connection info
            Label(config.serialPort.components(separatedBy: "/").last ?? "Serial",
                  systemImage: "cable.connector")
                .font(.caption)

            Text("\(config.baudRate) baud")
                .font(.caption)
                .foregroundStyle(.secondary)

            Text(serialParamsString)
                .font(.caption)
                .foregroundStyle(.secondary)

            Spacer()

            // Hex byte count
            if showHexView {
                Text("\(hexStore.totalByteCount) bytes")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            // Logging indicator
            if isLogging {
                Label("Logging", systemImage: "circle.fill")
                    .font(.caption)
                    .foregroundStyle(.red)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .background(.bar)
    }

    private var serialParamsString: String {
        let c = config.serialPortConfig
        let d = "\(c.dataBits.rawValue)"
        let p: String
        switch c.parity {
        case .none: p = "N"
        case .odd: p = "O"
        case .even: p = "E"
        }
        let s = c.stopBits.rawValue
        return "\(d)\(p)\(s)"
    }

    // MARK: - Actions

    private func toggleHexView() {
        showHexView.toggle()
    }

    private func toggleLogging() {
        if isLogging {
            logger?.stop()
            logger = nil
            isLogging = false
        } else {
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.plainText]
            panel.nameFieldStringValue = "\(config.name)-\(formattedDate()).log"
            if panel.runModal() == .OK, let url = panel.url {
                let newLogger = SessionLogger(fileURL: url, format: .timestamped)
                do {
                    try newLogger.start()
                    logger = newLogger
                    isLogging = true
                } catch {
                    connectionError = "Failed to start logging: \(error.localizedDescription)"
                }
            }
        }
    }

    private func sendBreak() {
        // Access the connection through the coordinator — for now, notify via the terminal
        // TODO: Direct access to SerialConnection for break signal
    }

    private func sendFile(_ url: URL) {
        guard url.startAccessingSecurityScopedResource() else { return }
        defer { url.stopAccessingSecurityScopedResource() }

        // Read and send line by line with small delays
        guard let content = try? String(contentsOf: url, encoding: .utf8) else {
            connectionError = "Could not read file"
            return
        }

        // TODO: Send through the serial connection with configurable line delay
        _ = content
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}
