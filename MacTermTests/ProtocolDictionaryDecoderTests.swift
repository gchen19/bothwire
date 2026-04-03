import XCTest
@testable import MacTerm

final class ProtocolDictionaryDecoderTests: XCTestCase {

    // MARK: - Helpers

    private func atModemDefinition() -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Test AT Modem",
            description: "Test AT modem dictionary",
            version: "1.0",
            vendor: "TestCorp",
            framing: .init(method: "newline"),
            protocol: .init(delimiter: ",", quoteChar: "\"", caseSensitive: false),
            categories: [
                "network": .init(label: "Network", color: "cyan"),
                "sim": .init(label: "SIM", color: "magenta"),
            ],
            messageTypes: [
                .init(id: "csq-resp", label: "Signal Quality", pattern: "^\\+CSQ:\\s*",
                      direction: "rx", category: "network",
                      summaryTemplate: "Signal: {RSSI} dBm",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+CSQ:\\s*", delimiter: ","),
                      fields: [
                        .init(name: "RSSI", index: 0, values: ["0": "≤ -113 dBm", "31": "≥ -51 dBm", "99": "Unknown"]),
                        .init(name: "BER", index: 1, values: ["99": "Unknown"]),
                      ]),
                .init(id: "creg-resp", label: "Network Registration", pattern: "^\\+CREG:\\s*",
                      direction: "rx", category: "network",
                      summaryTemplate: "URC: +CREG",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+CREG:\\s*", delimiter: ","),
                      fields: [
                        .init(name: "Status", index: 0, values: ["0": "Not registered", "1": "Registered, home", "5": "Registered, roaming"]),
                        .init(name: "AcT", index: 1),
                      ]),
                .init(id: "cops-resp", label: "Operator Selection", pattern: "^\\+COPS:\\s*",
                      direction: "rx", category: "network",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+COPS:\\s*", delimiter: ","),
                      fields: [
                        .init(name: "Mode", index: 0),
                        .init(name: "Format", index: 1),
                        .init(name: "Operator", index: 2),
                        .init(name: "AcT", index: 3, values: ["0": "GSM", "7": "LTE"]),
                      ]),
                .init(id: "cpin-resp", label: "SIM PIN Status", pattern: "^\\+CPIN:\\s*",
                      direction: "rx", category: "sim",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+CPIN:\\s*", delimiter: ","),
                      fields: [
                        .init(name: "Status", index: 0, values: ["READY": "SIM ready", "SIM PIN": "PIN required"]),
                      ]),
                .init(id: "creg-write", label: "Set CREG", pattern: "^AT\\+CREG=",
                      direction: "tx", category: "network",
                      extraction: .init(method: "delimiter", prefixPattern: "^AT\\+CREG=", delimiter: ","),
                      fields: [
                        .init(name: "Mode", index: 0, values: ["0": "Disable URC", "1": "Enable URC"]),
                      ]),
                .init(id: "csq-cmd", label: "Signal Quality", pattern: "^AT\\+CSQ",
                      direction: "tx", category: "network",
                      summaryTemplate: "Command: +CSQ — Signal quality"),
                .init(id: "rx-ok", label: "OK", pattern: "^OK$",
                      direction: "rx", color: "green",
                      summaryTemplate: "OK"),
                .init(id: "rx-cme-error", label: "CME Error", pattern: "^\\+CME ERROR:\\s*",
                      direction: "rx", color: "red",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+CME ERROR:\\s*"),
                      fields: [.init(name: "Code", index: 0)]),
                .init(id: "rx-cms-error", label: "CMS Error", pattern: "^\\+CMS ERROR:\\s*",
                      direction: "rx", color: "red",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\+CMS ERROR:\\s*"),
                      fields: [.init(name: "Code", index: 0)]),
                .init(id: "rx-error", label: "ERROR", pattern: "^ERROR$",
                      direction: "rx", color: "red",
                      summaryTemplate: "Error: ERROR"),
                .init(id: "tx-at", label: "AT Command", pattern: "^AT",
                      direction: "tx", color: "cyan"),
                .init(id: "rx-plain", label: "Plain Response", pattern: ".",
                      direction: "rx", color: "gray"),
            ],
            errors: [
                "CME": ["10": "SIM not inserted", "11": "SIM PIN required", "30": "No network service"],
                "CMS": ["500": "Unknown error"],
            ]
        )
    }

    private func nmeaDefinition() -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "NMEA GPS",
            framing: .init(method: "newline"),
            protocol: .init(delimiter: ",", caseSensitive: true),
            messageTypes: [
                .init(id: "gpgga", label: "GGA Fix", pattern: "^\\$GPGGA,",
                      direction: "rx", color: "green",
                      summaryTemplate: "Fix: {Lat} {NS}, {Lon} {EW}",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\$GPGGA,", delimiter: ","),
                      fields: [
                        .init(name: "Time", index: 0),
                        .init(name: "Lat", index: 1),
                        .init(name: "NS", index: 2),
                        .init(name: "Lon", index: 3),
                        .init(name: "EW", index: 4),
                        .init(name: "Quality", index: 5, values: ["0": "Invalid", "1": "GPS Fix", "2": "DGPS"]),
                        .init(name: "NumSats", index: 6),
                      ]),
                .init(id: "gprmc", label: "RMC Nav", pattern: "^\\$GPRMC,",
                      direction: "rx", color: "cyan",
                      extraction: .init(method: "delimiter", prefixPattern: "^\\$GPRMC,", delimiter: ","),
                      fields: [
                        .init(name: "Time", index: 0),
                        .init(name: "Status", index: 1, values: ["A": "Active", "V": "Void"]),
                      ]),
            ]
        )
    }

    private func hl7Definition() -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "HL7 v2",
            framing: .init(method: "newline"),
            protocol: .init(delimiter: "|"),
            messageTypes: [
                .init(id: "msh", label: "Message Header", pattern: "^MSH\\|",
                      direction: "rx", color: "cyan",
                      extraction: .init(method: "delimiter", prefixPattern: "^MSH\\|", delimiter: "|"),
                      fields: [
                        .init(name: "Encoding", index: 0),
                        .init(name: "SendingApp", index: 1),
                        .init(name: "SendingFacility", index: 2),
                        .init(name: "MsgType", index: 7),
                      ]),
                .init(id: "pid", label: "Patient ID", pattern: "^PID\\|",
                      direction: "rx", color: "green",
                      extraction: .init(method: "delimiter", prefixPattern: "^PID\\|", delimiter: "|"),
                      fields: [
                        .init(name: "SetID", index: 0),
                        .init(name: "PatientID", index: 1),
                        .init(name: "PatientName", index: 4),
                      ]),
            ]
        )
    }

    private func minimalDefinition() -> ProtocolDictionaryDefinition {
        ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Minimal",
            messageTypes: []
        )
    }

    private func makeDecoder(_ def: ProtocolDictionaryDefinition? = nil) -> ProtocolDictionaryDecoder {
        ProtocolDictionaryDecoder(definition: def ?? atModemDefinition())
    }

    // MARK: - Metadata

    func testDecoderIDFormat() {
        let def = atModemDefinition()
        let decoder = ProtocolDictionaryDecoder(definition: def)
        XCTAssertEqual(decoder.decoderID, "proto-dict-\(def.id.uuidString)")
    }

    func testDecoderName() {
        let decoder = makeDecoder()
        XCTAssertEqual(decoder.name, "Test AT Modem")
    }

    func testSupportsANSIInjection() {
        let decoder = makeDecoder()
        XCTAssertTrue(decoder.supportsANSIInjection)
    }

    // MARK: - Codable

    func testRoundTripEncodeDecode() throws {
        let original = atModemDefinition()
        let data = try JSONEncoder().encode(original)
        let decoded = try JSONDecoder().decode(ProtocolDictionaryDefinition.self, from: data)
        XCTAssertEqual(decoded.name, original.name)
        XCTAssertEqual(decoded.type, "protocol-dictionary")
        XCTAssertEqual(decoded.vendor, "TestCorp")
        XCTAssertEqual(decoded.messageTypes.count, original.messageTypes.count)
        XCTAssertEqual(decoded.errors?["CME"]?["10"], "SIM not inserted")
    }

    func testMinimalDefinitionRoundTrip() throws {
        let original = minimalDefinition()
        let data = try JSONEncoder().encode(original)
        let decoded = try JSONDecoder().decode(ProtocolDictionaryDefinition.self, from: data)
        XCTAssertEqual(decoded.name, "Minimal")
        XCTAssertTrue(decoded.messageTypes.isEmpty)
        XCTAssertNil(decoded.vendor)
        XCTAssertNil(decoded.categories)
        XCTAssertNil(decoded.errors)
    }

    func testLoadDefinitionFromDisk() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let def = atModemDefinition()
        let data = try JSONEncoder().encode(def)
        let fileURL = tempDir.appendingPathComponent("test.json")
        try data.write(to: fileURL)

        let loaded = try ProtocolDictionaryDecoder.loadDefinition(from: fileURL)
        XCTAssertEqual(loaded.name, "Test AT Modem")
        XCTAssertEqual(loaded.type, "protocol-dictionary")
    }

    func testLoadDefinitionRejectsInvalidType() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        var def = minimalDefinition()
        def.type = "json-decoder"
        let data = try JSONEncoder().encode(def)
        let fileURL = tempDir.appendingPathComponent("wrong-type.json")
        try data.write(to: fileURL)

        XCTAssertThrowsError(try ProtocolDictionaryDecoder.loadDefinition(from: fileURL)) { error in
            XCTAssertTrue(error.localizedDescription.contains("protocol-dictionary"))
        }
    }

    func testLoadDefinitionRejectsInvalidJSON() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let fileURL = tempDir.appendingPathComponent("invalid.json")
        try "not valid json".data(using: .utf8)!.write(to: fileURL)

        XCTAssertThrowsError(try ProtocolDictionaryDecoder.loadDefinition(from: fileURL))
    }

    // MARK: - Legacy AT Migration

    func testLegacyATDictionaryMigration() throws {
        let legacyJSON = """
        {
            "type": "at-dictionary",
            "name": "Legacy Modem",
            "vendor": "OldCorp",
            "commands": {
                "+CSQ": {
                    "description": "Signal quality",
                    "category": "network",
                    "responseFields": [
                        { "name": "RSSI", "index": 0, "values": { "99": "Unknown" } }
                    ]
                }
            },
            "categories": {
                "network": { "label": "Network", "color": "cyan" }
            },
            "errors": {
                "CME": { "10": "SIM not inserted" }
            }
        }
        """
        let data = legacyJSON.data(using: .utf8)!
        let def = try ProtocolDictionaryDefinition.fromLegacyATDictionary(data: data)

        XCTAssertEqual(def.type, "protocol-dictionary")
        XCTAssertEqual(def.name, "Legacy Modem")
        XCTAssertEqual(def.vendor, "OldCorp")
        XCTAssertFalse(def.messageTypes.isEmpty)
        XCTAssertEqual(def.errors?["CME"]?["10"], "SIM not inserted")
        XCTAssertNotNil(def.categories?["network"])
    }

    func testLoadLegacyATDictionaryFromDisk() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let legacyJSON = """
        {
            "type": "at-dictionary",
            "name": "Legacy Test",
            "commands": {
                "+CSQ": { "description": "Signal" }
            }
        }
        """
        let fileURL = tempDir.appendingPathComponent("legacy.json")
        try legacyJSON.data(using: .utf8)!.write(to: fileURL)

        // loadDefinition should auto-detect "at-dictionary" and migrate
        let loaded = try ProtocolDictionaryDecoder.loadDefinition(from: fileURL)
        XCTAssertEqual(loaded.name, "Legacy Test")
        XCTAssertEqual(loaded.type, "protocol-dictionary")
    }

    // MARK: - AT Protocol Tests

    func testATCommandDetection() {
        let decoder = makeDecoder()
        let data = "AT+CSQ\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .tx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("Signal quality"))
    }

    func testATWriteCommandWithParams() {
        let decoder = makeDecoder()
        let data = "AT+CREG=1\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .tx)
        XCTAssertEqual(messages.count, 1)

        let modeField = messages[0].fields.first(where: { $0.name == "Mode" })
        XCTAssertNotNil(modeField)
        XCTAssertEqual(modeField?.value, "1 (Enable URC)")
    }

    func testOKResponse() {
        let decoder = makeDecoder()
        let data = "OK\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .green)
        XCTAssertEqual(messages[0].summary, "OK")
    }

    func testERRORResponse() {
        let decoder = makeDecoder()
        let data = "ERROR\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red)
    }

    func testCMEError() {
        let decoder = makeDecoder()
        let data = "+CME ERROR: 10\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red)
    }

    func testResponseWithFieldNames() {
        let decoder = makeDecoder()
        let data = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let rssiField = messages[0].fields.first(where: { $0.name == "RSSI" })
        XCTAssertNotNil(rssiField)
        XCTAssertEqual(rssiField?.value, "15")

        let berField = messages[0].fields.first(where: { $0.name == "BER" })
        XCTAssertNotNil(berField)
        XCTAssertEqual(berField?.value, "99 (Unknown)")
    }

    func testValueMapLookup() {
        let decoder = makeDecoder()
        let data = "+CSQ: 0,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let rssiField = messages[0].fields.first(where: { $0.name == "RSSI" })
        XCTAssertEqual(rssiField?.value, "0 (≤ -113 dBm)")
    }

    func testCategoryColorApplied() {
        let decoder = makeDecoder()
        let data = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan)  // network category
    }

    func testSIMCategoryColor() {
        let decoder = makeDecoder()
        let data = "+CPIN: READY\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .magenta)  // sim category
    }

    func testQuotedStringInResponse() {
        let decoder = makeDecoder()
        let data = "+COPS: 0,0,\"T-Mobile, Inc.\",7\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let operatorField = messages[0].fields.first(where: { $0.name == "Operator" })
        XCTAssertNotNil(operatorField)
        XCTAssertEqual(operatorField?.value, "T-Mobile, Inc.")
    }

    func testSummaryTemplate() {
        let decoder = makeDecoder()
        let data = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].summary, "Signal: 15 dBm")
    }

    func testFullATSession() {
        let decoder = makeDecoder()

        let tx1 = "AT+CREG=1\r\n".data(using: .utf8)!
        let m1 = decoder.decode(tx1, direction: .tx)
        XCTAssertEqual(m1.count, 1)

        let rx1 = "OK\r\n".data(using: .utf8)!
        let m2 = decoder.decode(rx1, direction: .rx)
        XCTAssertEqual(m2.count, 1)
        XCTAssertEqual(m2[0].color, .green)

        let rx2 = "+CREG: 1,5\r\n".data(using: .utf8)!
        let m3 = decoder.decode(rx2, direction: .rx)
        XCTAssertEqual(m3.count, 1)
        let statusField = m3[0].fields.first(where: { $0.name == "Status" })
        XCTAssertEqual(statusField?.value, "1 (Registered, home)")

        let rx3 = "+CSQ: 31,99\r\nOK\r\n".data(using: .utf8)!
        let m5 = decoder.decode(rx3, direction: .rx)
        XCTAssertEqual(m5.count, 2)
    }

    // MARK: - NMEA Protocol Tests

    func testNMEAGPGGA() {
        let decoder = makeDecoder(nmeaDefinition())
        let data = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .green)

        let timeField = messages[0].fields.first(where: { $0.name == "Time" })
        XCTAssertEqual(timeField?.value, "123519")

        let qualityField = messages[0].fields.first(where: { $0.name == "Quality" })
        XCTAssertEqual(qualityField?.value, "1 (GPS Fix)")
    }

    func testNMEASummaryTemplate() {
        let decoder = makeDecoder(nmeaDefinition())
        let data = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages[0].summary, "Fix: 4807.038 N, 01131.000 E")
    }

    func testNMEAGPRMC() {
        let decoder = makeDecoder(nmeaDefinition())
        let data = "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan)

        let statusField = messages[0].fields.first(where: { $0.name == "Status" })
        XCTAssertEqual(statusField?.value, "A (Active)")
    }

    // MARK: - HL7 Protocol Tests

    func testHL7MSHSegment() {
        let decoder = makeDecoder(hl7Definition())
        let data = "MSH|^~\\&|SendApp|SendFac|RecvApp|RecvFac|202301011200||ADT^A01|12345|P|2.3\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let sendingApp = messages[0].fields.first(where: { $0.name == "SendingApp" })
        XCTAssertEqual(sendingApp?.value, "SendApp")
    }

    func testHL7PIDSegment() {
        let decoder = makeDecoder(hl7Definition())
        let data = "PID|1|12345||ID456||Smith^John||19800101|M\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let nameField = messages[0].fields.first(where: { $0.name == "PatientName" })
        XCTAssertNotNil(nameField)
    }

    // MARK: - Custom Protocol with Regex Extraction

    func testRegexExtraction() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Custom",
            messageTypes: [
                .init(id: "temp", label: "Temperature", pattern: "^TEMP:",
                      extraction: .init(method: "regex", pattern: "TEMP:\\s*(?<value>[\\d.]+)\\s*(?<unit>[CF])"),
                      fields: [
                        .init(name: "value", label: "Value"),
                        .init(name: "unit", label: "Unit"),
                      ]),
            ]
        )
        let decoder = makeDecoder(def)
        let data = "TEMP: 23.5 C\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let valueField = messages[0].fields.first(where: { $0.name == "Value" })
        XCTAssertEqual(valueField?.value, "23.5")

        let unitField = messages[0].fields.first(where: { $0.name == "Unit" })
        XCTAssertEqual(unitField?.value, "C")
    }

    // MARK: - Bitfield Extraction

    func testBitfieldHighNibble() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Bitfield Test",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: "^01",
                      extraction: .init(method: "delimiter", delimiter: " "),
                      fields: [
                        .init(name: "hi", label: "High Nibble", index: 1,
                              values: ["1": "Request", "2": "Response"],
                              bits: .init(offset: 4, length: 4)),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // Flag byte 0x7E, frame [0x01, 0x2F], flag byte 0x7E
        let data = Data([0x7E, 0x01, 0x2F, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let hiField = messages[0].fields.first(where: { $0.name == "High Nibble" })
        XCTAssertNotNil(hiField)
        XCTAssertEqual(hiField?.value, "2 (Response)")
    }

    func testBitfieldLowNibble() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Bitfield Low",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: "^01",
                      extraction: .init(method: "delimiter", delimiter: " "),
                      fields: [
                        .init(name: "lo", label: "Low Nibble", index: 1,
                              bits: .init(offset: 0, length: 4)),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        let data = Data([0x7E, 0x01, 0xAB, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let loField = messages[0].fields.first(where: { $0.name == "Low Nibble" })
        XCTAssertNotNil(loField)
        XCTAssertEqual(loField?.value, "11")  // 0xB = 11
    }

    func testBitfieldSingleBit() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Single Bit",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: "^01",
                      extraction: .init(method: "delimiter", delimiter: " "),
                      fields: [
                        .init(name: "flag", label: "Flag", index: 1,
                              values: ["0": "Off", "1": "On"],
                              bits: .init(offset: 2, length: 1)),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // byte 1 = 0x04 = 0b00000100 → bit 2 = 1
        let data = Data([0x7E, 0x01, 0x04, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let flagField = messages[0].fields.first(where: { $0.name == "Flag" })
        XCTAssertEqual(flagField?.value, "1 (On)")
    }

    func testBitfieldFormatHex() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Format Test",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: "^01",
                      extraction: .init(method: "delimiter", delimiter: " "),
                      fields: [
                        .init(name: "val", label: "Value", index: 1, format: "hex"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        let data = Data([0x7E, 0x01, 0xFF, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        let valField = messages[0].fields.first(where: { $0.name == "Value" })
        XCTAssertEqual(valField?.value, "0xFF")
    }

    // MARK: - Sequential Extraction

    func testSequentialVarint() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Sequential",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "tag1", encoding: "varint"),
                        .init(name: "temp", label: "Temperature", encoding: "varint"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // varint 0x08 = 8, varint 0x96 0x01 = 150
        let data = Data([0x7E, 0x08, 0x96, 0x01, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let tag1 = messages[0].fields.first(where: { $0.name == "tag1" })
        XCTAssertEqual(tag1?.value, "8")

        let temp = messages[0].fields.first(where: { $0.name == "Temperature" })
        XCTAssertEqual(temp?.value, "150")
    }

    func testSequentialZigzag() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Zigzag",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "val", label: "Signed Value", encoding: "zigzag"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // zigzag: varint 3 → (3 >> 1) ^ -(3 & 1) = 1 ^ -1 = -2
        let data = Data([0x7E, 0x03, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        let valField = messages[0].fields.first(where: { $0.name == "Signed Value" })
        XCTAssertEqual(valField?.value, "-2")
    }

    func testSequentialUint16be() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Uint16",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "val", encoding: "uint16be"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        let data = Data([0x7E, 0x01, 0x00, 0x7E])  // 0x0100 = 256
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        let valField = messages[0].fields.first(where: { $0.name == "val" })
        XCTAssertEqual(valField?.value, "256")
    }

    func testSequentialFloat32le() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Float",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "val", encoding: "float32le"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // 42.0f in IEEE 754 LE = 0x00 0x00 0x28 0x42
        let floatBytes = withUnsafeBytes(of: Float(42.0).bitPattern.littleEndian) { Array($0) }
        var frameData = Data([0x7E])
        frameData.append(contentsOf: floatBytes)
        frameData.append(0x7E)
        let messages = decoder.decode(frameData, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        let valField = messages[0].fields.first(where: { $0.name == "val" })
        XCTAssertEqual(valField?.value, "42.00")
    }

    func testSequentialUtf8() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "UTF8",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "skip", byteCount: 1, encoding: "skip"),
                        .init(name: "text", byteCount: 3, encoding: "utf8"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // skip 1 byte, then "ABC"
        let data = Data([0x7E, 0xFF, 0x41, 0x42, 0x43, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        // skip field should not produce output
        XCTAssertEqual(messages[0].fields.count, 1)
        let textField = messages[0].fields.first(where: { $0.name == "text" })
        XCTAssertEqual(textField?.value, "ABC")
    }

    func testSequentialUtf8Prefixed() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "UTF8Prefixed",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: ".",
                      extraction: .init(method: "sequential"),
                      fields: [
                        .init(name: "topic", encoding: "utf8_prefixed"),
                      ]),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // length prefix: 0x00 0x05 = 5 bytes, then "hello"
        let data = Data([0x7E, 0x00, 0x05, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        let topicField = messages[0].fields.first(where: { $0.name == "topic" })
        XCTAssertEqual(topicField?.value, "hello")
    }

    // MARK: - Framing Tests

    func testNewlineFraming() {
        let decoder = makeDecoder()
        let data = "OK\r\nERROR\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    func testStartEndFraming() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "StartEnd",
            framing: .init(method: "startEnd", startPattern: ":", endPattern: "\r\n"),
            messageTypes: [
                .init(id: "msg", label: "Message", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        let data = ":0103006B00038E\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testByteFlagFraming() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "ByteFlag",
            framing: .init(method: "byteFlag", flagByte: "0x7E"),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        let data = Data([0x7E, 0x01, 0x03, 0x00, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testByteStuffing() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Stuffed",
            framing: .init(
                method: "byteFlag",
                flagByte: "0x7E",
                byteStuffing: .init(escapeChar: "0x7D", xorMask: "0x20")
            ),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // 7D 5E → 7E (flag byte in payload), 7D 5D → 7D (escape byte in payload)
        let data = Data([0x7E, 0x01, 0x7D, 0x5E, 0x7D, 0x5D, 0x02, 0x7E])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)

        // After de-stuffing: 01 7E 7D 02
        let rawText = messages[0].rawBytes
        let hexString = String(data: rawText, encoding: .utf8) ?? ""
        XCTAssertTrue(hexString.contains("7E"))
        XCTAssertTrue(hexString.contains("7D"))
    }

    // MARK: - COBS Byte Stuffing

    /// Helper to create a byteFlag decoder with COBS stuffing.
    private func makeCOBSDecoder(messageTypes: [ProtocolDictionaryDefinition.MessageTypeDef]? = nil) -> ProtocolDictionaryDecoder {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "COBS",
            framing: .init(
                method: "byteFlag",
                flagByte: "0x00",
                byteStuffing: .init(method: "cobs")
            ),
            messageTypes: messageTypes ?? [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        return ProtocolDictionaryDecoder(definition: def)
    }

    func testCOBSSimpleDecode() {
        // Original data: [0x01, 0x02, 0x03] — no zeros, single block
        // COBS encoded: [0x04, 0x01, 0x02, 0x03] (code=4: 3 bytes then implicit zero)
        // Framed: 0x00 [0x04, 0x01, 0x02, 0x03] 0x00
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x04, 0x01, 0x02, 0x03, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        // De-stuffed hex: "01 02 03 00" (implicit trailing zero from code < 0xFF)
        // But the implicit zero is only added when not at end of COBS data.
        // Since i == data.count after consuming, no trailing zero.
        // So decoded: "01 02 03"
        XCTAssertTrue(messages[0].rawBytes.count > 0)
    }

    func testCOBSWithEmbeddedZeros() {
        // Original data: [0x01, 0x00, 0x02]
        // COBS encoded: [0x02, 0x01, 0x02, 0x02] — block 1: code=2 (1 byte then zero), block 2: code=2 (1 byte then end)
        // Framed: 0x00 [0x02, 0x01, 0x02, 0x02] 0x00
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x02, 0x01, 0x02, 0x02, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        // After COBS decode: block 1 outputs [0x01] + implicit 0x00, block 2 outputs [0x02]
        // Result: [0x01, 0x00, 0x02]
        // Hex string: "01 00 02"
        let hex = String(data: messages[0].rawBytes, encoding: .utf8) ?? ""
        XCTAssertTrue(hex.contains("01 00 02"), "Got: \(hex)")
    }

    func testCOBSAllZeros() {
        // Original: [0x00, 0x00, 0x00]
        // COBS: [0x01, 0x01, 0x01, 0x01] — each zero becomes a code=1 block (0 data bytes + implicit zero)
        // The last 0x01 has implicit zero suppressed since it's at end of data
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x01, 0x01, 0x01, 0x01, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        // Decoded: [0x00, 0x00, 0x00]
        let hex = String(data: messages[0].rawBytes, encoding: .utf8) ?? ""
        XCTAssertTrue(hex.contains("00 00 00"), "Got: \(hex)")
    }

    func testCOBSSingleZero() {
        // Original: [0x00]
        // COBS: [0x01, 0x01] — code=1 (0 data bytes + implicit zero), code=1 at end (no zero appended)
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x01, 0x01, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        let hex = String(data: messages[0].rawBytes, encoding: .utf8) ?? ""
        XCTAssertTrue(hex.contains("00"), "Got: \(hex)")
    }

    func testCOBSMaxBlock() {
        // 254 non-zero bytes → code=0xFF (no implicit zero appended)
        var cobsPayload = Data([0xFF])  // code = 255: 254 data bytes, no implicit zero
        for i in 1...254 {
            cobsPayload.append(UInt8(i & 0xFF == 0 ? 1 : i & 0xFF))  // avoid zeros
        }
        var framed = Data([0x00])
        framed.append(cobsPayload)
        framed.append(0x00)

        let decoder = makeCOBSDecoder()
        let messages = decoder.decode(framed, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testCOBSMultipleFrames() {
        // Two COBS frames back to back
        // Frame 1: [0x05] → COBS: [0x02, 0x05]
        // Frame 2: [0x06] → COBS: [0x02, 0x06]
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x02, 0x05, 0x00, 0x02, 0x06, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    func testCOBSWithMessageTypeMatching() {
        // Verify COBS-decoded data gets correctly classified
        // Original data: [0x10, 0x03] — matches pattern "^10"
        // COBS encoded: [0x03, 0x10, 0x03]
        let decoder = makeCOBSDecoder(messageTypes: [
            .init(id: "cmd", label: "Command", pattern: "^10", color: "cyan"),
            .init(id: "other", label: "Other", pattern: ".", color: "gray"),
        ])
        let data = Data([0x00, 0x03, 0x10, 0x03, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("Command"), "Got: \(messages[0].summary)")
        XCTAssertEqual(messages[0].color, .cyan)
    }

    func testCOBSConsecutiveDecodes() {
        let decoder = makeCOBSDecoder()
        // First call: one complete frame
        let chunk1 = Data([0x00, 0x02, 0x05, 0x00])
        let m1 = decoder.decode(chunk1, direction: .rx)
        XCTAssertEqual(m1.count, 1)

        // Second call: another complete frame (decoder state preserved)
        let chunk2 = Data([0x00, 0x02, 0x06, 0x00])
        let m2 = decoder.decode(chunk2, direction: .rx)
        XCTAssertEqual(m2.count, 1)
    }

    func testCOBSEmptyFrame() {
        // Zero-length frame between two delimiters
        let decoder = makeCOBSDecoder()
        let data = Data([0x00, 0x00])
        let messages = decoder.decode(data, direction: .rx)
        // Empty frame should produce no messages
        XCTAssertTrue(messages.isEmpty)
    }

    func testLengthFieldFramingUint8() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "LengthField",
            framing: .init(
                method: "lengthField",
                lengthField: .init(headerSize: 2, lengthOffset: 1, lengthEncoding: "uint8")
            ),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // Header: [0x10, 0x03], then 3 payload bytes
        let data = Data([0x10, 0x03, 0xAA, 0xBB, 0xCC])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testLengthFieldFramingUint16be() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "LengthField16",
            framing: .init(
                method: "lengthField",
                lengthField: .init(headerSize: 6, lengthOffset: 4, lengthEncoding: "uint16be")
            ),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // MBAP-like: 6 header bytes, length at offset 4 = 0x0002 = 2 payload bytes
        let data = Data([0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x01, 0x03])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testLengthFieldFramingVarint() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Varint Length",
            framing: .init(
                method: "lengthField",
                lengthField: .init(headerSize: 1, lengthOffset: 1, lengthEncoding: "varint")
            ),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)
        // MQTT-like: 1 header byte, varint length 3, then 3 payload bytes
        let data = Data([0x30, 0x03, 0xAA, 0xBB, 0xCC])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testPartialLengthFieldBuffering() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Partial",
            framing: .init(
                method: "lengthField",
                lengthField: .init(headerSize: 2, lengthOffset: 1, lengthEncoding: "uint8")
            ),
            messageTypes: [
                .init(id: "msg", label: "Frame", pattern: "."),
            ]
        )
        let decoder = ProtocolDictionaryDecoder(definition: def)

        // Send partial header
        let part1 = Data([0x10])
        let m1 = decoder.decode(part1, direction: .rx)
        XCTAssertTrue(m1.isEmpty)

        // Send rest of header + partial payload
        let part2 = Data([0x03, 0xAA])
        let m2 = decoder.decode(part2, direction: .rx)
        XCTAssertTrue(m2.isEmpty)

        // Send rest of payload
        let part3 = Data([0xBB, 0xCC])
        let m3 = decoder.decode(part3, direction: .rx)
        XCTAssertEqual(m3.count, 1)
    }

    // MARK: - Direction Filtering

    func testDirectionFiltering() {
        let decoder = makeDecoder()

        // +CSQ response should only match on RX, not TX
        let txData = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let txMessages = decoder.decode(txData, direction: .tx)
        // Should NOT match csq-resp (rx-only), falls through to unclassified (gray)
        XCTAssertEqual(txMessages.count, 1)
        XCTAssertEqual(txMessages[0].color, .gray)

        // AT command should match on TX
        let atData = "AT+CSQ\r\n".data(using: .utf8)!
        let atMessages = decoder.decode(atData, direction: .tx)
        XCTAssertEqual(atMessages.count, 1)
        XCTAssertEqual(atMessages[0].color, .cyan)  // tx-at pattern

        // +CSQ response matches on RX
        let rxData = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let rxMessages = decoder.decode(rxData, direction: .rx)
        XCTAssertEqual(rxMessages.count, 1)
        XCTAssertEqual(rxMessages[0].color, .cyan)  // csq-resp uses "network" category → cyan
    }

    func testBothDirectionsPattern() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Both",
            messageTypes: [
                .init(id: "msg", label: "Msg", pattern: "^HELLO"),
            ]
        )
        let decoder = makeDecoder(def)

        let rxData = "HELLO\r\n".data(using: .utf8)!
        let txData = "HELLO\r\n".data(using: .utf8)!
        XCTAssertEqual(decoder.decode(rxData, direction: .rx).count, 1)
        XCTAssertEqual(decoder.decode(txData, direction: .tx).count, 1)
    }

    // MARK: - First Match Wins

    func testFirstMatchWins() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Priority",
            messageTypes: [
                .init(id: "specific", label: "Specific", pattern: "^CMD1", color: "green"),
                .init(id: "general", label: "General", pattern: "^CMD", color: "red"),
            ]
        )
        let decoder = makeDecoder(def)
        let data = "CMD1\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .green)  // specific match wins
    }

    // MARK: - Buffering

    func testPartialLineBuffering() {
        let decoder = makeDecoder()
        let part1 = "+CS".data(using: .utf8)!
        let messages1 = decoder.decode(part1, direction: .rx)
        XCTAssertTrue(messages1.isEmpty)

        let part2 = "Q: 15,99\r\n".data(using: .utf8)!
        let messages2 = decoder.decode(part2, direction: .rx)
        XCTAssertEqual(messages2.count, 1)
    }

    func testMultipleLinesInOneChunk() {
        let decoder = makeDecoder()
        let data = "+CSQ: 15,99\r\nOK\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    func testResetClearsBuffers() {
        let decoder = makeDecoder()
        let partial = "+CS".data(using: .utf8)!
        _ = decoder.decode(partial, direction: .rx)
        decoder.reset()

        let data = "OK\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].summary, "OK")
    }

    func testSeparateTXRXBuffers() {
        let decoder = makeDecoder()

        // Partial TX
        let txPart = "AT+C".data(using: .utf8)!
        _ = decoder.decode(txPart, direction: .tx)

        // Full RX should not be affected by TX buffer
        let rxData = "OK\r\n".data(using: .utf8)!
        let rxMessages = decoder.decode(rxData, direction: .rx)
        XCTAssertEqual(rxMessages.count, 1)

        // Complete TX
        let txPart2 = "SQ\r\n".data(using: .utf8)!
        let txMessages = decoder.decode(txPart2, direction: .tx)
        XCTAssertEqual(txMessages.count, 1)
    }

    // MARK: - ANSI Injection

    func testColorizeProducesANSI() {
        let decoder = makeDecoder()
        let data = "OK\r\n".data(using: .utf8)!
        let colorized = decoder.colorize(data, direction: .rx)
        guard let colorized, let str = String(data: colorized, encoding: .utf8) else {
            XCTFail("Expected colorized output")
            return
        }
        XCTAssertTrue(str.contains("\u{1B}[32m"), "Should contain green ANSI code")
        XCTAssertTrue(str.contains("\u{1B}[0m"), "Should contain reset code")
    }

    func testColorizeWithCategoryColor() {
        let decoder = makeDecoder()
        let data = "+CPIN: READY\r\n".data(using: .utf8)!
        let colorized = decoder.colorize(data, direction: .rx)
        guard let colorized, let str = String(data: colorized, encoding: .utf8) else {
            XCTFail("Expected colorized output")
            return
        }
        XCTAssertTrue(str.contains("\u{1B}[35m"), "Should contain magenta ANSI code")
    }

    // MARK: - Edge Cases

    func testEmptyMessageTypes() {
        let decoder = makeDecoder(minimalDefinition())
        let data = "AT+CSQ\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .tx)
        XCTAssertEqual(messages.count, 1)
        // Should produce a plain message since no patterns match
        XCTAssertEqual(messages[0].color, .gray)
    }

    func testInvalidRegexSkipped() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Bad Regex",
            messageTypes: [
                .init(id: "bad", label: "Bad", pattern: "[invalid"),  // invalid regex
                .init(id: "good", label: "Good", pattern: "^HELLO", color: "green"),
            ]
        )
        let decoder = makeDecoder(def)
        let data = "HELLO\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .green)  // bad pattern skipped
    }

    func testLargeDefinition() {
        var def = minimalDefinition()
        for i in 0..<1000 {
            def.messageTypes.append(.init(id: "cmd\(i)", label: "Command \(i)", pattern: "^CMD\(i)$", color: "cyan"))
        }
        let decoder = ProtocolDictionaryDecoder(definition: def)
        XCTAssertEqual(decoder.name, "Minimal")

        let data = "CMD500\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].summary, "Command 500")
    }

    func testCaseInsensitiveMatching() {
        let decoder = makeDecoder()
        let data = "+csq: 15,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        // Should match because caseSensitive is false
        XCTAssertTrue(messages[0].fields.contains(where: { $0.name == "RSSI" }))
    }

    func testCaseSensitiveMatching() {
        let decoder = makeDecoder(nmeaDefinition())  // caseSensitive: true
        let data = "$gpgga,123519,4807.038,N\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        // Should NOT match GPGGA pattern because case-sensitive
        XCTAssertTrue(messages[0].fields.isEmpty)  // no fields = no match to GPGGA pattern
    }

    func testUnicodeInMessages() {
        let def = ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: "Unicode",
            messageTypes: [
                .init(id: "msg", label: "Signal ≥ -51 dBm", pattern: "^SIG", color: "green"),
            ]
        )
        let decoder = makeDecoder(def)
        let data = "SIG: test\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].summary, "Signal ≥ -51 dBm")
    }

    func testDirectionPreserved() {
        let decoder = makeDecoder()
        let txData = "AT+CSQ\r\n".data(using: .utf8)!
        let rxData = "+CSQ: 15,99\r\n".data(using: .utf8)!

        let txMsgs = decoder.decode(txData, direction: .tx)
        let rxMsgs = decoder.decode(rxData, direction: .rx)

        XCTAssertEqual(txMsgs[0].direction, .tx)
        XCTAssertEqual(rxMsgs[0].direction, .rx)
    }

    // MARK: - Error Lookup

    func testErrorLookupKnownCode() {
        let decoder = makeDecoder()
        // The CME error pattern just extracts the code, not auto-resolves from errors dict
        // Error lookup in the generic decoder works via the fields' value map mechanism
        let data = "+CME ERROR: 10\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red)
    }

    // MARK: - DecoderStore Integration

    func testDecoderStoreImportAndBuild() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let fileURL = tempDir.appendingPathComponent("decoders.json")
        let decodersDir = tempDir.appendingPathComponent("decoders")

        let store = DecoderStore(fileURL: fileURL, decodersDir: decodersDir)

        // Write a sample dictionary file
        let def = atModemDefinition()
        let data = try JSONEncoder().encode(def)
        let dictFile = tempDir.appendingPathComponent("test-dict.json")
        try data.write(to: dictFile)

        // Import
        try store.importProtocolDictionary(from: dictFile)
        XCTAssertEqual(store.protocolDictionaries.count, 1)
        XCTAssertEqual(store.protocolDictionaries[0].name, "Test AT Modem")

        // Build should include protocol dictionary decoder
        let decoders = store.buildDecoders()
        let dictDecoder = decoders.first(where: { $0.decoderID.hasPrefix("proto-dict-") })
        XCTAssertNotNil(dictDecoder)

        // Delete
        store.deleteProtocolDictionary(store.protocolDictionaries[0])
        XCTAssertTrue(store.protocolDictionaries.isEmpty)
    }

    func testDecoderStoreExport() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let store = DecoderStore(
            fileURL: tempDir.appendingPathComponent("decoders.json"),
            decodersDir: tempDir.appendingPathComponent("decoders")
        )

        let def = atModemDefinition()
        store.protocolDictionaries.append(def)

        let exportURL = tempDir.appendingPathComponent("exported.json")
        try store.exportProtocolDictionary(def, to: exportURL)

        let loaded = try ProtocolDictionaryDecoder.loadDefinition(from: exportURL)
        XCTAssertEqual(loaded.name, "Test AT Modem")
    }

    func testDecoderStoreLegacyATMigration() throws {
        let tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let legacyJSON = """
        {
            "type": "at-dictionary",
            "name": "Legacy Test",
            "commands": {
                "+CSQ": { "description": "Signal" }
            }
        }
        """
        let dictFile = tempDir.appendingPathComponent("legacy.json")
        try legacyJSON.data(using: .utf8)!.write(to: dictFile)

        let store = DecoderStore(
            fileURL: tempDir.appendingPathComponent("decoders.json"),
            decodersDir: tempDir.appendingPathComponent("decoders")
        )

        // Import legacy AT dictionary — should auto-migrate
        try store.importProtocolDictionary(from: dictFile)
        XCTAssertEqual(store.protocolDictionaries.count, 1)
        XCTAssertEqual(store.protocolDictionaries[0].name, "Legacy Test")
        XCTAssertEqual(store.protocolDictionaries[0].type, "protocol-dictionary")
    }
}
