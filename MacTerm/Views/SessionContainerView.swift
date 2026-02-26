import SwiftUI
import UniformTypeIdentifiers

extension UTType {
    static let pythonScript = UTType(filenameExtension: "py") ?? .data
}

/// Container view for a serial session that provides:
/// - Terminal view (main area)
/// - Optional hex view (split pane)
/// - Status bar with connection info, byte counters, and modem signals
/// - Toolbar for logging, hex toggle, send file, send break, auto-reconnect
struct SessionContainerView: View {
    let config: SessionConfig
    @ObservedObject var macroStore: MacroStore
    @StateObject private var connection: SerialConnection
    @StateObject private var hexStore = HexDataStore()
    @StateObject private var decoderEngine = DecoderEngine()
    @StateObject private var decoderStore = DecoderStore()
    @State private var showHexView = false
    @State private var showDecoderView = false
    @State private var isLogging = false
    @State private var logger: SessionLogger?
    @State private var connectionError: String?
    @State private var showMacroPopover = false

    // Send file state
    @State private var isSendingFile = false
    @State private var sendFileProgress = 0
    @State private var sendFileTotal = 0
    @State private var sendFileTask: Task<Void, Never>?

    // Auto-reconnect state
    @State private var autoReconnect = false
    @State private var reconnectAttempt = 0
    @State private var reconnectTask: Task<Void, Never>?

    // Modem status (polled)
    @State private var modemStatus = SerialConnection.ModemStatus()

    // XMODEM transfer state
    @StateObject private var xmodemTransfer = XmodemTransfer()
    @State private var showXmodemSendPanel = false
    @State private var showXmodemReceivePanel = false

    // Script bridge state
    @StateObject private var scriptServer: ScriptServer
    @StateObject private var scriptEngine: ScriptEngine
    @StateObject private var receiveBuffer = ScriptReceiveBuffer()
    @State private var showScriptOutput = false
    @State private var showScriptFilePicker = false

    init(config: SessionConfig, macroStore: MacroStore) {
        self.config = config
        self.macroStore = macroStore
        let conn = SerialConnection(
            portPath: config.serialPort,
            config: config.serialPortConfig
        )
        _connection = StateObject(wrappedValue: conn)
        let server = ScriptServer(sessionID: config.id)
        _scriptServer = StateObject(wrappedValue: server)
        _scriptEngine = StateObject(wrappedValue: ScriptEngine(scriptServer: server))
    }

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

