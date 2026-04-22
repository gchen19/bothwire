import SwiftUI
import UniformTypeIdentifiers

/// Container view for a router session that bridges two serial ports.
/// Displays a traffic sniffer log with bidirectional data and status bars.
/// Supports optional Hex View, Decoder View, and session logging (matching SessionContainerView).
struct RouterContainerView: View {
    let config: SessionConfig
    @StateObject private var connectionA: SerialConnection
    @StateObject private var connectionB: SerialConnection
    @StateObject private var engine = RouterEngine()
    @StateObject private var trafficStore = RouterTrafficStore()
    @StateObject private var hexStore = HexDataStore()
    @StateObject private var decoderEngine = DecoderEngine()
    @StateObject private var decoderStore = DecoderStore()
    @State private var connectionError: String?
    @State private var modemStatusA = SerialConnection.ModemStatus()
    @State private var modemStatusB = SerialConnection.ModemStatus()
    @State private var showHexView = false
    @State private var showDecoderView = false
    @State private var isLogging = false
    @State private var logger: SessionLogger?
    @State private var decoderCompanion: CompanionLogger?
    @State private var hexCompanion: CompanionLogger?
    @State private var trafficCompanion: CompanionLogger?
    @State private var decoderHTMLCompanion: CompanionLogger?
    @State private var hexHTMLCompanion: CompanionLogger?
    @State private var trafficHTMLCompanion: CompanionLogger?
    @State private var hexObserverToken: UUID?
    @State private var decoderObserverToken: UUID?

    init(config: SessionConfig) {
        self.config = config
        let rc = config.routerConfig ?? RouterConfig()
        _connectionA = StateObject(wrappedValue: SerialConnection(
            portPath: rc.portA,
            config: rc.configA
        ))
        _connectionB = StateObject(wrappedValue: SerialConnection(
            portPath: rc.portB,
            config: rc.configB
        ))
    }

