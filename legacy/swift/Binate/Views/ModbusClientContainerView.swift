import SwiftUI

/// Function code selection for the request form.
enum ModbusFunctionCode: String, CaseIterable, Identifiable {
    case fc01 = "FC01: Read Coils"
    case fc02 = "FC02: Read Discrete Inputs"
    case fc03 = "FC03: Read Holding Registers"
    case fc04 = "FC04: Read Input Registers"
    case fc05 = "FC05: Write Single Coil"
    case fc06 = "FC06: Write Single Register"
    case fc0F = "FC0F: Write Multiple Coils"
    case fc10 = "FC10: Write Multiple Registers"

    var id: String { rawValue }

    var isRead: Bool {
        switch self {
        case .fc01, .fc02, .fc03, .fc04: return true
        default: return false
        }
    }

    var isRegisterBased: Bool {
        switch self {
        case .fc03, .fc04, .fc06, .fc10: return true
        default: return false
        }
    }

    var isSingleWrite: Bool {
        self == .fc05 || self == .fc06
    }
}

/// Container view for a Modbus Client session.
struct ModbusClientContainerView: View {
    let config: SessionConfig

    // Connection
    @StateObject private var connection: SerialConnection
    @State private var transport: (any ModbusTransport)?
    @StateObject private var client: ModbusClient
    @State private var isConnected = false
    @State private var connectionError: String?

    // Request form
    @State private var selectedFC: ModbusFunctionCode = .fc03
    @State private var startAddress: String = "0"
    @State private var quantity: String = "10"
    @State private var writeValue: String = "0"
    @State private var writeValues: String = ""
    @State private var isLoading = false

    // Results
    @State private var registerResults: [RegisterValue] = []
    @State private var coilResults: [Bool] = []
    @State private var lastResultFC: ModbusFunctionCode?
    @State private var resultStartAddress: UInt16 = 0
    @State private var resultError: String?
    @State private var lastReadTime: Date?

    // Display settings
    @State private var displayType: RegisterDataType = .uint16
    @State private var wordOrder: WordOrder = .bigEndian

    // Polling
    @State private var isPolling = false
    @State private var pollInterval: Double = 1.0
    @State private var pollTask: Task<Void, Never>?

    // Frame log
    @State private var showFrameLog = false

    private let modbusConfig: ModbusClientConfig

    init(config: SessionConfig) {
        self.config = config
        let mc = config.modbusConfig ?? ModbusClientConfig()
        self.modbusConfig = mc

        let conn = SerialConnection(portPath: mc.serialPort, config: mc.serialConfig)
        _connection = StateObject(wrappedValue: conn)

        // Create a temporary client with a mock transport; real transport set in onAppear
        let mockTransport = ModbusSerialRTUTransport(connection: conn)
        _client = StateObject(wrappedValue: ModbusClient(transport: mockTransport))
    }

    var body: some View {
        HSplitView {
            // Left: Request form + results
            VStack(spacing: 0) {
                requestForm
                    .padding()

                Divider()

                resultsView
            }
            .frame(minWidth: 400)

            // Right: Frame log (toggleable)
            if showFrameLog {
                frameLogView
                    .frame(minWidth: 250, idealWidth: 350)
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
                // Polling toggle
                Button(action: togglePolling) {
                    Label(isPolling ? "Stop Polling" : "Start Polling",
                          systemImage: isPolling ? "stop.fill" : "repeat")
                }
                .help(isPolling ? "Stop periodic polling" : "Start periodic polling")

                Button(action: { showFrameLog.toggle() }) {
                    Label("Frame Log", systemImage: showFrameLog ? "list.bullet.rectangle.fill" : "list.bullet.rectangle")
                }
                .help("Toggle raw frame log")

                Divider()

                // Connection status
                HStack(spacing: 4) {
                    Circle()
                        .fill(isConnected ? Color.green : Color.red)
                        .frame(width: 8, height: 8)
                    Text(isConnected ? "Connected" : "Disconnected")
                        .font(.caption)
                }

                Button(action: reconnect) {
                    Label("Reconnect", systemImage: "arrow.counterclockwise")
                }
                .help("Reconnect to device")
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
            connectAndSetup()
        }
        .onDisappear {
            pollTask?.cancel()
            if modbusConfig.transportType == .tcp {
                (transport as? ModbusTCPTransport)?.disconnect()
            } else {
                connection.disconnect()
            }
        }
    }

    // MARK: - Request Form

    private var requestForm: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Modbus Client")
                    .font(.headline)
                Spacer()
                Text("Unit ID \(modbusConfig.unitID)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Picker("Function", selection: $selectedFC) {
                ForEach(ModbusFunctionCode.allCases) { fc in
                    Text(fc.rawValue).tag(fc)
                }
            }
            .pickerStyle(.menu)

            HStack(spacing: 16) {
                HStack {
                    Text("Address:")
                    TextField("0", text: $startAddress)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 80)
                }

                if selectedFC.isRead || selectedFC == .fc0F || selectedFC == .fc10 {
                    HStack {
                        Text("Quantity:")
                        TextField("1", text: $quantity)
                            .textFieldStyle(.roundedBorder)
                            .frame(width: 60)
                    }
                }
            }

