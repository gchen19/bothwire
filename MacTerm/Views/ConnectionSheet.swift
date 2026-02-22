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
    @State private var flowControl: SerialPortConfig.FlowControl = .none
    @State private var showAdvancedSerial = false

    // SSH fields
    @State private var host: String = ""
    @State private var port: Int = 22
    @State private var username: String = ""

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
        .frame(width: 420)
        .onAppear {
            portManager.refresh()
            if selectedPort.isEmpty, let first = portManager.availablePorts.first {
                selectedPort = first
            }
        }
    }

    // MARK: - Serial Fields

    @ViewBuilder
    private var serialFields: some View {
        if portManager.availablePorts.isEmpty {
            Label("No serial devices found. Connect a device and reopen this dialog.",
                  systemImage: "exclamationmark.triangle")
                .foregroundStyle(.orange)
                .font(.caption)
        } else {
            Picker("Port", selection: $selectedPort) {
                ForEach(portManager.availablePorts, id: \.self) { port in
                    Text(port).tag(port)
                }
            }

            Picker("Baud Rate", selection: $baudRate) {
                ForEach(SerialPortManager.defaultBaudRates, id: \.self) { rate in
                    Text(String(rate)).tag(rate)
                }
            }

            DisclosureGroup("Advanced", isExpanded: $showAdvancedSerial) {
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

                Picker("Flow Control", selection: $flowControl) {
                    ForEach(SerialPortConfig.FlowControl.allCases) { fc in
                        Text(fc.rawValue).tag(fc)
                    }
                }
            }
        }
    }

    // MARK: - SSH Fields

    @ViewBuilder
    private var sshFields: some View {
        TextField("Host", text: $host)
            .textFieldStyle(.roundedBorder)
        HStack {
            TextField("Username", text: $username)
                .textFieldStyle(.roundedBorder)
            TextField("Port", value: $port, format: .number)
                .textFieldStyle(.roundedBorder)
                .frame(width: 80)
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
            }
        } else {
            sessionName = name
        }

        var config = SessionConfig(
            name: sessionName,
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
                flowControl: flowControl
            )
        case .ssh:
            config.host = host
            config.port = port
            config.username = username
        case .shell:
            break
        }

        if saveProfile {
            let profile = ConnectionProfile.from(config)
            profileStore.save(profile)
        }

        onConnect(config)
        dismiss()
    }
}
