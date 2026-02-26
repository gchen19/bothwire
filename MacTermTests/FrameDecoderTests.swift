import XCTest
@testable import MacTerm

final class FrameDecoderTests: XCTestCase {

    // MARK: - Basic Frame Detection

    func testValidFrameDetected() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA, 0x55],
            lengthFieldOffset: 2,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // AA 55 [len=3] [payload: 01 02 03]
        let data = Data([0xAA, 0x55, 0x03, 0x01, 0x02, 0x03])
        let messages = decoder.decode(data, direction: .rx)

        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("6 bytes"))
    }

    // MARK: - XOR Checksum

    func testXORChecksumValid() {
        let format = FrameFormat(
            name: "XOR",
            startBytes: [0xAA],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .xor
        )
        let decoder = FrameDecoder(format: format)

        // AA [len=2] [payload: 0x10 0x20] [checksum]
        // XOR of AA, 02, 10, 20 = AA ^ 02 ^ 10 ^ 20 = 82
        let payload: [UInt8] = [0xAA, 0x02, 0x10, 0x20]
        var xor: UInt8 = 0
        for b in payload { xor ^= b }
        var frame = Data(payload)
        frame.append(xor)

        let messages = decoder.decode(frame, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan, "Valid checksum should be cyan")
    }

    func testXORChecksumInvalid() {
        let format = FrameFormat(
            name: "XOR",
            startBytes: [0xAA],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .xor
        )
        let decoder = FrameDecoder(format: format)

        // Deliberately bad checksum
        let frame = Data([0xAA, 0x02, 0x10, 0x20, 0xFF])
        let messages = decoder.decode(frame, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red, "Bad checksum should be red")
        XCTAssertTrue(messages[0].summary.contains("BAD CHECKSUM"))
    }

    // MARK: - Sum8 Checksum

    func testSum8ChecksumValid() {
        let format = FrameFormat(
            name: "Sum8",
            startBytes: [0xBB],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .sum8
        )
        let decoder = FrameDecoder(format: format)

        let payload: [UInt8] = [0xBB, 0x01, 0x42]
        var sum: UInt8 = 0
        for b in payload { sum &+= b }
        var frame = Data(payload)
        frame.append(sum)

        let messages = decoder.decode(frame, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan)
    }

    // MARK: - Length Field

    func testTwoByteLengthBigEndian() {
        let format = FrameFormat(
            name: "BigEndian",
            startBytes: [0xCC],
            lengthFieldOffset: 1,
            lengthFieldSize: 2,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // CC [len=0x0003 big-endian] [payload: 01 02 03]
        let data = Data([0xCC, 0x00, 0x03, 0x01, 0x02, 0x03])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testTwoByteLengthLittleEndian() {
        let format = FrameFormat(
            name: "LittleEndian",
            startBytes: [0xCC],
            lengthFieldOffset: 1,
            lengthFieldSize: 2,
            lengthIncludesHeader: false,
            bigEndian: false,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // CC [len=0x0300 little-endian = 3 bytes] [payload: 01 02 03]
        let data = Data([0xCC, 0x03, 0x00, 0x01, 0x02, 0x03])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    // MARK: - Incomplete Frames

    func testIncompleteFrameBuffered() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA, 0x55],
            lengthFieldOffset: 2,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // Only header + length, missing payload
        let part1 = Data([0xAA, 0x55, 0x03, 0x01])
        let messages1 = decoder.decode(part1, direction: .rx)
        XCTAssertTrue(messages1.isEmpty, "Incomplete frame should be buffered")

        // Complete the frame
        let part2 = Data([0x02, 0x03])
        let messages2 = decoder.decode(part2, direction: .rx)
        XCTAssertEqual(messages2.count, 1)
    }

    // MARK: - Garbage Before Frame

    func testGarbageBeforeFrameSkipped() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA, 0x55],
            lengthFieldOffset: 2,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // Garbage bytes followed by valid frame
        var data = Data([0xFF, 0xFE, 0xFD])  // garbage
        data.append(Data([0xAA, 0x55, 0x02, 0x10, 0x20]))  // valid frame
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    // MARK: - Multiple Frames

    func testMultipleFramesInOneChunk() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // Two frames back to back
        let data = Data([0xAA, 0x01, 0x42, 0xAA, 0x01, 0x43])
        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    // MARK: - Checksum Computation

    func testComputeChecksumXOR() {
        let decoder = FrameDecoder()
        let data = Data([0x01, 0x02, 0x03])
        XCTAssertEqual(decoder.computeChecksum(data, type: .xor), 0x01 ^ 0x02 ^ 0x03)
    }

    func testComputeChecksumSum8() {
        let decoder = FrameDecoder()
        let data = Data([0x80, 0x80, 0x80])
        // 0x80 + 0x80 + 0x80 = 0x180, truncated to 0x80
        XCTAssertEqual(decoder.computeChecksum(data, type: .sum8), 0x80)
    }

    // MARK: - Reset

    func testResetClearsBuffer() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        // Buffer partial frame
        let partial = Data([0xAA, 0x05, 0x01])
        _ = decoder.decode(partial, direction: .rx)

        decoder.reset()

        // New frame should work independently
        let newFrame = Data([0xAA, 0x01, 0x42])
        let messages = decoder.decode(newFrame, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    // MARK: - Direction

    func testDirectionPreserved() {
        let format = FrameFormat(
            name: "Test",
            startBytes: [0xAA],
            lengthFieldOffset: 1,
            lengthFieldSize: 1,
            lengthIncludesHeader: false,
            bigEndian: true,
            checksumType: .none
        )
        let decoder = FrameDecoder(format: format)

        let frame = Data([0xAA, 0x01, 0x42])
        let messages = decoder.decode(frame, direction: .tx)
        XCTAssertEqual(messages[0].direction, .tx)
    }

    // MARK: - Metadata

    func testDecoderMetadata() {
        let decoder = FrameDecoder()
        XCTAssertTrue(decoder.name.contains("Frame"))
        XCTAssertTrue(decoder.decoderID.hasPrefix("frame-"))
        XCTAssertFalse(decoder.supportsANSIInjection)
    }
}
