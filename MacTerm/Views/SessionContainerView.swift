import SwiftUI

/// Container view for a serial session that provides:
/// - Terminal view (main area)
/// - Optional hex view (split pane)
/// - Status bar with connection info, byte counters, and modem signals
/// - Toolbar for logging, hex toggle, send file, send break, auto-reconnect
struct SessionContainerView: View {
    let config: SessionConfig
    @ObservedObject var macroStore: MacroStore
    @EnvironmentObject private var sessionStore: SessionStore
    @StateObject private var connection: SerialConnection
    @StateObject private var hexStore = HexDataStore()
    @StateObject private var decoderEngine = DecoderEngine()
    @StateObject private var decoderStore = DecoderStore()
    @State private var showHexView = false
    @State private var showDecoderView = false
    @State private var hexOnlyMode = false
    @State private var isLogging = false
    @State private var logger: SessionLogger?
    @State private var decoderCompanion: CompanionLogger?
    @State private var hexCompanion: CompanionLogger?
    @State private var decoderHTMLCompanion: CompanionLogger?
    @State private var hexHTMLCompanion: CompanionLogger?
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

    // YMODEM transfer state
    @StateObject private var ymodemTransfer = YmodemTransfer()
    @State private var showYmodemSendPanel = false
    @State private var showYmodemReceiveFolder = false

    // ZMODEM transfer state
    @StateObject private var zmodemTransfer = ZmodemTransfer()
    @State private var showZmodemSendPanel = false
    @State private var showZmodemReceiveFolder = false

    // Script bridge state
    @StateObject private var scriptServer: ScriptServer
    @StateObject private var scriptEngine: ScriptEngine
    @StateObject private var receiveBuffer = ScriptReceiveBuffer()
    @State private var showScriptPanel = false

    // Remote connection indicator (debounced)
    @State private var remoteIndicatorVisible = false
    @State private var remoteHideTask: Task<Void, Never>?
    @State private var scriptPanelHeight: CGFloat = 250

    // Observer tokens for companion loggers
    @State private var hexObserverToken: UUID?
    @State private var decoderObserverToken: UUID?

    // Session HTML log (ANSI-to-HTML)
    @State private var sessionHTMLCompanion: CompanionLogger?
    @State private var ansiConverter: ANSIHTMLConverter?

