import SwiftUI

/// Container view for a router session that bridges two serial ports.
/// Displays a traffic sniffer log with bidirectional data and status bars.
struct RouterContainerView: View {
    let config: SessionConfig
    @StateObject private var connectionA: SerialConnection
    @StateObject private var connectionB: SerialConnection
    @StateObject private var engine = RouterEngine()
    @StateObject private var trafficStore = RouterTrafficStore()
    @State private var connectionError: String?
    @State private var modemStatusA = SerialConnection.ModemStatus()
    @State private var modemStatusB = SerialConnection.ModemStatus()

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

            // Traffic log (main content)
            RouterTrafficLogView(store: trafficStore)

            Divider()

            // Status bars
            statusBar
        }
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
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
            connectBoth()
            if config.routerConfig?.autoStart == true {
                startRouting()
            }
        }
        .onDisappear {
            engine.disconnectBoth()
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
