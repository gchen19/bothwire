import SwiftUI

// MARK: - Preset Model

struct SimulatorPreset: Identifiable {
    let id = UUID()
    let name: String
    let steps: [(text: String, direction: DataDirection)]
    let isHex: Bool
}

// MARK: - Decoder Simulator View

/// Sheet for simulating decoder behavior with preset or custom data.
struct DecoderSimulatorView: View {
    let decoderID: String
    let decoderName: String
    @ObservedObject var store: DecoderStore
    @Environment(\.dismiss) private var dismiss

    @State private var inputText = ""
    @State private var selectedDirection: DataDirection = .rx
    @State private var isHexMode = false
    @State private var messages: [DecodedMessage] = []
    @State private var decoder: ProtocolDecoderType?

    var body: some View {
        VStack(spacing: 0) {
            // Title bar
            HStack {
                Text("Simulate: \(decoderName)")
                    .font(.headline)
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
            .padding()

            Divider()

            // Preset buttons
            let presets = DecoderSimulatorView.presets(for: decoderID, store: store)
            if !presets.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(presets) { preset in
                            Button(preset.name) {
                                runPreset(preset)
                            }
                            .controlSize(.small)
                            .buttonStyle(.bordered)
                        }
                    }
                    .padding(.horizontal)
                    .padding(.vertical, 8)
                }
            }

            Divider()

            // Input area
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Picker("Direction", selection: $selectedDirection) {
                        Text("TX").tag(DataDirection.tx)
                        Text("RX").tag(DataDirection.rx)
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 120)

                    Toggle("Hex", isOn: $isHexMode)
                        .toggleStyle(.checkbox)

                    Spacer()

                    Button("Clear") {
                        clearAll()
                    }
                    .controlSize(.small)

