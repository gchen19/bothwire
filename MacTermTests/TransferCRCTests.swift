import XCTest
@testable import MacTerm

final class TransferCRCTests: XCTestCase {

    // MARK: - CRC-16-CCITT Tests

    func testCRC16_standard() {
        // Standard test vector: CRC-16-CCITT (init 0x0000, poly 0x1021)
        // "123456789" → 0x31C3 (also known as CRC-16/XMODEM)
        let data = Data("123456789".utf8)
        XCTAssertEqual(TransferCRC.crc16(data), 0x31C3)
    }

    func testCRC16_empty() {
        XCTAssertEqual(TransferCRC.crc16(Data()), 0x0000)
    }

    func testCRC16_singleZero() {
        let data = Data([0x00])
        // CRC-16-CCITT of single 0x00 byte: known value
        // 0x0000 ^ (0x00 << 8) = 0x0000, 8 shifts with no XOR → 0x0000
        XCTAssertEqual(TransferCRC.crc16(data), 0x0000)
    }

    func testCRC16_singleByte() {
        let data = Data([0x41]) // 'A'
        // Verify it produces a non-zero result
        let crc = TransferCRC.crc16(data)
        XCTAssertNotEqual(crc, 0)
    }

    func testCRC16_fullBlock128() {
        // 128 bytes of 0xFF — verify it's deterministic
        let data = Data(repeating: 0xFF, count: 128)
        let crc = TransferCRC.crc16(data)
        // Recompute to ensure determinism
        XCTAssertEqual(TransferCRC.crc16(data), crc)
        XCTAssertNotEqual(crc, 0)
    }

    func testCRC16_fullBlock1024() {
        // 1024-byte block (YMODEM STX block size)
        let data = Data((0..<1024).map { UInt8($0 % 256) })
        let crc = TransferCRC.crc16(data)
        XCTAssertEqual(TransferCRC.crc16(data), crc)
    }

    func testCRC16_differentDataProducesDifferentCRC() {
        let data1 = Data("Hello".utf8)
        let data2 = Data("World".utf8)
        XCTAssertNotEqual(TransferCRC.crc16(data1), TransferCRC.crc16(data2))
    }

    // MARK: - CRC-32 Tests

    func testCRC32_standard() {
        // Standard test vector: "123456789" → 0xCBF43926
        let data = Data("123456789".utf8)
        XCTAssertEqual(TransferCRC.crc32(data), 0xCBF43926)
    }

    func testCRC32_empty() {
        XCTAssertEqual(TransferCRC.crc32(Data()), 0x00000000)
    }

    func testCRC32_singleByte() {
        // CRC-32 of single 0x00 byte: known value 0xD202EF8D
        let data = Data([0x00])
        XCTAssertEqual(TransferCRC.crc32(data), 0xD202EF8D)
    }

    func testCRC32_differentDataProducesDifferentCRC() {
        let data1 = Data("Hello".utf8)
        let data2 = Data("World".utf8)
        XCTAssertNotEqual(TransferCRC.crc32(data1), TransferCRC.crc32(data2))
    }

    func testCRC32_deterministic() {
        let data = Data((0..<256).map { UInt8($0) })
        let crc1 = TransferCRC.crc32(data)
        let crc2 = TransferCRC.crc32(data)
        XCTAssertEqual(crc1, crc2)
    }
}
