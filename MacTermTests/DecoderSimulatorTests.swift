import XCTest
@testable import MacTerm

final class DecoderSimulatorTests: XCTestCase {

    private var store: DecoderStore!
    private var tempDir: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        let fileURL = tempDir.appendingPathComponent("decoders.json")
        let decodersDir = tempDir.appendingPathComponent("decoders")
        store = DecoderStore(fileURL: fileURL, decodersDir: decodersDir)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - Decoder Creation

    func testDecoderCreationATCommands() {
        let decoder = DecoderSimulatorView.createDecoder(id: "at-commands", store: store)
        XCTAssertNotNil(decoder)
        XCTAssertTrue(decoder is ATCommandDecoder)
        XCTAssertEqual(decoder?.decoderID, "at-commands")
    }

    func testDecoderCreationNMEA() {
        let decoder = DecoderSimulatorView.createDecoder(id: "nmea-0183", store: store)
        XCTAssertNotNil(decoder)
        XCTAssertTrue(decoder is NMEADecoder)
        XCTAssertEqual(decoder?.decoderID, "nmea-0183")
    }

    func testDecoderCreationFrame() {
        let format = FrameFormat.defaultFormat
        store.saveFrameFormat(format)
        let id = "frame-\(format.id.uuidString)"
        let decoder = DecoderSimulatorView.createDecoder(id: id, store: store)
        XCTAssertNotNil(decoder)
        XCTAssertTrue(decoder is FrameDecoder)
    }

    func testDecoderCreationUnknownReturnsNil() {
        let decoder = DecoderSimulatorView.createDecoder(id: "nonexistent", store: store)
        XCTAssertNil(decoder)
    }

    // MARK: - Hex Parsing

    func testHexStringToData() {
        let data = DecoderSimulatorView.parseHexString("AA 55 03")
        XCTAssertNotNil(data)
        XCTAssertEqual(data, Data([0xAA, 0x55, 0x03]))
    }

    func testHexStringToDataSingleByte() {
        let data = DecoderSimulatorView.parseHexString("FF")
        XCTAssertNotNil(data)
        XCTAssertEqual(data, Data([0xFF]))
    }

    func testHexStringInvalidReturnsNil() {
        let data = DecoderSimulatorView.parseHexString("ZZ QQ")
        XCTAssertNil(data)
    }

    func testHexStringEmptyReturnsNil() {
        let data = DecoderSimulatorView.parseHexString("   ")
        XCTAssertNil(data)
    }

    // MARK: - Presets

    func testPresetsExistForBuiltInDecoders() {
        let atPresets = DecoderSimulatorView.presets(for: "at-commands", store: store)
        XCTAssertGreaterThanOrEqual(atPresets.count, 1, "AT Commands should have at least 1 preset")

        let nmeaPresets = DecoderSimulatorView.presets(for: "nmea-0183", store: store)
        XCTAssertGreaterThanOrEqual(nmeaPresets.count, 1, "NMEA should have at least 1 preset")
    }

    func testPresetsExistForFrameDecoder() {
        let format = FrameFormat.defaultFormat
        store.saveFrameFormat(format)
        let id = "frame-\(format.id.uuidString)"
        let presets = DecoderSimulatorView.presets(for: id, store: store)
        XCTAssertGreaterThanOrEqual(presets.count, 1, "Frame decoders should have at least 1 preset")
        XCTAssertTrue(presets[0].isHex, "Frame preset should use hex mode")
    }

    func testNoPresetsForUnknownDecoder() {
        let presets = DecoderSimulatorView.presets(for: "unknown", store: store)
        XCTAssertTrue(presets.isEmpty)
    }

    // MARK: - AT Command Preset Produces Messages

    func testATPresetProducesMessages() {
        let decoder = ATCommandDecoder()
        let presets = DecoderSimulatorView.presets(for: "at-commands", store: store)
        let preset = presets.first { $0.name == "AT Session" }!

        var messages: [DecodedMessage] = []
        for step in preset.steps {
            let data = step.text.data(using: .utf8)!
            messages.append(contentsOf: decoder.decode(data, direction: step.direction))
        }

        XCTAssertGreaterThanOrEqual(messages.count, 3, "AT Session should produce multiple messages")

        // First message should be an AT command (cyan)
        let atCmd = messages.first { $0.summary.contains("Command:") }
        XCTAssertNotNil(atCmd, "Should have an AT command message")
        XCTAssertEqual(atCmd?.color, .cyan)

        // Should have an OK response (green)
        let okMsg = messages.first { $0.summary == "OK" }
        XCTAssertNotNil(okMsg, "Should have an OK message")
        XCTAssertEqual(okMsg?.color, .green)
    }

    // MARK: - NMEA Preset Produces Messages

    func testNMEAPresetProducesMessages() {
        let decoder = NMEADecoder()
        let presets = DecoderSimulatorView.presets(for: "nmea-0183", store: store)
        let preset = presets.first { $0.name == "GPS Fix" }!

        var messages: [DecodedMessage] = []
        for step in preset.steps {
            let data = step.text.data(using: .utf8)!
            messages.append(contentsOf: decoder.decode(data, direction: step.direction))
        }

        XCTAssertEqual(messages.count, 1, "GPS Fix preset should produce 1 message")
        XCTAssertTrue(messages[0].fields.count > 2, "NMEA message should have parsed fields")
    }

    func testNMEAPresetChecksumValid() {
        let decoder = NMEADecoder()
        let presets = DecoderSimulatorView.presets(for: "nmea-0183", store: store)
        let preset = presets.first { $0.name == "GPS Fix" }!

        var messages: [DecodedMessage] = []
        for step in preset.steps {
            let data = step.text.data(using: .utf8)!
            messages.append(contentsOf: decoder.decode(data, direction: step.direction))
        }

        XCTAssertEqual(messages.count, 1)
        // Valid checksum → cyan color, not red
        XCTAssertEqual(messages[0].color, .cyan, "Preset checksum should be valid (cyan, not red)")
    }

    // MARK: - Frame Preset Produces Messages

    func testFramePresetProducesMessages() {
        let format = FrameFormat.defaultFormat
        store.saveFrameFormat(format)
        let id = "frame-\(format.id.uuidString)"

        let decoder = DecoderSimulatorView.createDecoder(id: id, store: store) as! FrameDecoder
        let presets = DecoderSimulatorView.presets(for: id, store: store)
        let preset = presets[0]

        var messages: [DecodedMessage] = []
        for step in preset.steps {
            let data = DecoderSimulatorView.parseHexString(step.text)!
            messages.append(contentsOf: decoder.decode(data, direction: step.direction))
        }

        XCTAssertEqual(messages.count, 1, "Frame preset should produce 1 message")
        XCTAssertEqual(messages[0].color, .cyan, "Frame preset checksum should be valid")
    }
}