                    Button("Decode") {
                        decodeInput()
                    }
                    .controlSize(.small)
                    .buttonStyle(.borderedProminent)
                    .disabled(inputText.isEmpty)
                }

                TextEditor(text: $inputText)
                    .font(.system(.body, design: .monospaced))
                    .frame(height: 80)
                    .border(Color.secondary.opacity(0.3))
                    .overlay(alignment: .topLeading) {
                        if inputText.isEmpty {
                            Text(isHexMode ? "Enter hex bytes: AA 55 03 01 02 03 F9" : "Enter text data...")
                                .font(.system(.body, design: .monospaced))
                                .foregroundStyle(.tertiary)
                                .padding(.horizontal, 5)
                                .padding(.vertical, 8)
                                .allowsHitTesting(false)
                        }
                    }
            }
            .padding()

            Divider()

            // Results
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(messages) { message in
                            DecoderMessageRow(message: message)
                                .id(message.id)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                }
                .onChange(of: messages.count) { _ in
                    if let last = messages.last {
                        proxy.scrollTo(last.id, anchor: .bottom)
                    }
                }
            }

            Divider()

            // Status bar
            HStack {
                Text("\(messages.count) messages")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(.bar)
        }
        .frame(width: 600, height: 500)
        .onAppear {
            decoder = DecoderSimulatorView.createDecoder(id: decoderID, store: store)
            isHexMode = decoderID.hasPrefix("frame-") || decoderID == "modbus-rtu"
        }
    }

    // MARK: - Actions

    private func runPreset(_ preset: SimulatorPreset) {
        clearAll()
        isHexMode = preset.isHex

        // Build display text from steps
        inputText = preset.steps.map { $0.text }.joined(separator: "\n")

        guard let decoder = decoder else { return }

        for step in preset.steps {
            let data: Data
            if preset.isHex {
                guard let parsed = DecoderSimulatorView.parseHexString(step.text) else { continue }
                data = parsed
            } else {
                guard let textData = step.text.data(using: .utf8) else { continue }
                data = textData
            }
            let decoded = decoder.decode(data, direction: step.direction)
            messages.append(contentsOf: decoded)
        }
    }

    private func decodeInput() {
        guard let decoder = decoder else { return }

        let data: Data
        if isHexMode {
            guard let parsed = DecoderSimulatorView.parseHexString(inputText) else { return }
            data = parsed
        } else {
            guard let textData = inputText.data(using: .utf8) else { return }
            data = textData
        }

        let decoded = decoder.decode(data, direction: selectedDirection)
        messages.append(contentsOf: decoded)
    }

    private func clearAll() {
        messages.removeAll()
        decoder?.reset()
        inputText = ""
    }

    // MARK: - Static Helpers

    /// Create a decoder instance for the given ID.
    static func createDecoder(id: String, store: DecoderStore) -> ProtocolDecoderType? {
        switch id {
        case "at-commands":
            return ATCommandDecoder()
        case "nmea-0183":
            return NMEADecoder()
        case "modbus-rtu":
            return ModbusRTUDecoder()
        case "modbus-ascii":
            return ModbusASCIIDecoder()
        default:
            if id.hasPrefix("frame-") {
                let uuidStr = String(id.dropFirst("frame-".count))
                if let uuid = UUID(uuidString: uuidStr),
                   let format = store.frameFormats.first(where: { $0.id == uuid }) {
                    return FrameDecoder(format: format)
                }
            } else if id.hasPrefix("json-") {
                let uuidStr = String(id.dropFirst("json-".count))
                if let uuid = UUID(uuidString: uuidStr),
                   let definition = store.jsonDefinitions.first(where: { $0.id == uuid }) {
                    return JSONPluginDecoder(definition: definition)
                }
            } else if id.hasPrefix("proto-dict-") {
                let uuidStr = String(id.dropFirst("proto-dict-".count))
                if let uuid = UUID(uuidString: uuidStr),
                   let definition = store.protocolDictionaries.first(where: { $0.id == uuid }) {
                    return ProtocolDictionaryDecoder(definition: definition)
                }
            }
            return nil
        }
    }

    /// Parse a hex string like "AA 55 03" into Data.
    static func parseHexString(_ hex: String) -> Data? {
        let tokens = hex.trimmingCharacters(in: .whitespacesAndNewlines)
            .split(separator: " ")
            .map(String.init)
        guard !tokens.isEmpty else { return nil }

        var bytes: [UInt8] = []
        for token in tokens {
            guard let byte = UInt8(token, radix: 16) else { return nil }
            bytes.append(byte)
        }
        return Data(bytes)
    }

    /// Get presets for a given decoder ID.
    static func presets(for decoderID: String, store: DecoderStore) -> [SimulatorPreset] {
        switch decoderID {
        case "at-commands":
            return atCommandPresets
        case "nmea-0183":
            return nmeaPresets
        case "modbus-rtu":
            return modbusRTUPresets
        case "modbus-ascii":
            return modbusASCIIPresets
        default:
            if decoderID.hasPrefix("frame-") {
                let uuidStr = String(decoderID.dropFirst("frame-".count))
                if let uuid = UUID(uuidString: uuidStr),
                   let format = store.frameFormats.first(where: { $0.id == uuid }) {
                    return framePresets(for: format)
                }
            } else if decoderID.hasPrefix("proto-dict-") {
                let uuidStr = String(decoderID.dropFirst("proto-dict-".count))
                if let uuid = UUID(uuidString: uuidStr),
                   let definition = store.protocolDictionaries.first(where: { $0.id == uuid }) {
                    return protocolDictionaryPresets(for: definition)
                }
            }
            return []
        }
    }

    // MARK: - AT Command Presets

    private static let atCommandPresets: [SimulatorPreset] = [
        SimulatorPreset(
            name: "AT Session",
            steps: [
                (text: "AT\r\n", direction: .tx),
                (text: "OK\r\n", direction: .rx),
                (text: "AT+CGMI\r\n", direction: .tx),
                (text: "SAMSUNG\r\nOK\r\n", direction: .rx),
            ],
            isHex: false
        ),
        SimulatorPreset(
            name: "Error Responses",
            steps: [
                (text: "AT+COPS?\r\n", direction: .tx),
                (text: "+CME ERROR: 30\r\n", direction: .rx),
                (text: "ATX\r\n", direction: .tx),
                (text: "ERROR\r\n", direction: .rx),
            ],
            isHex: false
        ),
    ]

    // MARK: - NMEA Presets

    private static let nmeaPresets: [SimulatorPreset] = [
        SimulatorPreset(
            name: "GPS Fix",
            steps: [
                (text: "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n", direction: .rx),
            ],
            isHex: false
        ),
        SimulatorPreset(
            name: "Nav Data",
            steps: [
                (text: "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n", direction: .rx),
                (text: "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n", direction: .rx),
                (text: "$GPVTG,054.7,T,034.4,M,005.5,N,010.2,K*48\r\n", direction: .rx),
            ],
            isHex: false
        ),
    ]

    // MARK: - Modbus RTU Presets

    private static var modbusRTUPresets: [SimulatorPreset] {
        // Helper to build RTU frame with CRC
        func rtuFrame(_ bytes: [UInt8]) -> String {
            var frame = bytes
            let crc = ModbusPDU.crc16(bytes)
            frame.append(UInt8(crc & 0xFF))
            frame.append(UInt8((crc >> 8) & 0xFF))
            return frame.map { String(format: "%02X", $0) }.joined(separator: " ")
        }

        return [
            SimulatorPreset(
                name: "FC03 Read Registers",
                steps: [
                    // Request: unit=1, FC=03, start=0x006B, qty=3
                    (text: rtuFrame([0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]), direction: .tx),
                    // Response: unit=1, FC=03, byte_count=6, 3 register values
                    (text: rtuFrame([0x01, 0x03, 0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]), direction: .rx),
                ],
                isHex: true
            ),
            SimulatorPreset(
                name: "FC05 Write Coil",
                steps: [
                    // Request: unit=1, FC=05, coil=0x000A, value=0xFF00 (ON)
                    (text: rtuFrame([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]), direction: .tx),
                    // Response (echo)
                    (text: rtuFrame([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]), direction: .rx),
                ],
                isHex: true
            ),
            SimulatorPreset(
                name: "Exception Response",
                steps: [
                    // Request: unit=1, FC=03
                    (text: rtuFrame([0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]), direction: .tx),
                    // Exception: unit=1, FC=0x83, code=0x02 (Illegal Data Address)
                    (text: rtuFrame([0x01, 0x83, 0x02]), direction: .rx),
                ],
                isHex: true
            ),
        ]
    }

    // MARK: - Modbus ASCII Presets

    private static var modbusASCIIPresets: [SimulatorPreset] {
        // Helper to build ASCII frame with LRC
        func asciiFrame(_ bytes: [UInt8]) -> String {
            var all = bytes
            let lrc = ModbusPDU.lrc(bytes)
            all.append(lrc)
            return ":" + all.map { String(format: "%02X", $0) }.joined() + "\r\n"
        }

        return [
            SimulatorPreset(
                name: "FC03 Read Registers",
                steps: [
                    (text: asciiFrame([0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]), direction: .tx),
                    (text: asciiFrame([0x01, 0x03, 0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]), direction: .rx),
                ],
                isHex: false
            ),
            SimulatorPreset(
                name: "FC05 Write Coil",
                steps: [
                    (text: asciiFrame([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]), direction: .tx),
                    (text: asciiFrame([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]), direction: .rx),
                ],
                isHex: false
            ),
            SimulatorPreset(
                name: "Exception Response",
                steps: [
                    (text: asciiFrame([0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]), direction: .tx),
                    (text: asciiFrame([0x01, 0x83, 0x02]), direction: .rx),
                ],
                isHex: false
            ),
        ]
    }

    // MARK: - Frame Presets

    private static func framePresets(for format: FrameFormat) -> [SimulatorPreset] {
        // Build a sample frame from the format's configuration
        let payload: [UInt8] = [0x01, 0x02, 0x03]
        var frame = format.startBytes

        // Add length field
        let lengthEnd = format.lengthFieldOffset
        // Pad with zeros if needed between start bytes and length offset
        while frame.count < lengthEnd {
            frame.append(0x00)
        }

        let payloadLength: Int
        if format.lengthIncludesHeader {
            payloadLength = format.startBytes.count + format.lengthFieldSize + payload.count + (format.checksumType != .none ? 1 : 0)
        } else {
            payloadLength = payload.count
        }

        if format.lengthFieldSize == 1 {
            frame.append(UInt8(payloadLength & 0xFF))
        } else {
            if format.bigEndian {
                frame.append(UInt8((payloadLength >> 8) & 0xFF))
                frame.append(UInt8(payloadLength & 0xFF))
            } else {
                frame.append(UInt8(payloadLength & 0xFF))
                frame.append(UInt8((payloadLength >> 8) & 0xFF))
            }
        }

        frame.append(contentsOf: payload)

        // Add checksum
        if format.checksumType != .none {
            var checksum: UInt8 = 0
            for byte in frame {
                switch format.checksumType {
                case .xor: checksum ^= byte
                case .sum8: checksum &+= byte
                case .none: break
                }
            }
            frame.append(checksum)
        }

        let hexString = frame.map { String(format: "%02X", $0) }.joined(separator: " ")

        return [
            SimulatorPreset(
                name: "Sample Frame",
                steps: [
                    (text: hexString, direction: .rx),
                ],
                isHex: true
            ),
        ]
    }

    // MARK: - Protocol Dictionary Presets

    private static func protocolDictionaryPresets(for definition: ProtocolDictionaryDefinition) -> [SimulatorPreset] {
        // Auto-generate presets from the first few message types in the dictionary
        var steps: [(text: String, direction: DataDirection)] = []

        for mt in definition.messageTypes.prefix(5) {
            // Generate a sample line that would match the pattern
            let dir: DataDirection = (mt.direction == "tx") ? .tx : .rx
            let sampleText = "\(mt.label): sample\r\n"
            steps.append((text: sampleText, direction: dir))
        }

        guard !steps.isEmpty else { return [] }

        return [
            SimulatorPreset(
                name: "Sample Messages",
                steps: steps,
                isHex: false
            )
        ]
    }
}