    // Drag-and-drop state
    @State private var isDropTargeted = false
    @State private var pendingDropURL: URL?
    @State private var showDropMethodPicker = false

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
        let _ = wireUpSessionIfNeeded()
        contentWithFocusedValues
            .confirmationDialog(
                "Send \"\(pendingDropURL?.lastPathComponent ?? "File")\"",
                isPresented: $showDropMethodPicker,
                titleVisibility: .visible
            ) {
                Button("Send as Text (Line by Line)") {
                    if let url = pendingDropURL { sendFile(url) }
                }
                Button("Send Raw Bytes") {
                    if let url = pendingDropURL { sendRawFile(url) }
                }
                Button("XMODEM") {
                    if let url = pendingDropURL { startXmodemSend(url) }
                }
                Button("YMODEM") {
                    if let url = pendingDropURL { startYmodemSend(url) }
                }
                Button("ZMODEM") {
                    if let url = pendingDropURL { startZmodemSend(url) }
                }
                Button("Cancel", role: .cancel) { pendingDropURL = nil }
            } message: {
                Text("This file appears to contain binary data. Choose a transfer method.")
            }
            .overlay(alignment: .center) {
                if !xmodemTransferIdle {
                    XmodemProgressView(transfer: xmodemTransfer)
                } else if !ymodemTransferIdle {
                    TransferProgressView(protocol: "YMODEM",
                                         direction: ymodemTransfer.direction == .send ? "Send" : "Receive",
                                         progress: ymodemTransfer.progress,
                                         detail: "Block \(ymodemTransfer.blockNumber)/\(ymodemTransfer.totalBlocks)",
                                         fileName: ymodemTransfer.currentFileName,
                                         state: ymodemTransferState,
                                         onCancel: { ymodemTransfer.cancel() },
                                         onDismiss: { ymodemTransfer.reset() })
                } else if !zmodemTransferIdle {
                    TransferProgressView(protocol: "ZMODEM",
                                         direction: zmodemTransfer.direction == .send ? "Send" : "Receive",
                                         progress: zmodemTransfer.progress,
                                         detail: "\(formatTransferBytes(zmodemTransfer.bytesTransferred)) / \(formatTransferBytes(zmodemTransfer.totalBytes))",
                                         fileName: zmodemTransfer.currentFileName,
                                         state: zmodemTransferState,
                                         onCancel: { zmodemTransfer.cancel() },
                                         onDismiss: { zmodemTransfer.reset() })
                }
            }
            .modifier(SessionSheets(
                showXmodemSendPanel: $showXmodemSendPanel,
                showXmodemReceivePanel: $showXmodemReceivePanel,
                showYmodemSendPanel: $showYmodemSendPanel,
                showYmodemReceiveFolder: $showYmodemReceiveFolder,
                showZmodemSendPanel: $showZmodemSendPanel,
                showZmodemReceiveFolder: $showZmodemReceiveFolder,
                startXmodemSend: startXmodemSend,
                startXmodemReceive: startXmodemReceive,
                startYmodemSend: startYmodemSend,
                startYmodemReceive: startYmodemReceive,
                startZmodemSend: startZmodemSend,
                startZmodemReceive: startZmodemReceive
            ))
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
            .onAppear { wireUpSessionIfNeeded() }
            .onDisappear {
                reconnectTask?.cancel()
                sendFileTask?.cancel()
                scriptEngine.stop()
                // Don't stop ScriptServer here — @StateObject may be reused across
                // state restoration cycles. Let deinit handle cleanup instead.
                connection.disconnect()
                stopCompanionLoggers()
                logger?.stop()
                decoderEngine.resetDecoders()
            }
            .onReceive(Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()) { _ in
                if connection.isConnected {
                    modemStatus = connection.modemStatus()
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: .runMacroShortcut)) { note in
                guard let digit = note.object as? Int,
                      let macro = macroStore.macroForShortcut(digit) else { return }
                runMacro(macro) { data in
                    try? connection.send(data)
                }
            }
    }

    // MARK: - Focused Values

    /// Wires up ScriptServer, DecoderEngine, and data observers.
    /// Called from body and .onAppear — ScriptServer.isRunning guards against duplicate setup.
    private func wireUpSessionIfNeeded() {
        // Update socket path in case @StateObject reused a server from a previous session
        let expectedPath = "/tmp/macterm-\(config.id.uuidString).sock"
        if scriptServer.socketPath != expectedPath {
            scriptServer.stop()
            scriptServer.socketPath = expectedPath
        }
        guard !scriptServer.isRunning else { return }
        decoderEngine.configure(with: decoderStore)
        scriptServer.connection = connection
        scriptServer.receiveBuffer = receiveBuffer
        scriptServer.hexStore = hexStore
        scriptServer.decoderEngine = decoderEngine
        scriptServer.decoderStore = decoderStore
        scriptServer.sessionConfig = config
        scriptServer.localEcho = TerminalAppearance.shared.localEcho
        scriptServer.onLogStateChanged = { isOn, url, format in
            handleExternalLogStateChange(isOn: isOn, url: url, format: format)
        }
        connection.dataObservers.append { [weak receiveBuffer] data in
            receiveBuffer?.feed(data)
        }
        scriptServer.start()
    }

    private var contentWithFocusedValues: some View {
        mainContent
            .overlay {
                if isDropTargeted {
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(Color.accentColor, lineWidth: 3)
                        .padding(2)
                }
            }
            .onDrop(of: [.fileURL], isTargeted: $isDropTargeted, perform: handleDrop)
            .toolbar { toolbarContent }
            .focusedSceneValue(\.sendFunction) { [weak connection] data in
                try? connection?.send(data)
            }
            .focusedSceneValue(\.toggleHexView, ToggleFocusedAction(isOn: showHexView, toggle: toggleHexView))
            .focusedSceneValue(\.toggleDecoderView, ToggleFocusedAction(isOn: showDecoderView, toggle: toggleDecoderView))
            .focusedSceneValue(\.reconnect, toggleConnectionState)
            .focusedSceneValue(\.sendBreak, sendBreak)
            .focusedSceneValue(\.sendFile, openSendFilePanel)
            .focusedSceneValue(\.toggleLogging, ToggleFocusedAction(isOn: isLogging, toggle: toggleLogging))
            .focusedSceneValue(\.toggleScriptPanel, ToggleFocusedAction(isOn: showScriptPanel, toggle: { showScriptPanel.toggle() }))
            .focusedSceneValue(\.isSessionConnected, connection.isConnected)
            .focusedSceneValue(\.toggleAutoReconnect, ToggleFocusedAction(isOn: autoReconnect, toggle: toggleAutoReconnect))
            .focusedSceneValue(\.fileTransfer, handleFileTransfer)
            .focusedSceneValue(\.isTransferIdle, allTransfersIdle)
    }

    private func handleFileTransfer(_ action: FileTransferAction) {
        switch action {
        case .xmodemSend: showXmodemSendPanel = true
        case .xmodemReceive: showXmodemReceivePanel = true
        case .ymodemSend: showYmodemSendPanel = true
        case .ymodemReceive: showYmodemReceiveFolder = true
        case .zmodemSend: showZmodemSendPanel = true
        case .zmodemReceive: showZmodemReceiveFolder = true
        }
    }

    // MARK: - Main Content

    private var mainContent: some View {
        VStack(spacing: 0) {
            if hexOnlyMode {
                ResizablePaneLayout(panes: [
                    .pane(id: "hex", collapsible: false, minWidth: 200, weight: 3) {
                        HexView(store: hexStore)
                    },
                    .pane(id: "decoder", visible: $showDecoderView, minWidth: 150, weight: 2) {
                        DecoderView(engine: decoderEngine, store: decoderStore)
                    },
                ])
            } else {
                ResizablePaneLayout(panes: [
                    .pane(id: "terminal", collapsible: false, minWidth: 200, weight: 3) {
                        serialTerminal
                    },
                    .pane(id: "hex", visible: $showHexView, minWidth: 150, weight: 2) {
                        HexView(store: hexStore)
                    },
                    .pane(id: "decoder", visible: $showDecoderView, minWidth: 150, weight: 2) {
                        DecoderView(engine: decoderEngine, store: decoderStore)
                    },
                ])
            }

            if showScriptPanel {
                // Draggable splitter handle
                Rectangle()
                    .fill(Color(nsColor: .separatorColor))
                    .frame(height: 1)
                HStack {
                    Spacer()
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(Color.secondary.opacity(0.5))
                        .frame(width: 36, height: 3)
                    Spacer()
                }
                .frame(height: 8)
                .background(.bar)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 1)
                        .onChanged { value in
                            let newHeight = scriptPanelHeight - value.translation.height
                            scriptPanelHeight = min(max(newHeight, 80), 600)
                        }
                )
                .onHover { hovering in
                    if hovering {
                        NSCursor.resizeUpDown.push()
                    } else {
                        NSCursor.pop()
                    }
                }

                ScriptPanelView(
                    server: scriptServer,
                    engine: scriptEngine,
                    receiveBuffer: receiveBuffer,
                    allTransfersIdle: allTransfersIdle
                )
                .frame(height: scriptPanelHeight)
            }

            Divider()
            statusBar
        }
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        ToolbarItemGroup(placement: .automatic) {
            Button(action: toggleHexView) {
                Label("Hex View", systemImage: showHexView ? "number.square.fill" : "number.square")
            }
            .help("Toggle hex byte display")
            .disabled(hexOnlyMode)

            Button(action: toggleHexOnlyMode) {
                Label("Hex Only", systemImage: hexOnlyMode ? "rectangle.fill" : "rectangle.split.2x1")
            }
            .help(hexOnlyMode ? "Show terminal + hex" : "Hex view only (no terminal)")

            Button(action: toggleDecoderView) {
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
                Section("XMODEM") {
                    Button("XMODEM Send...") {
                        showXmodemSendPanel = true
                    }
                    Button("XMODEM Receive...") {
                        showXmodemReceivePanel = true
                    }
                }
                Section("YMODEM") {
                    Button("YMODEM Send...") {
                        showYmodemSendPanel = true
                    }
                    Button("YMODEM Receive...") {
                        showYmodemReceiveFolder = true
                    }
                }
                Section("ZMODEM") {
                    Button("ZMODEM Send...") {
                        showZmodemSendPanel = true
                    }
                    Button("ZMODEM Receive...") {
                        showZmodemReceiveFolder = true
                    }
                }
            } label: {
                Label("File Transfer", systemImage: "arrow.left.arrow.right")
            }
            .help("File transfer (XMODEM/YMODEM/ZMODEM)")
            .disabled(!allTransfersIdle)

            Button(action: { showScriptPanel.toggle() }) {
                Label("Script", systemImage: showScriptPanel ? "applescript.fill" : "applescript")
            }
            .help("Toggle script panel")
            .tint(scriptIsActive ? scriptTint : nil)
        }
    }

    private var serialTerminal: some View {
        SerialTerminalView(
            connection: connection,
            logger: logger,
            hexStore: hexStore,
            decoderEngine: decoderEngine,
            sessionHTMLLogger: sessionHTMLCompanion,
            ansiConverter: ansiConverter,
            onDisconnected: { error in
                handleDisconnect(error: error)
            },
            onTitleChanged: { title in
                sessionStore.setTerminalTitle(title, for: config.id)
            }
        )
        .overlay(alignment: .topTrailing) {
            if remoteIndicatorVisible {
                Label("Remote", systemImage: "antenna.radiowaves.left.and.right")
                    .font(.caption2)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(.green.opacity(0.2))
                    .foregroundStyle(.green)
                    .clipShape(RoundedRectangle(cornerRadius: 4))
                    .padding(6)
                    .transition(.opacity)
            }
        }
        .overlay {
            if remoteIndicatorVisible {
                RoundedRectangle(cornerRadius: 4)
                    .strokeBorder(.green.opacity(0.5), lineWidth: 2)
            }
        }
        .animation(.easeInOut(duration: 0.3), value: remoteIndicatorVisible)
        .onChange(of: scriptServer.clientConnected) { connected in
            if connected {
                remoteIndicatorVisible = true
                remoteHideTask?.cancel()
            } else {
                remoteHideTask?.cancel()
                remoteHideTask = Task {
                    try? await Task.sleep(nanoseconds: 3_000_000_000)
                    if !Task.isCancelled {
                        remoteIndicatorVisible = false
                    }
                }
            }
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
        withAnimation(.easeInOut(duration: 0.15)) {
            showHexView.toggle()
        }
        // NSTableView uses rawDataObservers, not @Published lines — keep isViewVisible false
        // to prevent objectWillChange from triggering SwiftUI re-evaluation
        hexStore.isViewVisible = false
    }

    private func toggleHexOnlyMode() {
        hexOnlyMode.toggle()
        hexStore.isViewVisible = false
        if hexOnlyMode {
            // Wire data directly to hex/logger/decoder, bypassing terminal feed
            connection.onDataReceived = { [weak hexStore, weak decoderEngine, weak logger, weak sessionHTMLCompanion, weak ansiConverter] data in
                decoderEngine?.processData(data, direction: .rx)
                logger?.log(data)
                hexStore?.appendRX(data)
                if let converter = ansiConverter, let htmlLog = sessionHTMLCompanion {
                    htmlLog.logRaw(converter.convert(data))
                }
            }
        } else {
            // Clear so the terminal view can re-set it when it appears
            connection.onDataReceived = nil
        }
    }

    private func toggleDecoderView() {
        withAnimation(.easeInOut(duration: 0.15)) {
            showDecoderView.toggle()
        }
        decoderEngine.ansiInjectionActive = showDecoderView
        decoderEngine.isViewVisible = showDecoderView
    }

    private func toggleLogging() {
        if isLogging {
            stopCompanionLoggers()
            logger?.stop()
            logger = nil
            scriptServer.sessionLogger = nil
            isLogging = false
        } else {
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.plainText]
            panel.nameFieldStringValue = "\(config.name)-\(formattedDate()).log"

            let timestampCheck = NSButton(checkboxWithTitle: "Include timestamps", target: nil, action: nil)
            timestampCheck.state = .on
            let htmlCheck = NSButton(checkboxWithTitle: "Include HTML color logs", target: nil, action: nil)
            htmlCheck.state = .on
            let companionCheck = NSButton(checkboxWithTitle: "Include companion logs (hex/decoder)", target: nil, action: nil)
            companionCheck.state = .on
            let stack = NSStackView(views: [timestampCheck, htmlCheck, companionCheck])
            stack.orientation = .vertical
            stack.alignment = .leading
            stack.edgeInsets = NSEdgeInsets(top: 8, left: 0, bottom: 8, right: 0)
            panel.accessoryView = stack

            if panel.runModal() == .OK, let url = panel.url {
                let format: LogFormat = timestampCheck.state == .on ? .timestamped : .raw
                let newLogger = SessionLogger(fileURL: url, format: format)
                do {
                    try newLogger.start()
                    logger = newLogger
                    scriptServer.sessionLogger = newLogger
                    startCompanionLoggers(baseURL: url, includeHTML: htmlCheck.state == .on, includeCompanion: companionCheck.state == .on)
                    isLogging = true
                } catch {
                    connectionError = "Failed to start logging: \(error.localizedDescription)"
                }
            }
        }
    }

    /// Called from ScriptServer when CLI starts/stops logging externally.
    private func handleExternalLogStateChange(isOn: Bool, url: URL?, format: LogFormat?) {
        if isOn, let url = url {
            // CLI started logging — sync our state
            stopCompanionLoggers()
            logger?.stop()
            logger = scriptServer.sessionLogger
            startCompanionLoggers(baseURL: url)
            isLogging = true
        } else {
            // CLI stopped logging — sync our state
            stopCompanionLoggers()
            logger = nil
            isLogging = false
        }
    }

    private func startCompanionLoggers(baseURL: URL, includeHTML: Bool = true, includeCompanion: Bool = true) {
        if includeCompanion {
            // Decoder companion (plain text)
            let dURL = CompanionLogger.companionURL(baseURL, suffix: "decoder")
            let dLog = CompanionLogger(fileURL: dURL)
            try? dLog.start(header: CompanionLogger.makeHeader("Decoder"))
            decoderCompanion = dLog

            // Decoder companion (HTML)
            var dhLog: CompanionLogger?
            if includeHTML {
                let dhURL = CompanionLogger.companionURL(baseURL, suffix: "decoder", ext: "html")
                let log = CompanionLogger(fileURL: dhURL)
                try? log.start(header: CompanionLogger.htmlHeader("Decoder"))
                decoderHTMLCompanion = log
                dhLog = log
            }

            let dToken = UUID()
            decoderObserverToken = dToken
            decoderEngine.messagesDecodedObservers[dToken] = { [weak dLog, weak dhLog] messages in
                for msg in messages {
                    dLog?.log(CompanionLogger.formatDecoderMessage(msg))
                    dhLog?.log(CompanionLogger.formatDecoderMessageHTML(msg))
                }
            }

            // Hex companion (plain text)
            let hURL = CompanionLogger.companionURL(baseURL, suffix: "hex")
            let hLog = CompanionLogger(fileURL: hURL)
            try? hLog.start(header: CompanionLogger.makeHeader("Hex"))
            hexCompanion = hLog

            // Hex companion (HTML)
            var hhLog: CompanionLogger?
            if includeHTML {
                let hhURL = CompanionLogger.companionURL(baseURL, suffix: "hex", ext: "html")
                let log = CompanionLogger(fileURL: hhURL)
                try? log.start(header: CompanionLogger.htmlHeader("Hex"))
                hexHTMLCompanion = log
                hhLog = log
            }

            let hToken = UUID()
            hexObserverToken = hToken
            hexStore.linesFlushedObservers[hToken] = { [weak hLog, weak hhLog] lines in
                for line in lines {
                    hLog?.log(line.fullString)
                    hhLog?.log(CompanionLogger.formatHexLineHTML(line))
                }
            }
        }

        // Session HTML companion (ANSI-to-HTML)
        if includeHTML {
            let shURL = CompanionLogger.companionURL(baseURL, suffix: "session", ext: "html")
            let shLog = CompanionLogger(fileURL: shURL)
            try? shLog.start(header: CompanionLogger.sessionHtmlHeader("Session"))
            sessionHTMLCompanion = shLog
            ansiConverter = ANSIHTMLConverter()
        }
    }

    private func stopCompanionLoggers() {
        if let token = decoderObserverToken {
            decoderEngine.messagesDecodedObservers.removeValue(forKey: token)
            decoderObserverToken = nil
        }
        if let token = hexObserverToken {
            hexStore.linesFlushedObservers.removeValue(forKey: token)
            hexObserverToken = nil
        }
        decoderCompanion?.stop(footer: CompanionLogger.makeFooter("Decoder"))
        hexCompanion?.stop(footer: CompanionLogger.makeFooter("Hex"))
        decoderHTMLCompanion?.stop(footer: CompanionLogger.htmlFooter("Decoder"))
        hexHTMLCompanion?.stop(footer: CompanionLogger.htmlFooter("Hex"))
        // Flush ANSI converter and close session HTML companion
        if let converter = ansiConverter, let shLog = sessionHTMLCompanion {
            shLog.logRaw(converter.flush())
            shLog.stop(footer: CompanionLogger.htmlFooter("Session"))
        }
        decoderCompanion = nil
        hexCompanion = nil
        decoderHTMLCompanion = nil
        hexHTMLCompanion = nil
        sessionHTMLCompanion = nil
        ansiConverter = nil
    }

    private func sendBreak() {
        guard connection.isConnected else {
            connectionError = "Not connected"
            return
        }
        connection.sendBreak()
    }

    private func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        guard !isSendingFile, allTransfersIdle, connection.isConnected else { return false }
        guard let provider = providers.first else { return false }
        _ = provider.loadObject(ofClass: URL.self) { url, _ in
            guard let url else { return }
            // Perform the binary check on the background callback thread while
            // the NSItemProvider still holds access to the file URL.
            let binary = isFileBinary(at: url)
            DispatchQueue.main.async {
                if binary {
                    self.pendingDropURL = url
                    self.showDropMethodPicker = true
                } else {
                    self.sendFile(url)
                }
            }
        }
        return true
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
            if isFileBinary(at: url) {
                pendingDropURL = url
                showDropMethodPicker = true
            } else {
                sendFile(url)
            }
        }
    }

    private func sendFile(_ url: URL) {
        guard let content = try? String(contentsOf: url, encoding: .utf8) else {
            // UTF-8 read failed — fall back to the method picker instead of erroring
            pendingDropURL = url
            showDropMethodPicker = true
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

    /// Sends raw binary data from `url` in 256-byte chunks with a 10 ms inter-chunk delay.
    private func sendRawFile(_ url: URL) {
        guard let data = try? Data(contentsOf: url) else {
            connectionError = "Could not read file"
            return
        }

        let chunkSize = 256
        var chunks: [Data] = []
        var offset = 0
        while offset < data.count {
            let end = min(offset + chunkSize, data.count)
            chunks.append(data[offset..<end])
            offset = end
        }
        // A zero-byte file produces no chunks; treat as a no-op.
        guard !chunks.isEmpty else { return }

        isSendingFile = true
        sendFileTotal = chunks.count
        sendFileProgress = 0

        sendFileTask = Task {
            for (index, chunk) in chunks.enumerated() {
                guard !Task.isCancelled else { break }
                try? connection.send(Data(chunk))
                sendFileProgress = index + 1
                if index < chunks.count - 1 {
                    try? await Task.sleep(for: .milliseconds(10))
                }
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

    private var xmodemTransferIdle: Bool {
        if case .idle = xmodemTransfer.state { return true }
        return false
    }

    private var ymodemTransferIdle: Bool {
        if case .idle = ymodemTransfer.state { return true }
        return false
    }

    private var zmodemTransferIdle: Bool {
        if case .idle = zmodemTransfer.state { return true }
        return false
    }

    private var allTransfersIdle: Bool {
        xmodemTransferIdle && ymodemTransferIdle && zmodemTransferIdle
    }

    private var ymodemTransferState: TransferProgressState {
        switch ymodemTransfer.state {
        case .idle: return .idle
        case .sending, .receiving: return .active
        case .completed: return .completed
        case .failed(let msg): return .failed(msg)
        case .cancelled: return .cancelled
        }
    }

    private var zmodemTransferState: TransferProgressState {
        switch zmodemTransfer.state {
        case .idle: return .idle
        case .sending, .receiving: return .active
        case .completed: return .completed
        case .failed(let msg): return .failed(msg)
        case .cancelled: return .cancelled
        }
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

    // MARK: - YMODEM Transfer

    private func startYmodemSend(_ url: URL) {
        connection.dataInterceptor = { [weak ymodemTransfer] data in
            ymodemTransfer?.feedReceived(data)
        }
        ymodemTransfer.sendFile(url: url) { [weak connection] data in
            try connection?.send(data)
        }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch ymodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    private func startYmodemReceive(_ url: URL) {
        connection.dataInterceptor = { [weak ymodemTransfer] data in
            ymodemTransfer?.feedReceived(data)
        }
        ymodemTransfer.receiveFile(to: url) { [weak connection] data in
            try connection?.send(data)
        }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch ymodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    // MARK: - ZMODEM Transfer

    private func startZmodemSend(_ url: URL) {
        connection.dataInterceptor = { [weak zmodemTransfer] data in
            zmodemTransfer?.feedReceived(data)
        }
        zmodemTransfer.sendFile(url: url) { [weak connection] data in
            try connection?.send(data)
        }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch zmodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    private func startZmodemReceive(_ url: URL) {
        connection.dataInterceptor = { [weak zmodemTransfer] data in
            zmodemTransfer?.feedReceived(data)
        }
        zmodemTransfer.receiveFile(to: url) { [weak connection] data in
            try connection?.send(data)
        }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(200))
                switch zmodemTransfer.state {
                case .sending, .receiving:
                    continue
                default:
                    connection.dataInterceptor = nil
                    return
                }
            }
        }
    }

    private func formatTransferBytes(_ count: Int) -> String {
        if count < 1024 { return "\(count) B" }
        if count < 1024 * 1024 { return String(format: "%.1f KB", Double(count) / 1024.0) }
        return String(format: "%.1f MB", Double(count) / (1024.0 * 1024.0))
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }
}

// MARK: - SessionSheets ViewModifier

/// Extracted file importer/exporter sheets to reduce body complexity.
private struct SessionSheets: ViewModifier {
    @Binding var showXmodemSendPanel: Bool
    @Binding var showXmodemReceivePanel: Bool
    @Binding var showYmodemSendPanel: Bool
    @Binding var showYmodemReceiveFolder: Bool
    @Binding var showZmodemSendPanel: Bool
    @Binding var showZmodemReceiveFolder: Bool
    var startXmodemSend: (URL) -> Void
    var startXmodemReceive: (URL) -> Void
    var startYmodemSend: (URL) -> Void
    var startYmodemReceive: (URL) -> Void
    var startZmodemSend: (URL) -> Void
    var startZmodemReceive: (URL) -> Void

    func body(content: Content) -> some View {
        content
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
            // YMODEM send: pick a file to send
            .fileImporter(isPresented: $showYmodemSendPanel, allowedContentTypes: [.data]) { result in
                if case .success(let url) = result {
                    startYmodemSend(url)
                }
            }
            // YMODEM receive: pick a folder (filename comes from Block 0)
            .fileImporter(isPresented: $showYmodemReceiveFolder, allowedContentTypes: [.folder]) { result in
                if case .success(let url) = result {
                    startYmodemReceive(url)
                }
            }
            // ZMODEM send: pick a file to send
            .fileImporter(isPresented: $showZmodemSendPanel, allowedContentTypes: [.data]) { result in
                if case .success(let url) = result {
                    startZmodemSend(url)
                }
            }
            // ZMODEM receive: pick a folder (filename comes from ZFILE metadata)
            .fileImporter(isPresented: $showZmodemReceiveFolder, allowedContentTypes: [.folder]) { result in
                if case .success(let url) = result {
                    startZmodemReceive(url)
                }
            }
    }
}

// MARK: - File Detection Utilities

/// Returns `true` when the file at `url` cannot be decoded as UTF-8,
/// indicating it contains binary data. Used to route dropped/selected
/// files to the appropriate transfer method.
func isFileBinary(at url: URL) -> Bool {
    guard let data = try? Data(contentsOf: url) else { return true }
    // Null bytes are valid UTF-8 (U+0000) but almost never appear in text files;
    // treat them as a binary indicator before attempting full UTF-8 decode.
    if data.contains(0x00) { return true }
    return String(data: data, encoding: .utf8) == nil
}
