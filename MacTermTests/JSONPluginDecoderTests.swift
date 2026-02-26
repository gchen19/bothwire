import XCTest
@testable import MacTerm

final class JSONPluginDecoderTests: XCTestCase {

    // MARK: - Regex Rule Matching

    func testRegexRuleMatches() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Temperature",
                    pattern: "TEMP:\\s*\\d+",
                    color: "cyan"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let data = "TEMP: 25\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan)
        XCTAssertTrue(messages[0].summary.contains("Temperature"))
    }

    func testRegexNoMatch() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Temperature",
                    pattern: "TEMP:\\s*\\d+",
                    color: "cyan"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let data = "HUMIDITY: 50\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertTrue(messages.isEmpty)
    }

    // MARK: - Multiple Rules

    func testFirstMatchingRuleWins() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Error",
                    pattern: "ERROR",
                    color: "red"
                ),
                JSONDecoderDefinition.DecoderRule(
                    label: "Any",
                    pattern: ".*",
                    color: "gray"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let data = "ERROR: something\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red)
        XCTAssertTrue(messages[0].summary.contains("Error"))
    }

    // MARK: - Direction Filtering

    func testDirectionFilterTX() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Command",
                    pattern: "CMD",
                    color: "cyan",
                    direction: "TX"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        // Should match TX
        let txData = "CMD: test\r\n".data(using: .utf8)!
        let txMessages = decoder.decode(txData, direction: .tx)
        XCTAssertEqual(txMessages.count, 1)

        // Should NOT match RX
        let rxData = "CMD: test\r\n".data(using: .utf8)!
        let rxMessages = decoder.decode(rxData, direction: .rx)
        XCTAssertTrue(rxMessages.isEmpty)
    }

    func testDirectionFilterRX() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Response",
                    pattern: "RSP",
                    color: "green",
                    direction: "RX"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let rxData = "RSP: ok\r\n".data(using: .utf8)!
        let rxMessages = decoder.decode(rxData, direction: .rx)
        XCTAssertEqual(rxMessages.count, 1)

        let txData = "RSP: ok\r\n".data(using: .utf8)!
        let txMessages = decoder.decode(txData, direction: .tx)
        XCTAssertTrue(txMessages.isEmpty)
    }

    func testNoDirectionFilterMatchesBoth() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Match",
                    pattern: "DATA",
                    color: "yellow"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let txData = "DATA: 1\r\n".data(using: .utf8)!
        let txMessages = decoder.decode(txData, direction: .tx)
        XCTAssertEqual(txMessages.count, 1)

        let rxData = "DATA: 2\r\n".data(using: .utf8)!
        let rxMessages = decoder.decode(rxData, direction: .rx)
        XCTAssertEqual(rxMessages.count, 1)
    }

    // MARK: - Hex Pattern Matching

    func testHexPatternMatches() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Magic",
                    hexPattern: "41 42",
                    color: "magenta"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        // "AB" = 0x41 0x42
        let data = "AB\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .magenta)
    }

    func testHexPatternWildcard() {
        let decoder = JSONPluginDecoder(definition: JSONDecoderDefinition(name: "Test", rules: []))
        let data = Data([0xAA, 0x55, 0x42])
        XCTAssertTrue(decoder.matchesHexPattern(data, pattern: "AA ?? 42"))
        XCTAssertFalse(decoder.matchesHexPattern(data, pattern: "AA ?? 43"))
    }

    func testHexPatternNoMatch() {
        let decoder = JSONPluginDecoder(definition: JSONDecoderDefinition(name: "Test", rules: []))
        let data = Data([0x01, 0x02, 0x03])
        XCTAssertFalse(decoder.matchesHexPattern(data, pattern: "FF EE"))
    }

    // MARK: - ANSI Colorize

    func testColorizeProducesANSI() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "OK",
                    pattern: "OK",
                    color: "green"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        let data = "OK\r\n".data(using: .utf8)!
        let colorized = decoder.colorize(data, direction: .rx)
        XCTAssertNotNil(colorized)
        let str = String(data: colorized!, encoding: .utf8)!
        XCTAssertTrue(str.contains("\u{1B}[32m"), "Should contain green ANSI code")
    }

    // MARK: - Invalid Regex

    func testInvalidRegexDoesNotCrash() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Bad",
                    pattern: "[invalid regex",
                    color: "red"
                )
            ]
        )
        // Should not crash
        let decoder = JSONPluginDecoder(definition: definition)

        let data = "test data\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertTrue(messages.isEmpty, "Invalid regex should not match anything")
    }

    // MARK: - Reset

    func testResetClearsBuffers() {
        let definition = JSONDecoderDefinition(
            name: "Test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Match",
                    pattern: "HELLO",
                    color: "cyan"
                )
            ]
        )
        let decoder = JSONPluginDecoder(definition: definition)

        // Buffer partial data
        let partial = "HEL".data(using: .utf8)!
        _ = decoder.decode(partial, direction: .rx)

        decoder.reset()

        // After reset, complete data should work
        let full = "HELLO\r\n".data(using: .utf8)!
        let messages = decoder.decode(full, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    // MARK: - Metadata

    func testDecoderMetadata() {
        let definition = JSONDecoderDefinition(name: "My Protocol", rules: [])
        let decoder = JSONPluginDecoder(definition: definition)
        XCTAssertEqual(decoder.name, "My Protocol")
        XCTAssertTrue(decoder.decoderID.hasPrefix("json-"))
        XCTAssertTrue(decoder.supportsANSIInjection)
    }

    // MARK: - JSON Loading

    func testDefinitionCodable() throws {
        let definition = JSONDecoderDefinition(
            name: "Test Protocol",
            description: "A test",
            rules: [
                JSONDecoderDefinition.DecoderRule(
                    label: "Ping",
                    pattern: "PING",
                    color: "cyan"
                ),
                JSONDecoderDefinition.DecoderRule(
                    label: "Pong",
                    pattern: "PONG",
                    color: "green",
                    direction: "RX"
                )
            ]
        )

        let encoder = JSONEncoder()
        let data = try encoder.encode(definition)

        let decoded = try JSONDecoder().decode(JSONDecoderDefinition.self, from: data)
        XCTAssertEqual(decoded.name, "Test Protocol")
        XCTAssertEqual(decoded.rules.count, 2)
        XCTAssertEqual(decoded.rules[0].label, "Ping")
        XCTAssertEqual(decoded.rules[1].direction, "RX")
    }
}