            // Write value fields
            if selectedFC.isSingleWrite {
                HStack {
                    Text("Value:")
                    TextField("0", text: $writeValue)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 120)
                    if selectedFC == .fc05 {
                        Text("(0=OFF, 1=ON)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            } else if selectedFC == .fc0F || selectedFC == .fc10 {
                HStack {
                    Text("Values:")
                    TextField(selectedFC == .fc0F ? "1,0,1,0" : "100,200,300", text: $writeValues)
                        .textFieldStyle(.roundedBorder)
                    Text(selectedFC == .fc0F ? "(comma-separated 0/1)" : "(comma-separated)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            // Display settings for register reads
            if selectedFC.isRegisterBased {
                HStack(spacing: 16) {
                    Picker("Display", selection: $displayType) {
                        ForEach(RegisterDataType.allCases) { type in
                            Text(type.rawValue).tag(type)
                        }
                    }
                    .frame(width: 200)

                    if displayType.registerCount == 2 {
                        Picker("Word Order", selection: $wordOrder) {
                            ForEach(WordOrder.allCases) { order in
                                Text(order.rawValue).tag(order)
                            }
                        }
                        .frame(width: 250)
                    }
                }
            }

            HStack {
                Button(action: executeRequest) {
                    Label(isLoading ? "Sending..." : "Send", systemImage: "paperplane.fill")
                }
                .disabled(isLoading || !isConnected)
                .keyboardShortcut(.return, modifiers: .command)

                HStack(spacing: 4) {
                    Text("Poll:")
                    TextField("", value: $pollInterval, format: .number)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 50)
                    Text("s")
                }

                Spacer()

                if let time = lastReadTime {
                    Text("Last: \(time, style: .time)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    // MARK: - Results View

    private var resultsView: some View {
        VStack(spacing: 0) {
            if let error = resultError {
                HStack {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(.red)
                    Text(error)
                        .foregroundStyle(.red)
                    Spacer()
                }
                .padding(8)
                .background(Color.red.opacity(0.1))
            }

            if let fc = lastResultFC, fc.isRegisterBased && !registerResults.isEmpty {
                registerTable
            } else if let fc = lastResultFC, !fc.isRegisterBased && !coilResults.isEmpty {
                coilTable
            } else {
                ContentUnavailableView {
                    Label("No Data", systemImage: "gauge.with.dots.needle.33percent")
                } description: {
                    Text("Send a request to see results.")
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var registerTable: some View {
        Table(registerResults) {
            TableColumn("Address") { reg in
                Text(String(format: "%d (0x%04X)", reg.address, reg.address))
                    .font(.system(.body, design: .monospaced))
            }
            .width(min: 80, ideal: 120)

            TableColumn("Raw Hex") { reg in
                Text(String(format: "0x%04X", reg.rawValue))
                    .font(.system(.body, design: .monospaced))
                    .foregroundStyle(.secondary)
            }
            .width(min: 60, ideal: 80)

            TableColumn("Value") { reg in
                Text(formattedValue(for: reg))
                    .font(.system(.body, design: .monospaced))
            }
            .width(min: 80, ideal: 150)

            TableColumn("Time") { reg in
                Text(reg.timestamp, style: .time)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .width(min: 60, ideal: 80)
        }
    }

    private var coilTable: some View {
        Table(coilResults.enumerated().map { CoilEntry(index: $0.offset, address: resultStartAddress + UInt16($0.offset), value: $0.element) }) {
            TableColumn("Address") { entry in
                Text(String(format: "%d (0x%04X)", entry.address, entry.address))
                    .font(.system(.body, design: .monospaced))
            }
            .width(min: 80, ideal: 120)

            TableColumn("Value") { entry in
                HStack(spacing: 4) {
                    Circle()
                        .fill(entry.value ? Color.green : Color.gray.opacity(0.3))
                        .frame(width: 10, height: 10)
                    Text(entry.value ? "ON" : "OFF")
                        .font(.system(.body, design: .monospaced))
                }
            }
            .width(min: 60, ideal: 80)
        }
    }

    // MARK: - Frame Log

    private var frameLogView: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Frame Log")
                    .font(.headline)
                Spacer()
                Button("Clear") {
                    client.clearLog()
                }
                .buttonStyle(.borderless)
            }
            .padding(8)

            Divider()

            List(client.frameLog) { entry in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(entry.direction.rawValue)
                            .font(.caption.bold())
                            .foregroundStyle(entry.direction == .tx ? .blue : .green)
                            .frame(width: 20)

                        Text(entry.summary)
                            .font(.caption)
                            .foregroundStyle(frameLogColor(entry.color))

                        Spacer()

                        Text(entry.timestamp, style: .time)
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }

                    Text(entry.rawBytes.map { String(format: "%02X", $0) }.joined(separator: " "))
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                .padding(.vertical, 2)
            }
            .listStyle(.plain)
        }
    }

    // MARK: - Actions

    private func connectAndSetup() {
        switch modbusConfig.transportType {
        case .serialRTU:
            do {
                try connection.connect()
                let rtuTransport = ModbusSerialRTUTransport(connection: connection)
                transport = rtuTransport
                setupClient(with: rtuTransport)
                isConnected = true
            } catch {
                connectionError = error.localizedDescription
            }
        case .serialASCII:
            do {
                try connection.connect()
                let asciiTransport = ModbusSerialASCIITransport(connection: connection)
                transport = asciiTransport
                setupClient(with: asciiTransport)
                isConnected = true
            } catch {
                connectionError = error.localizedDescription
            }
        case .tcp:
            let tcpTransport = ModbusTCPTransport(host: modbusConfig.tcpHost, port: modbusConfig.tcpPort)
            transport = tcpTransport
            setupClient(with: tcpTransport)
            Task {
                do {
                    try await tcpTransport.connect()
                    await MainActor.run { isConnected = true }
                } catch {
                    await MainActor.run { connectionError = error.localizedDescription }
                }
            }
        }

        connection.onDisconnected = { _ in
            isConnected = false
        }
    }

    private func setupClient(with newTransport: any ModbusTransport) {
        // Re-install frame logging on the new transport
        if let rtu = newTransport as? ModbusSerialRTUTransport {
            rtu.onFrameSent = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .tx, isRTU: true))
            }
            rtu.onFrameReceived = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .rx, isRTU: true))
            }
        } else if let ascii = newTransport as? ModbusSerialASCIITransport {
            ascii.onFrameSent = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .tx, isRTU: false))
            }
            ascii.onFrameReceived = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .rx, isRTU: false))
            }
        } else if let tcp = newTransport as? ModbusTCPTransport {
            tcp.onFrameSent = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .tx, isRTU: true))
            }
            tcp.onFrameReceived = { [weak client] bytes in
                client?.frameLog.append(makeLogEntry(bytes, direction: .rx, isRTU: true))
            }
        }
        client.timeout = modbusConfig.timeout
        client.retries = modbusConfig.retries
    }

    private func makeLogEntry(_ bytes: [UInt8], direction: DataDirection, isRTU: Bool) -> ModbusFrameLogEntry {
        let rawHex = bytes.map { String(format: "%02X", $0) }.joined(separator: " ")
        return ModbusFrameLogEntry(
            timestamp: Date(),
            direction: direction,
            rawBytes: bytes,
            summary: rawHex,
            fields: [],
            color: direction == .tx ? .cyan : .green
        )
    }

    private func reconnect() {
        pollTask?.cancel()
        isPolling = false
        if modbusConfig.transportType == .tcp {
            (transport as? ModbusTCPTransport)?.disconnect()
        } else {
            connection.disconnect()
        }
        isConnected = false
        connectAndSetup()
    }

    private func executeRequest() {
        guard let addr = UInt16(startAddress) else { return }
        let unitID = modbusConfig.unitID

        isLoading = true
        resultError = nil

        Task {
            do {
                switch selectedFC {
                case .fc01:
                    let qty = UInt16(quantity) ?? 1
                    let result = try await client.readCoils(unitID: unitID, startAddress: addr, quantity: qty)
                    await MainActor.run {
                        coilResults = result
                        registerResults = []
                        lastResultFC = .fc01
                        resultStartAddress = addr
                        lastReadTime = Date()
                    }

                case .fc02:
                    let qty = UInt16(quantity) ?? 1
                    let result = try await client.readDiscreteInputs(unitID: unitID, startAddress: addr, quantity: qty)
                    await MainActor.run {
                        coilResults = result
                        registerResults = []
                        lastResultFC = .fc02
                        resultStartAddress = addr
                        lastReadTime = Date()
                    }

                case .fc03:
                    let qty = UInt16(quantity) ?? 1
                    let result = try await client.readHoldingRegisters(unitID: unitID, startAddress: addr, quantity: qty)
                    await MainActor.run {
                        registerResults = result
                        coilResults = []
                        lastResultFC = .fc03
                        resultStartAddress = addr
                        lastReadTime = Date()
                    }

                case .fc04:
                    let qty = UInt16(quantity) ?? 1
                    let result = try await client.readInputRegisters(unitID: unitID, startAddress: addr, quantity: qty)
                    await MainActor.run {
                        registerResults = result
                        coilResults = []
                        lastResultFC = .fc04
                        resultStartAddress = addr
                        lastReadTime = Date()
                    }

                case .fc05:
                    let val = (Int(writeValue) ?? 0) != 0
                    try await client.writeSingleCoil(unitID: unitID, address: addr, value: val)
                    await MainActor.run { lastReadTime = Date() }

                case .fc06:
                    let val = UInt16(writeValue) ?? 0
                    try await client.writeSingleRegister(unitID: unitID, address: addr, value: val)
                    await MainActor.run { lastReadTime = Date() }

                case .fc0F:
                    let vals = writeValues.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) != "0" }
                    try await client.writeMultipleCoils(unitID: unitID, startAddress: addr, values: vals)
                    await MainActor.run { lastReadTime = Date() }

                case .fc10:
                    let vals = writeValues.split(separator: ",").compactMap { UInt16($0.trimmingCharacters(in: .whitespaces)) }
                    try await client.writeMultipleRegisters(unitID: unitID, startAddress: addr, values: vals)
                    await MainActor.run { lastReadTime = Date() }
                }
            } catch {
                await MainActor.run { resultError = error.localizedDescription }
            }

            await MainActor.run { isLoading = false }
        }
    }

    private func togglePolling() {
        if isPolling {
            pollTask?.cancel()
            isPolling = false
        } else {
            guard selectedFC.isRead else { return }
            isPolling = true
            pollTask = Task {
                while !Task.isCancelled && isPolling {
                    executeRequest()
                    try? await Task.sleep(nanoseconds: UInt64(pollInterval * 1_000_000_000))
                }
            }
        }
    }

    // MARK: - Formatting

    private func formattedValue(for reg: RegisterValue) -> String {
        if displayType.registerCount == 2 {
            // Find the next register for 32-bit types
            if let idx = registerResults.firstIndex(where: { $0.id == reg.id }),
               idx + 1 < registerResults.count {
                return RegisterInterpreter.format32(
                    highReg: reg.rawValue,
                    lowReg: registerResults[idx + 1].rawValue,
                    as: displayType,
                    wordOrder: wordOrder
                )
            }
            return RegisterInterpreter.format(reg.rawValue, as: .hex) + " (need pair)"
        }
        return RegisterInterpreter.format(reg.rawValue, as: displayType)
    }

    private func frameLogColor(_ color: ANSIHighlight) -> Color {
        switch color {
        case .red: return .red
        case .green: return .green
        case .yellow: return .yellow
        case .cyan: return .cyan
        case .magenta: return .purple
        case .white: return .primary
        case .gray: return .secondary
        }
    }
}

// MARK: - Helper Types

struct CoilEntry: Identifiable {
    let id = UUID()
    let index: Int
    let address: UInt16
    let value: Bool
}
