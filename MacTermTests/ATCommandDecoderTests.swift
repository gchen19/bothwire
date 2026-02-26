import XCTest
@testable import MacTerm

final class ATCommandDecoderTests: XCTestCase {

    var decoder: ATCommandDecoder!

    override func setUp() {
        super.setUp()
        decoder = ATCommandDecoder()
    }

    // MARK: - Basic Classification

    func testATCommandDetectedAsCyan() {
        let data = "AT\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .tx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .cyan)
        XCTAssertTrue(messages[0].summary.contains("Command"))
    }

    func testATCommandWithParams() {
        let data = "AT+CGMI\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .tx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .cyan)
        XCTAssertTrue(messages[0].summary.contains("AT+CGMI"))
    }

    func testOKResponseIsGreen() {
        let data = "OK\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .green)
        XCTAssertEqual(messages[0].summary, "OK")
    }

    func testERRORResponseIsRed() {
        let data = "ERROR\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .red)
        XCTAssertTrue(messages[0].summary.contains("Error"))
    }

    func testCMEErrorIsRed() {
        let data = "+CME ERROR: 10\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .red)
    }

    func testCMSErrorIsRed() {
        let data = "+CMS ERROR: 500\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .red)
    }

    func testURCIsYellow() {
        let data = "+CREG: 1,5\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .yellow)
        XCTAssertTrue(messages[0].summary.contains("URC"))
    }

    func testPlainResponseIsGray() {
        let data = "SAMSUNG\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .gray)
    }

    // MARK: - Line Buffering

    func testPartialLineIsBuffered() {
        // Send partial data without line ending
        let part1 = "AT+CG".data(using: .utf8)!
        let messages1 = decoder.decode(part1, direction: .tx)
        XCTAssertTrue(messages1.isEmpty, "Partial line should not produce a message")

        // Complete the line
        let part2 = "MI\r\n".data(using: .utf8)!
        let messages2 = decoder.decode(part2, direction: .tx)
        guard messages2.count == 1 else {
            XCTFail("Expected 1 message, got \(messages2.count)")
            return
        }
        XCTAssertTrue(messages2[0].summary.contains("AT+CGMI"))
    }

    func testMultipleLinesInOneChunk() {
        let data = "OK\r\n+CREG: 1\r\nERROR\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 3 else {
            XCTFail("Expected 3 messages, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].color, .green)  // OK
        XCTAssertEqual(messages[1].color, .yellow)  // +CREG URC
        XCTAssertEqual(messages[2].color, .red)     // ERROR
    }

    // MARK: - URC Field Parsing

    func testURCFieldParsing() {
        let data = "+CSQ: 15,99\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        let fields = messages[0].fields
        guard fields.count >= 2 else {
            XCTFail("Should have command and param fields, got \(fields.count)")
            return
        }
        XCTAssertEqual(fields[0].name, "Command")
        XCTAssertEqual(fields[0].value, "+CSQ")
    }

    // MARK: - Direction

    func testDirectionTracking() {
        let txData = "AT\r\n".data(using: .utf8)!
        let rxData = "OK\r\n".data(using: .utf8)!

        let txMsgs = decoder.decode(txData, direction: .tx)
        let rxMsgs = decoder.decode(rxData, direction: .rx)

        guard !txMsgs.isEmpty, !rxMsgs.isEmpty else {
            XCTFail("Expected messages from both directions")
            return
        }
        XCTAssertEqual(txMsgs[0].direction, .tx)
        XCTAssertEqual(rxMsgs[0].direction, .rx)
    }

    // MARK: - ANSI Colorize

    func testColorizeProducesANSICodes() {
        let data = "OK\r\n".data(using: .utf8)!
        let colorized = decoder.colorize(data, direction: .rx)
        guard let colorized, let str = String(data: colorized, encoding: .utf8) else {
            XCTFail("Expected colorized output")
            return
        }
        XCTAssertTrue(str.contains("\u{1B}[32m"), "Should contain green ANSI code")
        XCTAssertTrue(str.contains("\u{1B}[0m"), "Should contain reset code")
    }

    func testColorizeErrorIsRed() {
        let data = "ERROR\r\n".data(using: .utf8)!
        let colorized = decoder.colorize(data, direction: .rx)
        guard let colorized, let str = String(data: colorized, encoding: .utf8) else {
            XCTFail("Expected colorized output")
            return
        }
        XCTAssertTrue(str.contains("\u{1B}[31m"), "Should contain red ANSI code")
    }

    // MARK: - Reset

    func testResetClearsBuffers() {
        // Buffer partial data
        let partial = "AT+CG".data(using: .utf8)!
        _ = decoder.decode(partial, direction: .tx)

        // Reset
        decoder.reset()

        // New data should not include old partial
        let newData = "OK\r\n".data(using: .utf8)!
        let messages = decoder.decode(newData, direction: .rx)
        guard messages.count == 1 else {
            XCTFail("Expected 1 message, got \(messages.count)")
            return
        }
        XCTAssertEqual(messages[0].summary, "OK")
    }

    // MARK: - Metadata

    func testDecoderMetadata() {
        XCTAssertEqual(decoder.name, "AT Commands")
        XCTAssertEqual(decoder.decoderID, "at-commands")
        XCTAssertTrue(decoder.supportsANSIInjection)
    }
}
