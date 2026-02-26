import XCTest
@testable import MacTerm

final class NMEADecoderTests: XCTestCase {

    var decoder: NMEADecoder!

    override func setUp() {
        super.setUp()
        decoder = NMEADecoder()
    }

    // MARK: - Valid Sentences

    func testValidGPGGA() {
        let sentence = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n"
        let data = sentence.data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan, "Valid sentence should be cyan")
        XCTAssertTrue(messages[0].summary.contains("GPGGA"))
    }

    func testValidGPRMC() {
        let sentence = "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n"
        let data = sentence.data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("GPRMC"))
    }

    // MARK: - Checksum Validation

    func testChecksumValid() {
        XCTAssertTrue(decoder.validateChecksum("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F"))
    }

    func testChecksumInvalid() {
        XCTAssertFalse(decoder.validateChecksum("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*FF"))
    }

    func testChecksumMissing() {
        XCTAssertFalse(decoder.validateChecksum("$GPGGA,123519"))
    }

    func testInvalidChecksumMarkedRed() {
        // Deliberately bad checksum
        let sentence = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*FF\r\n"
        let data = sentence.data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red, "Bad checksum should be red")
        XCTAssertTrue(messages[0].summary.contains("BAD CHECKSUM"))
    }

    // MARK: - Buffering

    func testPartialSentenceBuffered() {
        let part1 = "$GPGGA,1235".data(using: .utf8)!
        let messages1 = decoder.decode(part1, direction: .rx)
        XCTAssertTrue(messages1.isEmpty, "Partial sentence should be buffered")

        let part2 = "19,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*47\r\n".data(using: .utf8)!
        let messages2 = decoder.decode(part2, direction: .rx)
        XCTAssertEqual(messages2.count, 1)
    }

    func testMultipleSentencesInOneChunk() {
        let data = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n".data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    // MARK: - Field Names

    func testGPGGAFieldNames() {
        let sentence = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n"
        let data = sentence.data(using: .utf8)!
        let messages = decoder.decode(data, direction: .rx)
        let fields = messages[0].fields
        // First field is "Sentence", second is "Checksum", then named fields
        XCTAssertEqual(fields[0].name, "Sentence")
        XCTAssertEqual(fields[0].value, "GPGGA")
        XCTAssertEqual(fields[2].name, "Time")
        XCTAssertEqual(fields[2].value, "123519")
        XCTAssertEqual(fields[3].name, "Latitude")
        XCTAssertEqual(fields[3].value, "4807.038")
    }

    // MARK: - Direction

    func testDirectionPreserved() {
        let sentence = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n"
        let data = sentence.data(using: .utf8)!

        let rxMessages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(rxMessages[0].direction, .rx)

        decoder.reset()
        let txMessages = decoder.decode(data, direction: .tx)
        XCTAssertEqual(txMessages[0].direction, .tx)
    }

    // MARK: - Reset

    func testResetClearsBuffer() {
        let partial = "$GPGGA,1235".data(using: .utf8)!
        _ = decoder.decode(partial, direction: .rx)
        decoder.reset()

        // After reset, new sentence should work independently
        let full = "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n".data(using: .utf8)!
        let messages = decoder.decode(full, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("GPRMC"))
    }

    // MARK: - Simple Checksum Calculation

    func testSimpleChecksumCalculation() {
        // Build a sentence where we know the checksum
        // "GPVTG,,T,,M,,N,,K,N" => XOR all chars
        let body = "GPVTG,,T,,M,,N,,K,N"
        var checksum: UInt8 = 0
        for byte in body.utf8 { checksum ^= byte }
        let sentence = "$\(body)*\(String(format: "%02X", checksum))"
        XCTAssertTrue(decoder.validateChecksum(sentence))
    }

    // MARK: - Metadata

    func testDecoderMetadata() {
        XCTAssertEqual(decoder.name, "NMEA 0183")
        XCTAssertEqual(decoder.decoderID, "nmea-0183")
        XCTAssertTrue(decoder.supportsANSIInjection)
    }
}