    var body: some View {
        VStack(spacing: 0) {
            // Alert banner
            if !engine.alerts.isEmpty {
                alertBanner
            }

            // Main content area — traffic log with optional side panes
            ResizablePaneLayout(panes: [
                .pane(id: "traffic", collapsible: false, minWidth: 200, weight: 3) {
                    RouterTrafficLogView(store: trafficStore)
                },
                .pane(id: "hex", visible: $showHexView, minWidth: 150, weight: 2) {
                    HexView(store: hexStore)
                },
                .pane(id: "decoder", visible: $showDecoderView, minWidth: 150, weight: 2) {
                    DecoderView(engine: decoderEngine, store: decoderStore)
                },
            ])

            Divider()

            // Status bars
            statusBar
        }
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
                Button(action: {
                    withAnimation(.easeInOut(duration: 0.15)) { showHexView.toggle() }
                }) {
                    Label("Hex View", systemImage: showHexView ? "number.square.fill" : "number.square")
                }
                .help("Toggle hex byte display")

                Button(action: {
                    withAnimation(.easeInOut(duration: 0.15)) { showDecoderView.toggle() }
                    decoderEngine.ansiInjectionActive = showDecoderView
                }) {
                    Label("Decoder View", systemImage: showDecoderView ? "waveform.circle.fill" : "waveform")
                }
                .help("Toggle protocol decoder pane")

                Button(action: toggleLogging) {
                    Label(isLogging ? "Stop Log" : "Start Log", systemImage: isLogging ? "doc.text.fill" : "doc.text")
                }
                .help(isLogging ? "Stop logging" : "Start logging to file")

                Divider()

                // Route/Pause/Resume
                if engine.state == .routing {
                    Button(action: { engine.pauseRouting() }) {
                        Label("Pause", systemImage: "pause.fill")
                    }
                    .help("Pause routing")
                } else if engine.state == .paused {
                    Button(action: { engine.resumeRouting() }) {
                        Label("Resume", systemImage: "play.fill")
                    }
                    .help("Resume routing")
                } else {
                    Button(action: startRouting) {
                        Label("Route", systemImage: "play.fill")
                    }
                    .help("Start routing")
                    .disabled(!canStartRouting)
                }

                Button(action: { engine.stopRouting() }) {
                    Label("Stop", systemImage: "stop.fill")
                }
                .help("Stop routing")
                .disabled(engine.state == .idle || engine.state == .stopped)

                Divider()

                Button(action: { engine.disconnectBoth(); connectBoth() }) {
                    Label("Reconnect", systemImage: "arrow.counterclockwise")
                }
                .help("Reconnect both ports")
            }
        }
        .focusedSceneValue(\.toggleHexView, ToggleFocusedAction(isOn: showHexView, toggle: {
            withAnimation(.easeInOut(duration: 0.15)) { showHexView.toggle() }
        }))
        .focusedSceneValue(\.toggleDecoderView, ToggleFocusedAction(isOn: showDecoderView, toggle: {
            withAnimation(.easeInOut(duration: 0.15)) { showDecoderView.toggle() }
            decoderEngine.ansiInjectionActive = !showDecoderView
        }))
        .focusedSceneValue(\.toggleLogging, ToggleFocusedAction(isOn: isLogging, toggle: toggleLogging))
        .focusedSceneValue(\.reconnect) { engine.disconnectBoth(); connectBoth() }
        .alert("Connection Error", isPresented: .init(
            get: { connectionError != nil },
            set: { if !$0 { connectionError = nil } }
        )) {
            Button("OK") { connectionError = nil }
        } message: {
            Text(connectionError ?? "")
        }
        .onAppear {
            engine.configure(connectionA: connectionA, connectionB: connectionB)
            engine.trafficStore = trafficStore
            decoderEngine.configure(with: decoderStore)

            // Wire data observers on both connections for hex/decoder/logger
            // A-received data → RX (cyan in hex view), B-received data → TX (orange)
            connectionA.dataObservers.append { [weak hexStore, weak decoderEngine, weak logger] data in
                hexStore?.appendRX(data)
                decoderEngine?.processData(data, direction: .rx)
                logger?.log(data)
            }
            connectionB.dataObservers.append { [weak hexStore, weak decoderEngine, weak logger] data in
                hexStore?.appendTX(data)
                decoderEngine?.processData(data, direction: .tx)
                logger?.log(data)
            }

            connectBoth()
            if config.routerConfig?.autoStart == true {
                startRouting()
            }
        }
        .onDisappear {
            engine.disconnectBoth()
            stopCompanionLoggers()
            logger?.stop()
            decoderEngine.resetDecoders()
        }
        .onReceive(Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()) { _ in
            if connectionA.isConnected {
                modemStatusA = connectionA.modemStatus()
            }
            if connectionB.isConnected {
                modemStatusB = connectionB.modemStatus()
            }
        }
    }

    // MARK: - Alert Banner

    private var alertBanner: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(engine.alerts) { alert in
                HStack {
                    Image(systemName: alertIcon(alert.level))
                        .foregroundStyle(alertColor(alert.level))
                    Text(alert.message)
                        .font(.caption)
                    Spacer()
                    Button {
                        engine.alerts.removeAll { $0.id == alert.id }
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Color.yellow.opacity(0.1))
    }

    private func alertIcon(_ level: RouterAlert.AlertLevel) -> String {
        switch level {
        case .info: return "info.circle"
        case .warning: return "exclamationmark.triangle"
        case .error: return "xmark.octagon"
        }
    }

    private func alertColor(_ level: RouterAlert.AlertLevel) -> Color {
        switch level {
        case .info: return .blue
        case .warning: return .orange
        case .error: return .red
        }
    }

    // MARK: - Status Bar

    private var statusBar: some View {
        VStack(spacing: 0) {
            // Port A status
            HStack(spacing: 12) {
                connectionStatus(label: "A", connection: connectionA, config: config.routerConfig?.configA ?? SerialPortConfig(), modem: modemStatusA)
                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 2)

            Divider()

            // Port B status
            HStack(spacing: 12) {
                connectionStatus(label: "B", connection: connectionB, config: config.routerConfig?.configB ?? SerialPortConfig(), modem: modemStatusB)
                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 2)

            Divider()

            // Route status
            HStack(spacing: 12) {
                Label(routeStateLabel, systemImage: routeStateIcon)
                    .font(.caption)
                    .foregroundStyle(routeStateColor)

                Text("A\u{2192}B: \(formatBytes(engine.bytesAtoB))")
                    .font(.caption.monospaced())
                    .foregroundStyle(.blue)

                Text("B\u{2192}A: \(formatBytes(engine.bytesBtoA))")
                    .font(.caption.monospaced())
                    .foregroundStyle(.green)

                if engine.droppedAtoB + engine.droppedBtoA > 0 {
                    Text("Dropped: \(formatBytes(engine.droppedAtoB + engine.droppedBtoA))")
                        .font(.caption.monospaced())
                        .foregroundStyle(.red)
                }

                Spacer()

                if showHexView {
                    Text("\(hexStore.totalByteCount) bytes")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }

                if isLogging {
                    Label("Logging", systemImage: "circle.fill")
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 2)
        }
        .background(.bar)
    }

    private func connectionStatus(label: String, connection: SerialConnection, config: SerialPortConfig, modem: SerialConnection.ModemStatus) -> some View {
        HStack(spacing: 8) {
            Circle()
                .fill(connection.isConnected ? Color.green : Color.red)
                .frame(width: 8, height: 8)

            Text("\(label):")
                .font(.caption.bold())

            Text(connection.portPath.components(separatedBy: "/").last ?? "—")
                .font(.caption)

            Text("\(config.baudRate)")
                .font(.caption)
                .foregroundStyle(.secondary)

            Text(serialParamsString(config))
                .font(.caption)
                .foregroundStyle(.secondary)

            Text("TX:\(formatBytes(connection.bytesSent))")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)

            Text("RX:\(formatBytes(connection.bytesReceived))")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)

            HStack(spacing: 4) {
                signalLED("CTS", active: modem.cts)
                signalLED("DSR", active: modem.dsr)
            }
        }
    }

    private func signalLED(_ label: String, active: Bool) -> some View {
        HStack(spacing: 2) {
            Circle()
                .fill(active ? Color.green : Color.gray.opacity(0.4))
                .frame(width: 6, height: 6)
            Text(label)
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
    }

    // MARK: - Route State Display

    private var routeStateLabel: String {
        switch engine.state {
        case .idle: return "Idle"
        case .routing: return "Active"
        case .paused: return "Paused"
        case .stopped: return "Stopped"
        case .errorA: return "Error (A)"
        case .errorB: return "Error (B)"
        case .errorBoth: return "Error (Both)"
        }
    }

    private var routeStateIcon: String {
        switch engine.state {
        case .idle: return "circle"
        case .routing: return "arrow.left.arrow.right"
        case .paused: return "pause.circle"
        case .stopped: return "stop.circle"
        case .errorA, .errorB, .errorBoth: return "exclamationmark.triangle"
        }
    }

    private var routeStateColor: Color {
        switch engine.state {
        case .idle: return .secondary
        case .routing: return .green
        case .paused: return .yellow
        case .stopped: return .secondary
        case .errorA, .errorB, .errorBoth: return .red
        }
    }

    private var canStartRouting: Bool {
        connectionA.isConnected && connectionB.isConnected
    }

    // MARK: - Actions

    private func connectBoth() {
        do {
            try engine.connectBoth()
        } catch {
            connectionError = error.localizedDescription
        }
    }

    private func startRouting() {
        if !connectionA.isConnected || !connectionB.isConnected {
            connectBoth()
        }
        engine.startRouting()
    }

    private func toggleLogging() {
        if isLogging {
            stopCompanionLoggers()
            logger?.stop()
            logger = nil
            isLogging = false
        } else {
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.plainText]
            panel.nameFieldStringValue = "\(config.name)-\(formattedDate()).log"

            let timestampCheck = NSButton(checkboxWithTitle: "Include timestamps", target: nil, action: nil)
            timestampCheck.state = .on
            let htmlCheck = NSButton(checkboxWithTitle: "Include HTML color logs", target: nil, action: nil)
            htmlCheck.state = .on
            let stack = NSStackView(views: [timestampCheck, htmlCheck])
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
                    startCompanionLoggers(baseURL: url, includeHTML: htmlCheck.state == .on)
                    isLogging = true
                } catch {
                    connectionError = "Failed to start logging: \(error.localizedDescription)"
                }
            }
        }
    }

    private func startCompanionLoggers(baseURL: URL, includeHTML: Bool = true) {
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

        // Traffic companion (plain text)
        let tURL = CompanionLogger.companionURL(baseURL, suffix: "traffic")
        let tLog = CompanionLogger(fileURL: tURL)
        try? tLog.start(header: CompanionLogger.makeHeader("Traffic"))
        trafficCompanion = tLog

        // Traffic companion (HTML)
        var thLog: CompanionLogger?
        if includeHTML {
            let thURL = CompanionLogger.companionURL(baseURL, suffix: "traffic", ext: "html")
            let log = CompanionLogger(fileURL: thURL)
            try? log.start(header: CompanionLogger.htmlHeader("Traffic"))
            trafficHTMLCompanion = log
            thLog = log
        }

        trafficStore.onEntriesFlushed = { [weak tLog, weak thLog] entries in
            for entry in entries {
                tLog?.log(CompanionLogger.formatTrafficEntry(entry))
                thLog?.log(CompanionLogger.formatTrafficEntryHTML(entry))
            }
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
        trafficStore.onEntriesFlushed = nil
        decoderCompanion?.stop(footer: CompanionLogger.makeFooter("Decoder"))
        hexCompanion?.stop(footer: CompanionLogger.makeFooter("Hex"))
        trafficCompanion?.stop(footer: CompanionLogger.makeFooter("Traffic"))
        decoderHTMLCompanion?.stop(footer: CompanionLogger.htmlFooter("Decoder"))
        hexHTMLCompanion?.stop(footer: CompanionLogger.htmlFooter("Hex"))
        trafficHTMLCompanion?.stop(footer: CompanionLogger.htmlFooter("Traffic"))
        decoderCompanion = nil
        hexCompanion = nil
        trafficCompanion = nil
        decoderHTMLCompanion = nil
        hexHTMLCompanion = nil
        trafficHTMLCompanion = nil
    }

    private func formattedDate() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd-HHmmss"
        return f.string(from: Date())
    }

    // MARK: - Formatting

    private func serialParamsString(_ config: SerialPortConfig) -> String {
        let d = "\(config.dataBits.rawValue)"
        let p: String
        switch config.parity {
        case .none: p = "N"
        case .odd: p = "O"
        case .even: p = "E"
        }
        let s = config.stopBits.rawValue
        return "\(d)\(p)\(s)"
    }

    private func formatBytes(_ count: Int) -> String {
        if count < 1024 { return "\(count)" }
        if count < 1024 * 1024 { return String(format: "%.1fK", Double(count) / 1024.0) }
        return String(format: "%.1fM", Double(count) / (1024.0 * 1024.0))
    }
}
