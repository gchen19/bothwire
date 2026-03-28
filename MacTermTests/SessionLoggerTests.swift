import XCTest
@testable import MacTerm

final class SessionLoggerTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("SessionLoggerTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    private func logFileURL(_ name: String = "test.log") -> URL {
        tmpDir.appendingPathComponent(name)
    }

    // MARK: - Raw Mode

    func testRawModeWritesExactBytes() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .raw)
        try logger.start()
        let data = Data("Hello, World!".utf8)
        logger.log(data)
        logger.stop()  // stop() drains the IO queue

        let contents = try Data(contentsOf: logFileURL())
        XCTAssertEqual(contents, data)
    }

    func testRawModeMultipleCallsAppend() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .raw)
        try logger.start()
        logger.log(Data("Hello".utf8))
        logger.log(Data(", World!".utf8))
        logger.stop()  // stop() drains the IO queue

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        XCTAssertEqual(contents, "Hello, World!")
    }

    // MARK: - Timestamped Mode

    func testTimestampedModeStartWritesHeader() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.stop()

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        XCTAssertTrue(contents.contains("--- Session log started at"))
        XCTAssertTrue(contents.contains("--- Session log ended at"))
    }

    func testTimestampedModeNewlineProducesTimestampedLine() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.log(Data("test line\n".utf8))
        logger.stop()

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        let lines = contents.components(separatedBy: "\n").filter { !$0.isEmpty }
        // Header, timestamped line, footer
        XCTAssertGreaterThanOrEqual(lines.count, 3)
        // The data line should have a timestamp prefix
        let dataLine = lines[1]
        XCTAssertTrue(dataLine.hasPrefix("["), "Line should start with timestamp bracket")
        XCTAssertTrue(dataLine.contains("test line"))
    }

    func testTimestampedModeBuffersUntilNewline() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.log(Data("partial".utf8))
        logger._flushForTesting()  // Ensure log() has executed on IO queue

        // Read file contents at this point (only header should be there)
        let midContents = try String(contentsOf: logFileURL(), encoding: .utf8)
        XCTAssertFalse(midContents.contains("partial"), "Partial line should be buffered")

        // Now send newline
        logger.log(Data("\n".utf8))
        logger.stop()

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        XCTAssertTrue(contents.contains("partial"))
    }

    func testTimestampedModeMultipleNewlines() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.log(Data("line1\nline2\nline3\n".utf8))
        logger.stop()

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        let bracketLines = contents.components(separatedBy: "\n").filter { $0.hasPrefix("[") }
        XCTAssertEqual(bracketLines.count, 3, "Should have 3 timestamped data lines")
    }

    func testTimestampedModeStopFlushesBuffer() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.log(Data("unflushed data".utf8))
        logger.stop()

        let contents = try String(contentsOf: logFileURL(), encoding: .utf8)
        XCTAssertTrue(contents.contains("unflushed data"), "stop() should flush remaining buffer")
        XCTAssertTrue(contents.contains("--- Session log ended at"))
    }

    // MARK: - isActive

    func testIsActive() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .raw)
        XCTAssertFalse(logger.isActive)
        try logger.start()
        XCTAssertTrue(logger.isActive)
        logger.stop()
        XCTAssertFalse(logger.isActive)
    }

    // MARK: - Idempotent stop

    func testDoubleStopDoesNotCrash() throws {
        let logger = SessionLogger(fileURL: logFileURL(), format: .timestamped)
        try logger.start()
        logger.log(Data("data\n".utf8))
        logger.stop()
        logger.stop() // should not crash
        XCTAssertFalse(logger.isActive)
    }

    // MARK: - Large File Tests

    func testRawMode1MBSingleWrite() throws {
        let logger = SessionLogger(fileURL: logFileURL("large.log"), format: .raw)
        try logger.start()
        let oneMB = Data(repeating: 0x42, count: 1_048_576)
        logger.log(oneMB)
        logger.stop()

        let attrs = try FileManager.default.attributesOfItem(atPath: logFileURL("large.log").path)
        let fileSize = attrs[.size] as! Int
        XCTAssertEqual(fileSize, 1_048_576, "Output file should be exactly 1MB")
    }

    func testRawMode10000SmallWrites() throws {
        let logger = SessionLogger(fileURL: logFileURL("many.log"), format: .raw)
        try logger.start()
        let chunk = Data(repeating: 0x43, count: 100)
        for _ in 0..<10_000 {
            logger.log(chunk)
        }
        logger.stop()

        let attrs = try FileManager.default.attributesOfItem(atPath: logFileURL("many.log").path)
        let fileSize = attrs[.size] as! Int
        XCTAssertEqual(fileSize, 1_000_000, "10,000 × 100 bytes = 1,000,000 bytes")
    }

    func testTimestampedMode10000Lines() throws {
        let logger = SessionLogger(fileURL: logFileURL("ts-many.log"), format: .timestamped)
        try logger.start()
        let lineData = (String(repeating: "X", count: 100) + "\n").data(using: .utf8)!
        for _ in 0..<10_000 {
            logger.log(lineData)
        }
        logger.stop()

        let contents = try String(contentsOf: logFileURL("ts-many.log"), encoding: .utf8)
        let bracketLines = contents.components(separatedBy: "\n").filter { $0.hasPrefix("[") }
        XCTAssertEqual(bracketLines.count, 10_000, "Every line should get a timestamp prefix")
    }

    // MARK: - Safety Flush (16KB limit)

    func testSafetyFlushTriggers() throws {
        let logger = SessionLogger(fileURL: logFileURL("safety.log"), format: .timestamped)
        try logger.start()

        // Write exactly maxLineBufferSize bytes without a newline
        let bigChunk = Data(repeating: 0x41, count: SessionLogger.maxLineBufferSize)
        logger.log(bigChunk)
        logger._flushForTesting()  // Ensure log() has executed on IO queue

        // The buffer should have been flushed (safety flush triggered)
        let midContents = try Data(contentsOf: logFileURL("safety.log"))
        // Should contain more than just the header — the flushed data should be there
        XCTAssertGreaterThan(midContents.count, SessionLogger.maxLineBufferSize / 2,
                             "Safety flush should have written the large buffer")

        logger.stop()
    }

    func testDataUnderSafetyLimitStaysBuffered() throws {
        let logger = SessionLogger(fileURL: logFileURL("under.log"), format: .timestamped)
        try logger.start()

        // Write just under the limit without a newline
        let chunk = Data(repeating: 0x41, count: SessionLogger.maxLineBufferSize - 1)
        logger.log(chunk)
        logger._flushForTesting()  // Ensure log() has executed on IO queue

        // Read file — should only contain the header, data should be buffered
        let midContents = try String(contentsOf: logFileURL("under.log"), encoding: .utf8)
        let headerOnly = midContents.components(separatedBy: "\n").filter { !$0.isEmpty }
        XCTAssertEqual(headerOnly.count, 1, "Only header should be written; data stays buffered")

        logger.stop()

        // After stop, buffer should be flushed
        let finalContents = try String(contentsOf: logFileURL("under.log"), encoding: .utf8)
        XCTAssertGreaterThan(finalContents.count, SessionLogger.maxLineBufferSize / 2,
                             "stop() should flush the buffered data")
    }
}