                if showDecoderView {
                    Divider()
                    DecoderView(engine: decoderEngine, store: decoderStore)
                        .frame(minWidth: 300, idealWidth: 500)
                }
            }

            if showScriptOutput {
                Divider()
                ScriptOutputView(server: scriptServer, engine: scriptEngine)
                    .frame(minHeight: 100, idealHeight: 200, maxHeight: 300)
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

                Button(action: {
                    showDecoderView.toggle()
                    decoderEngine.ansiInjectionActive = showDecoderView
                }) {
                    Label("Decoder View", systemImage: showDecoderView ? "waveform.circle.fill" : "waveform")
                }
                .help("Toggle protocol decoder pane")


                Button(action: toggleLogging) {
                    Label(isLogging ? "Stop Log" : "Start Log", systemImage: isLogging ? "doc.text.fill" : "doc.text")
                }
                .help(isLogging ? "Stop logging" : "Start logging to file")

                Button(action: sendBreak) {
                    Label("Break", systemImage: "exclamationmark.triangle")
                }
                .help("Send break signal")
                .keyboardShortcut("b")

                Button(action: openSendFilePanel) {
                    Label("Send File", systemImage: "arrow.up.doc")
                }
                .help("Send a text file over serial")
                .disabled(isSendingFile)

                Button(action: toggleConnectionState) {
                    if connection.isConnected {
                        Label("Disconnect", systemImage: "xmark.circle")
                    } else {
                        Label("Reconnect", systemImage: "cable.connector")
                    }
                }
                .help(connection.isConnected ? "Disconnect from serial port" : "Reconnect to serial port")

                Button(action: toggleAutoReconnect) {
                    Label("Auto-Reconnect",
                          systemImage: autoReconnect ? "arrow.counterclockwise.circle.fill" : "arrow.counterclockwise.circle")
                }
                .help(autoReconnect ? "Disable auto-reconnect" : "Enable auto-reconnect")

                Button(action: { showMacroPopover = true }) {
                    Label("Macros", systemImage: "text.line.first.and.arrowtriangle.forward")
                }
                .help("Run macros")
                .popover(isPresented: $showMacroPopover) {
                    MacroListView(macroStore: macroStore) { macro in
                        showMacroPopover = false
                        runMacro(macro) { data in
                            try? connection.send(data)
                        }
                    }
                }

                Menu {
                    Button("XMODEM Send File...") {
                        showXmodemSendPanel = true
                    }
                    Button("XMODEM Receive File...") {
                        showXmodemReceivePanel = true
                    }
                } label: {
                    Label("XMODEM", systemImage: "arrow.left.arrow.right")
                }
                .help("XMODEM file transfer")
                .disabled(!xmodemTransferIdle)

                // Script controls
                Button(action: { showScriptFilePicker = true }) {
                    Label("Run Script", systemImage: scriptIsActive ? "play.circle.fill" : "play.fill")
                }
                .help("Run a Python script")
                .disabled(!scriptIdle || !xmodemTransferIdle)
                .tint(scriptTint)

                if scriptServer.scriptState == .running {
                    Button(action: { scriptEngine.pause() }) {
                        Label("Pause", systemImage: "pause.fill")
                    }
                    .help("Pause script execution")
                    .tint(scriptTint)
                }

                if scriptServer.scriptState == .paused {
                    Button(action: { scriptEngine.resume() }) {
                        Label("Resume", systemImage: "play.fill")
                    }
                    .help("Resume script execution")
                    .tint(scriptTint)

                    Button(action: { scriptEngine.step() }) {
                        Label("Step", systemImage: "forward.frame.fill")
                    }
                    .help("Execute one command then pause")
                    .tint(scriptTint)
                }

                if scriptServer.scriptState == .running || scriptServer.scriptState == .paused {
                    Button(action: { scriptEngine.stop() }) {
                        Label("Stop", systemImage: "stop.fill")
                    }
                    .help("Stop script execution")
                    .tint(scriptTint)
                }

                Button(action: { showScriptOutput.toggle() }) {
                    Label("Script Output",
                          systemImage: showScriptOutput ? "text.below.photo.fill" : "text.below.photo")
                }
                .help("Toggle script output panel")
                .tint(scriptIsActive ? scriptTint : nil)
            }
        }
        .focusedSceneValue(\.sendFunction) { [weak connection] data in
            try? connection?.send(data)
        }
        .overlay(alignment: .center) {
            if !xmodemTransferIdle {
                XmodemProgressView(transfer: xmodemTransfer)
            }
        }
        .fileImporter(isPresented: $showXmodemSendPanel, allowedContentTypes: [.data]) { result in
            if case .success(let url) = result {
                startXmodemSend(url)
            }
        }
        .fileExporter(isPresented: $showXmodemReceivePanel,
                      document: XmodemReceiveDocument(),
                      contentType: .data,
                      defaultFilename: "received.bin") { result in
            if case .success(let url) = result {
                startXmodemReceive(url)
            }
        }
        .fileImporter(isPresented: $showScriptFilePicker, allowedContentTypes: [.pythonScript, .data]) { result in
            if case .success(let url) = result {
                startScript(url)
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
        .alert("Script Breakpoint", isPresented: .init(
            get: { scriptServer.breakpointMessage != nil },
            set: { if !$0 { scriptServer.breakpointMessage = nil } }
        )) {
            Button("Continue") { scriptEngine.resume() }
            Button("Abort", role: .destructive) { scriptEngine.stop() }
        } message: {
            Text(scriptServer.breakpointMessage ?? "")
        }
        .onAppear {
            decoderEngine.configure(with: decoderStore)
            // Wire up scripting bridge
            scriptServer.connection = connection
            scriptServer.receiveBuffer = receiveBuffer
            scriptServer.hexStore = hexStore
            connection.dataObservers.append { [weak receiveBuffer] data in
                receiveBuffer?.feed(data)
            }
            scriptServer.start()
        }
        .onDisappear {
            reconnectTask?.cancel()
            sendFileTask?.cancel()
            scriptEngine.stop()
            scriptServer.stop()
            connection.disconnect()
            logger?.stop()
            decoderEngine.resetDecoders()
        }
        .onReceive(Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()) { _ in
            if connection.isConnected {
                modemStatus = connection.modemStatus()
            }
        }
    }

    private var serialTerminal: some View {
        SerialTerminalView(
            connection: connection,
            logger: logger,
            hexStore: hexStore,
            decoderEngine: decoderEngine
        ) { error in
            handleDisconnect(error: error)
        }
    }

    // MARK: - Status Bar

    private var statusBar: some View {
        HStack(spacing: 12) {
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

            Divider()
                .frame(height: 12)

            // TX/RX byte counts
            Text("TX: \(formatBytes(connection.bytesSent))")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)

            Text("RX: \(formatBytes(connection.bytesReceived))")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)

            Divider()
                .frame(height: 12)

            // Modem signal LEDs
            HStack(spacing: 6) {
                signalLED("CTS", active: modemStatus.cts)
                signalLED("DSR", active: modemStatus.dsr)
                signalLED("DCD", active: modemStatus.dcd)
            }

            Spacer()

            // File send progress
            if isSendingFile {
                Text("Sending \(sendFileProgress)/\(sendFileTotal) lines…")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }

            // Connection state indicator
            if reconnectAttempt > 0 {
                Label("Reconnecting… (#\(reconnectAttempt))", systemImage: "arrow.counterclockwise")
                    .font(.caption)
                    .foregroundStyle(.orange)
            } else if !connection.isConnected {
                Label("Disconnected", systemImage: "xmark.circle")
                    .font(.caption)
                    .foregroundStyle(.red)
            }

            // Hex byte count
            if showHexView {
                Text("\(hexStore.totalByteCount) bytes")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            // Script state indicator
            if scriptServer.clientConnected {
                Label("Script", systemImage: "bolt.fill")
                    .font(.caption)
                    .foregroundStyle(.green)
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

    private func signalLED(_ label: String, active: Bool) -> some View {
        HStack(spacing: 2) {
            Circle()
                .fill(active ? Color.green : Color.gray.opacity(0.4))
                .frame(width: 8, height: 8)
            Text(label)
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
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

    private func formatBytes(_ count: Int) -> String {
        if count < 1024 { return "\(count)" }
        if count < 1024 * 1024 { return String(format: "%.1fK", Double(count) / 1024.0) }
        return String(format: "%.1fM", Double(count) / (1024.0 * 1024.0))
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
        guard connection.isConnected else {
            connectionError = "Not connected"
            return
        }
        connection.sendBreak()
    }

    private func openSendFilePanel() {
        guard connection.isConnected else {
            connectionError = "Not connected"
            return
        }
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.plainText, .data]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        if panel.runModal() == .OK, let url = panel.url {
            sendFile(url)
        }
    }

    private func sendFile(_ url: URL) {
        guard let content = try? String(contentsOf: url, encoding: .utf8) else {
            connectionError = "Could not read file"
            return
        }

        let lines = content.components(separatedBy: .newlines)
        isSendingFile = true
        sendFileTotal = lines.count
        sendFileProgress = 0

        sendFileTask = Task {
            for (index, line) in lines.enumerated() {
                guard !Task.isCancelled else { break }
                if let data = (line + "\r\n").data(using: .utf8) {
                    try? connection.send(data)
                }
                sendFileProgress = index + 1
                try? await Task.sleep(for: .milliseconds(50))
            }
            isSendingFile = false
        }
    }

    private func toggleConnectionState() {
        if connection.isConnected {
            // Cancel auto-reconnect so it doesn't immediately reconnect
            reconnectTask?.cancel()
            reconnectAttempt = 0
            // Cancel any in-progress file send
            sendFileTask?.cancel()
            isSendingFile = false
            connection.disconnect()
        } else {
            do {
                try connection.connect()
                connectionError = nil
            } catch {
                connectionError = error.localizedDescription
            }
        }
    }

    private func toggleAutoReconnect() {
        autoReconnect.toggle()
        if !autoReconnect {
            reconnectTask?.cancel()
            reconnectAttempt = 0
        }
    }

    private func handleDisconnect(error: Error?) {
        if let error {
            connectionError = error.localizedDescription
        }

        decoderEngine.resetDecoders()

        if autoReconnect && reconnectAttempt == 0 {
            startReconnecting()
        }
    }

    private func startReconnecting() {
        reconnectTask?.cancel()
        reconnectAttempt = 1

        reconnectTask = Task {
            while !Task.isCancelled && autoReconnect {
                let delay = min(pow(2.0, Double(reconnectAttempt - 1)), 10.0)
                try? await Task.sleep(for: .seconds(delay))

                guard !Task.isCancelled && autoReconnect else { break }

                connection.disconnect()
                do {
                    try connection.connect()
                    reconnectAttempt = 0
                    connectionError = nil
                    return
                } catch {
                    reconnectAttempt += 1
                }
            }
            reconnectAttempt = 0
        }
    }

    private var scriptIsActive: Bool {
        scriptServer.scriptState == .running || scriptServer.scriptState == .paused
    }

    private var scriptTint: Color? {
        switch scriptServer.scriptState {
        case .running: return .green
        case .paused: return .orange
        default: return nil
        }
    }

    private var scriptIdle: Bool {
        if case .idle = scriptEngine.state { return true }
        if case .finished = scriptEngine.state { return true }
        if case .failed = scriptEngine.state { return true }
        return false
    }

    private func startScript(_ url: URL) {
        guard url.startAccessingSecurityScopedResource() else { return }
        defer { url.stopAccessingSecurityScopedResource() }

        // Reset engine if a previous script finished
        if case .finished = scriptEngine.state { scriptEngine.reset() }
        if case .failed = scriptEngine.state { scriptEngine.reset() }

        receiveBuffer.clear()
        showScriptOutput = true
        scriptEngine.runScript(at: url, socketPath: scriptServer.socketPath)
    }

    private var xmodemTransferIdle: Bool {
        if case .idle = xmodemTransfer.state { return true }
        return false
    }

    private func startXmodemSend(_ url: URL) {
        connection.dataInterceptor = { [weak xmodemTransfer] data in
            xmodemTransfer?.feedReceived(data)
        }
        xmodemTransfer.sendFile(url: url) { [weak connection] data in
            try connection?.send(data)
        }
        // Watch for completion to clear interceptor
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch xmodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    private func startXmodemReceive(_ url: URL) {
        connection.dataInterceptor = { [weak xmodemTransfer] data in
            xmodemTransfer?.feedReceived(data)
        }
        xmodemTransfer.receiveFile(to: url) { [weak connection] data in
            try connection?.send(data)
        }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch xmodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}
