import XCTest
@testable import MacTerm

final class CompanionLoggerTests: XCTestCase {
    var tempDir: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("CompanionLoggerTests-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - File Lifecycle

    func testStartCreatesFile() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)

        try logger.start(header: "--- header ---")

        XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
        let content = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(content.hasPrefix("--- header ---\n"))
        logger.stop()
    }

    func testLogAppendsLines() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        try logger.start(header: "HEADER")

        logger.log("line one")
        logger.log("line two")
        logger.stop()

        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.components(separatedBy: "\n")
        // HEADER, line one, line two, (empty trailing from last \n)
        XCTAssertEqual(lines[0], "HEADER")
        XCTAssertEqual(lines[1], "line one")
        XCTAssertEqual(lines[2], "line two")
    }

    func testStopWritesFooter() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        try logger.start(header: "START")

        logger.log("data")
        logger.stop(footer: "END")

        let content = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(content.hasSuffix("END\n"))
        XCTAssertFalse(logger.isActive)
    }

    func testIsActive() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        XCTAssertFalse(logger.isActive)

        try logger.start(header: "H")
        XCTAssertTrue(logger.isActive)

        logger.stop()
        XCTAssertFalse(logger.isActive)
    }

    // MARK: - Formatting Helpers

    func testFormatDecoderMessage() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 123),
            direction: .tx,
            decoderName: "AT Commands",
            summary: "AT+CSQ",
            color: .cyan,
            fields: [
                DecodedField(name: "Signal Quality", value: "20", color: nil),
                DecodedField(name: "BER", value: "0", color: nil)
            ],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessage(msg)
        XCTAssertTrue(result.contains("[AT Commands]"))
        XCTAssertTrue(result.contains("TX"))
        XCTAssertTrue(result.contains("AT+CSQ"))
        XCTAssertTrue(result.contains("  Signal Quality: 20"))
        XCTAssertTrue(result.contains("  BER: 0"))
    }

    func testFormatDecoderMessageNoFields() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 10, minute: 0, second: 0, ms: 0),
            direction: .rx,
            decoderName: "NMEA",
            summary: "$GPGGA",
            color: .green,
            fields: [],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessage(msg)
        XCTAssertTrue(result.contains("RX"))
        XCTAssertTrue(result.contains("[NMEA]"))
        XCTAssertTrue(result.contains("$GPGGA"))
        // No field lines — should be a single line
        XCTAssertFalse(result.contains("\n"))
    }

    func testFormatTrafficEntry() {
        let entry = TrafficEntry(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 200),
            direction: .aToB,
            data: Data([0x48, 0x65, 0x6C, 0x6C, 0x6F])
        )

        let result = CompanionLogger.formatTrafficEntry(entry)
        XCTAssertTrue(result.contains("A\u{2192}B"))
        XCTAssertTrue(result.contains("48 65 6C 6C 6F"))
        XCTAssertTrue(result.contains("Hello"))
    }

    // MARK: - Companion URL

    func testCompanionURL() {
        let base = URL(fileURLWithPath: "/path/to/MySession-2026-02-28.log")

        let decoderURL = CompanionLogger.companionURL(base, suffix: "decoder")
        XCTAssertEqual(decoderURL.lastPathComponent, "MySession-2026-02-28.decoder.log")
        XCTAssertEqual(decoderURL.deletingLastPathComponent().path, "/path/to")

        let hexURL = CompanionLogger.companionURL(base, suffix: "hex")
        XCTAssertEqual(hexURL.lastPathComponent, "MySession-2026-02-28.hex.log")

        let trafficURL = CompanionLogger.companionURL(base, suffix: "traffic")
        XCTAssertEqual(trafficURL.lastPathComponent, "MySession-2026-02-28.traffic.log")
    }

    // MARK: - Callback Integration

    func testHexStoreOnLinesFlushed() {
        let store = HexDataStore()
        var flushedLines: [HexLine] = []
        store.onLinesFlushed = { lines in
            flushedLines.append(contentsOf: lines)
        }

        // Add 16 bytes to trigger drainPending (full line)
        store.appendRX(Data(repeating: 0x41, count: 16))
        XCTAssertEqual(flushedLines.count, 1)
        XCTAssertEqual(flushedLines[0].bytes.count, 16)

        // Add partial then flush
        flushedLines.removeAll()
        store.appendTX(Data([0x42, 0x43]))
        XCTAssertEqual(flushedLines.count, 0)  // Not flushed yet
        store.flushPending()
        XCTAssertEqual(flushedLines.count, 1)
        XCTAssertEqual(flushedLines[0].bytes, [0x42, 0x43])

        store.onLinesFlushed = nil
    }

    func testTrafficStoreOnEntriesFlushed() {
        let store = RouterTrafficStore(maxEntries: 1000)
        var flushedEntries: [TrafficEntry] = []
        store.onEntriesFlushed = { entries in
            flushedEntries.append(contentsOf: entries)
        }

        store.append(data: Data([0x01, 0x02]), direction: .aToB)
        // Force flush (normally timer-driven)
        store.flush()
        XCTAssertEqual(flushedEntries.count, 1)
        XCTAssertEqual(flushedEntries[0].data, Data([0x01, 0x02]))

        store.onEntriesFlushed = nil
    }

    func testDecoderEngineOnMessagesDecoded() {
        let engine = DecoderEngine()
        var callbackInvoked = false

        engine.onMessagesDecoded = { messages in
            callbackInvoked = true
        }

        // Verify callback property can be set and cleared
        XCTAssertNotNil(engine.onMessagesDecoded)
        engine.onMessagesDecoded = nil
        XCTAssertNil(engine.onMessagesDecoded)

        // Verify callback is not invoked when nil
        XCTAssertFalse(callbackInvoked)
    }

    // MARK: - Helpers

    private func makeDate(hour: Int, minute: Int, second: Int, ms: Int) -> Date {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone.current
        var components = DateComponents()
        components.year = 2026
        components.month = 2
        components.day = 28
        components.hour = hour
        components.minute = minute
        components.second = second
        components.nanosecond = ms * 1_000_000
        return cal.date(from: components)!
    }
}
