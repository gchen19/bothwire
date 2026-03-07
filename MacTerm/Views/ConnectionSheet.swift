import SwiftUI

/// Sheet for creating a new terminal connection.
struct ConnectionSheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var portManager: SerialPortManager
    @ObservedObject var profileStore: ProfileStore

    @State private var connectionType: ConnectionType = .serial
    @State private var name: String = ""

    // Serial fields
    @State private var selectedPort: String = ""
    @State private var baudRate: Int = 115200
    @State private var dataBits: SerialPortConfig.DataBits = .eight
    @State private var stopBits: SerialPortConfig.StopBits = .one
    @State private var parity: SerialPortConfig.Parity = .none
    @State private var flowControlCTS = false
    @State private var flowControlXON = false
    @State private var showAdvancedSerial = false
    @State private var showCustomBaudRate = false
    @State private var customBaudRateText = ""
    @State private var showPortInfo = false
    @State private var portInfo: SerialPortManager.PortInfo?

    // Router fields
    @State private var routerConfig = RouterConfig()

    // Modbus Master fields
    @State private var modbusConfig = ModbusMasterConfig()
    @State private var modbusSelectedPort: String = ""

    // SSH fields
    @State private var host: String = ""
    @State private var port: Int = 22
    @State private var username: String = ""
    @State private var sshIdentityFile: String = ""
    @StateObject private var keyManager = SSHKeyManager()

    var onConnect: (SessionConfig) -> Void

    var body: some View {
        VStack(spacing: 0) {
            // Header
            Text("New Connection")
                .font(.headline)
                .padding()

            Divider()

            Form {
                // Connection type picker
                Picker("Type", selection: $connectionType) {
                    ForEach(ConnectionType.allCases) { type in
                        Label(type.rawValue, systemImage: type.systemImage)
                            .tag(type)
                    }
                }
                .pickerStyle(.segmented)
                .padding(.bottom, 8)

                TextField("Session Name", text: $name)
                    .textFieldStyle(.roundedBorder)

                switch connectionType {
                case .serial:
                    serialFields
                case .ssh:
                    sshFields
                case .shell:
                    Text("Opens your default shell (\(ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh"))")
                        .foregroundStyle(.secondary)
                        .font(.caption)
                case .router:
                    RouterConnectionFields(portManager: portManager, routerConfig: $routerConfig)
                case .modbusMaster:
                    modbusMasterFields
                }
            }
            .padding()

            Divider()

            // Actions
            HStack {
                Button("Cancel") {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)

                Spacer()

                Button("Save & Connect") {
                    connect(saveProfile: true)
                }
                .disabled(!isValid)

                Button("Connect") {
                    connect()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!isValid)
            }
            .padding()
        }
        .frame(width: 500)
        .onAppear {
            portManager.refresh()
            if selectedPort.isEmpty, let first = portManager.availablePorts.first {
                selectedPort = first
            }
        }
        .sheet(isPresented: $showCustomBaudRate) {
            VStack(spacing: 16) {
                Text("Custom Baud Rate")
                    .font(.headline)
                TextField("Baud Rate", text: $customBaudRateText)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 200)
                HStack {
                    Button("Cancel") {
                        showCustomBaudRate = false
                    }
                    .keyboardShortcut(.cancelAction)
                    Spacer()
                    Button("OK") {
                        if let value = Int(customBaudRateText), value > 0 {
                            baudRate = value
                        }
                        showCustomBaudRate = false
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(Int(customBaudRateText) == nil || (Int(customBaudRateText) ?? 0) <= 0)
                }
            }
            .padding()
            .frame(width: 280)
        }
    }

    // MARK: - Serial Fields

    @ViewBuilder
    private var serialFields: some View {
        if portManager.availablePorts.isEmpty {
            HStack {
                Label("No serial devices found. Connect a device and refresh.",
                      systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
                    .font(.caption)
                Spacer()
                Button {
                    portManager.refresh()
                    if let first = portManager.availablePorts.first {
                        selectedPort = first
                    }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .help("Refresh ports")
            }
        } else {
            HStack {
                Picker("Port", selection: $selectedPort) {
                    ForEach(portManager.availablePorts, id: \.self) { port in
                        Text(port).tag(port)
                    }
                }
                Button {
                    portInfo = SerialPortManager.portInfo(for: selectedPort)
                    showPortInfo = true
                } label: {
                    Image(systemName: "info.circle")
                }
                .buttonStyle(.borderless)
                .help("Show port info")
                .disabled(selectedPort.isEmpty)
                .popover(isPresented: $showPortInfo) {
                    portInfoView
                }
                Button {
                    portManager.refresh()
                    if !portManager.availablePorts.contains(selectedPort),
                       let first = portManager.availablePorts.first {
                        selectedPort = first
                    }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .help("Refresh ports")
            }

            Picker("Baud Rate", selection: Binding(
                get: { baudRate },
                set: { newValue in
                    if newValue == -1 {
                        customBaudRateText = String(baudRate)
                        showCustomBaudRate = true
                    } else {
                        baudRate = newValue
                    }
                }
            )) {
                let rates = SerialPortManager.defaultBaudRates
                ForEach(rates, id: \.self) { rate in
                    Text(String(rate)).tag(rate)
                }
                // Show current custom value if not in standard list
                if !rates.contains(baudRate) {
                    Divider()
                    Text("\(baudRate) (custom)").tag(baudRate)
                }
                Divider()
                Text("Custom...").tag(-1)
            }

            Section {
                if showAdvancedSerial {
                    Picker("Data Bits", selection: $dataBits) {
                        ForEach(SerialPortConfig.DataBits.allCases) { bits in
                            Text("\(bits.rawValue)").tag(bits)
                        }
                    }

                    Picker("Stop Bits", selection: $stopBits) {
                        ForEach(SerialPortConfig.StopBits.allCases) { bits in
                            Text(bits.rawValue).tag(bits)
                        }
                    }

                    Picker("Parity", selection: $parity) {
                        ForEach(SerialPortConfig.Parity.allCases) { p in
                            Text(p.rawValue).tag(p)
                        }
                    }

                    HStack {
                        Text("Flow Control")
                        Spacer()
                    }
                    Toggle("CTS (Hardware)", isOn: $flowControlCTS)
                    Toggle("XON/XOFF (Software)", isOn: $flowControlXON)
                }
            } header: {
                Button {
                    withAnimation { showAdvancedSerial.toggle() }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: showAdvancedSerial ? "chevron.down" : "chevron.right")
                            .font(.caption2.weight(.bold))
                            .frame(width: 10)
                        Text("Advanced")
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: - Port Info Popover

    private var portInfoView: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Port Info")
                .font(.headline)

            if let info = portInfo {
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 4) {
                    GridRow {
                        Text("Driver:").foregroundStyle(.secondary)
                        Text(info.inputDriverName ?? "Unknown")
                    }
                    if let rated = info.ratedSpeed {
                        GridRow {
                            Text("Rated Speed:").foregroundStyle(.secondary)
                            Text("\(rated)")
                        }
                    }
                    if let max = info.maximumSpeed {
                        GridRow {
                            Text("Max Speed:").foregroundStyle(.secondary)
                            Text("\(max)")
                        }
                    }
                }
                .font(.system(.body, design: .monospaced))
            } else {
                Text("Could not read port info.")
                    .foregroundStyle(.secondary)
            }
        }
        .padding()
        .frame(minWidth: 250)
    }

    // MARK: - SSH Fields

    @ViewBuilder
    private var sshFields: some View {
        TextField("Host", text: $host)
            .textFieldStyle(.roundedBorder)
        TextField("Username", text: $username)
            .textFieldStyle(.roundedBorder)
        TextField("Port", value: $port, format: .number)
            .textFieldStyle(.roundedBorder)
            .frame(width: 120)
        Picker("Identity File", selection: $sshIdentityFile) {
            Text("Default (ssh-agent)").tag("")
            ForEach(keyManager.keys) { key in
                Text("\(key.filename) (\(key.type))").tag(key.path)
            }
        }
    }

    // MARK: - Validation

    private var isValid: Bool {
        switch connectionType {
        case .serial:
            return !selectedPort.isEmpty
        case .ssh:
            return !host.isEmpty
        case .shell:
            return true
        case .router:
            return !routerConfig.portA.isEmpty && !routerConfig.portB.isEmpty && routerConfig.portA != routerConfig.portB
        case .modbusMaster:
            switch modbusConfig.transportType {
            case .serialRTU, .serialASCII:
                return !modbusConfig.serialPort.isEmpty
            case .tcp:
                return !modbusConfig.tcpHost.isEmpty
            }
        }
    }

    // MARK: - Connect

    private func connect(saveProfile: Bool = false) {
        let sessionName: String
        if name.isEmpty {
            switch connectionType {
            case .serial:
                sessionName = selectedPort.components(separatedBy: "/").last ?? "Serial"
            case .ssh:
                let userPrefix = username.isEmpty ? "" : "\(username)@"
                sessionName = "\(userPrefix)\(host)"
            case .shell:
                sessionName = "Local Shell"
            case .router:
                let shortA = routerConfig.portA.components(separatedBy: "/").last ?? "A"
                let shortB = routerConfig.portB.components(separatedBy: "/").last ?? "B"
                sessionName = "Router: \(shortA) \u{2194} \(shortB)"
            case .modbusMaster:
                switch modbusConfig.transportType {
                case .serialRTU, .serialASCII:
                    let shortPort = modbusConfig.serialPort.components(separatedBy: "/").last ?? "Modbus"
                    sessionName = "Modbus: \(shortPort)"
                case .tcp:
                    sessionName = "Modbus: \(modbusConfig.tcpHost):\(modbusConfig.tcpPort)"
                }
            }
        } else {
            sessionName = name
        }

        var config = SessionConfig(
            name: sessionName,
            hasCustomName: !name.isEmpty,
            connectionType: connectionType
        )

        switch connectionType {
        case .serial:
            config.serialPort = selectedPort
            config.baudRate = baudRate
            config.serialPortConfig = SerialPortConfig(
                baudRate: baudRate,
                dataBits: dataBits,
                stopBits: stopBits,
                parity: parity,
                flowControlCTS: flowControlCTS,
                flowControlXON: flowControlXON
            )
        case .ssh:
            config.host = host
            config.port = port
            config.username = username
            config.sshIdentityFile = sshIdentityFile.isEmpty ? nil : sshIdentityFile
        case .shell:
            break
        case .router:
            config.routerConfig = routerConfig
        case .modbusMaster:
            modbusConfig.serialPort = modbusSelectedPort
            config.modbusConfig = modbusConfig
        }

        if saveProfile {
            let profile = ConnectionProfile.from(config)
            profileStore.save(profile)
        }

        onConnect(config)
        dismiss()
    }

    // MARK: - Modbus Master Fields

    @ViewBuilder
    private var modbusMasterFields: some View {
        Picker("Transport", selection: $modbusConfig.transportType) {
            ForEach(ModbusTransportType.allCases) { type in
                Text(type.rawValue).tag(type)
            }
        }

        switch modbusConfig.transportType {
        case .serialRTU, .serialASCII:
            if portManager.availablePorts.isEmpty {
                HStack {
                    Label("No serial devices found.", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .font(.caption)
                    Spacer()
                    Button {
                        portManager.refresh()
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                }
            } else {
                HStack {
                    Picker("Port", selection: $modbusSelectedPort) {
                        ForEach(portManager.availablePorts, id: \.self) { port in
                            Text(port).tag(port)
                        }
                    }
                    Button {
                        portManager.refresh()
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                }

                Picker("Baud Rate", selection: $modbusConfig.serialConfig.baudRate) {
                    ForEach(SerialPortManager.defaultBaudRates, id: \.self) { rate in
                        Text(String(rate)).tag(rate)
                    }
                }
            }
        case .tcp:
            TextField("Host", text: $modbusConfig.tcpHost)
                .textFieldStyle(.roundedBorder)
            HStack {
                Text("Port")
                TextField("", value: $modbusConfig.tcpPort, format: .number)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 80)
            }
        }

        HStack {
            Text("Slave Address")
            TextField("", value: $modbusConfig.slaveAddress, format: .number)
                .textFieldStyle(.roundedBorder)
                .frame(width: 60)
        }

        HStack {
            Text("Timeout (s)")
            TextField("", value: $modbusConfig.timeout, format: .number)
                .textFieldStyle(.roundedBorder)
                .frame(width: 60)
        }

        Stepper("Retries: \(modbusConfig.retries)", value: $modbusConfig.retries, in: 0...10)
    }
}
