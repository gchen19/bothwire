import XCTest
@testable import MacTerm

final class DragDropTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("DragDropTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    private func write(_ data: Data, name: String) -> URL {
        let url = tmpDir.appendingPathComponent(name)
        try! data.write(to: url)
        return url
    }

    // MARK: - isFileBinary detection

    func testASCIITextIsNotBinary() {
        let url = write(DragDropFixtures.asciiLF, name: "ascii.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testUTF8UnicodeIsNotBinary() {
        let url = write(DragDropFixtures.utf8Unicode, name: "unicode.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testUTF8BOMIsNotBinary() {
        let url = write(DragDropFixtures.utf8BOM, name: "bom.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testEmptyFileIsNotBinary() {
        let url = write(DragDropFixtures.empty, name: "empty.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testSingleByteTextIsNotBinary() {
        let url = write(DragDropFixtures.singleByteText, name: "one.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testControlCharsAreNotBinary() {
        // ASCII control codes are valid bytes in UTF-8; should not be flagged as binary
        let url = write(DragDropFixtures.controlChars, name: "ctrl.txt")
        XCTAssertFalse(isFileBinary(at: url))
    }

    func testAllFFIsBinary() {
        let url = write(DragDropFixtures.allFF, name: "ff.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testNullBytesAreBinary() {
        // U+0000 is valid UTF-8 but null bytes essentially never appear in terminal text files;
        // isFileBinary uses a null-byte heuristic so these are treated as binary.
        let url = write(DragDropFixtures.nullBytes, name: "null.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testSingleByteBinaryIsBinary() {
        let url = write(DragDropFixtures.oneByteBinary, name: "one.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testPNGMagicIsBinary() {
        let url = write(DragDropFixtures.pngMagic, name: "img.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testLatin1IsBinary() {
        // Latin-1 "café" contains 0xE9 which is not valid UTF-8 standalone
        let url = write(DragDropFixtures.latin1Text, name: "latin1.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testValidPrefixThenInvalidUTF8IsBinary() {
        let url = write(DragDropFixtures.validPrefixThenInvalidUTF8, name: "mixed.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testMostlyValidUTF8WithInjectedByteIsBinary() {
        // Three injected 0x80 continuation bytes should trigger binary detection
        let url = write(DragDropFixtures.mostlyValidUTF8, name: "mostly.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testModbusRTUIsBinary() {
        let url = write(DragDropFixtures.modbusRTU, name: "modbus.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testEmbeddedNullsAreBinary() {
        // ASCII text with \x00 bytes embedded — should be treated as binary
        let url = write(DragDropFixtures.embeddedNulls, name: "embedded.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    func testNonExistentFileReturnsBinary() {
        // Unreadable/missing file: default to binary so the method picker is shown
        // rather than attempting a doomed text send.
        let url = tmpDir.appendingPathComponent("does-not-exist.bin")
        XCTAssertTrue(isFileBinary(at: url))
    }

    // MARK: - sendRawFile chunk calculation

    /// Verifies that the raw-send chunk logic divides data correctly.
    func testChunkCountExactMultiple() {
        // 512 bytes / 256 = exactly 2 chunks
        let result = rawSendChunks(data: Data(repeating: 0xAA, count: 512), chunkSize: 256)
        XCTAssertEqual(result.count, 2)
        XCTAssertEqual(result[0].count, 256)
        XCTAssertEqual(result[1].count, 256)
    }

    func testChunkCountWithRemainder() {
        // 257 bytes / 256 = 1 full chunk + 1-byte remainder
        let data = DragDropFixtures.overChunk
        let result = rawSendChunks(data: data, chunkSize: 256)
        XCTAssertEqual(result.count, 2)
        XCTAssertEqual(result[0].count, 256)
        XCTAssertEqual(result[1].count, 1)
        XCTAssertEqual(result[1].first, 0xFF)
    }

    func testChunkCountUnderOneBoundary() {
        // 255 bytes / 256 = 1 chunk of 255
        let data = DragDropFixtures.underChunk
        let result = rawSendChunks(data: data, chunkSize: 256)
        XCTAssertEqual(result.count, 1)
        XCTAssertEqual(result[0].count, 255)
    }

    func testChunkCountExactOneBoundary() {
        // 256 bytes / 256 = exactly 1 chunk
        let data = DragDropFixtures.exactOneChunk
        let result = rawSendChunks(data: data, chunkSize: 256)
        XCTAssertEqual(result.count, 1)
        XCTAssertEqual(result[0].count, 256)
    }

    func testChunkCountEmptyData() {
        let result = rawSendChunks(data: Data(), chunkSize: 256)
        XCTAssertTrue(result.isEmpty)
    }

    func testChunkCountSingleByte() {
        let result = rawSendChunks(data: DragDropFixtures.oneByteBinary, chunkSize: 256)
        XCTAssertEqual(result.count, 1)
        XCTAssertEqual(result[0].count, 1)
    }

    func testChunksPreserveAllBytes() {
        let original = DragDropFixtures.exactOneChunk  // bytes 0x00...0xFF
        let chunks = rawSendChunks(data: original, chunkSize: 256)
        let reconstructed = chunks.reduce(Data()) { $0 + $1 }
        XCTAssertEqual(reconstructed, original)
    }

    func testChunksPreserveNullBytes() {
        let original = DragDropFixtures.nullBytes  // 512 zero bytes
        let chunks = rawSendChunks(data: original, chunkSize: 256)
        XCTAssertEqual(chunks.count, 2)
        let reconstructed = chunks.reduce(Data()) { $0 + $1 }
        XCTAssertEqual(reconstructed, original)
    }

    func testLargeBinaryChunkCount() {
        // 262144 bytes / 256 = exactly 1024 chunks
        let data = DragDropFixtures.largeBinary
        let result = rawSendChunks(data: data, chunkSize: 256)
        XCTAssertEqual(result.count, 1024)
    }
}

// MARK: - Testable chunk helper

/// Pure function extracted from `sendRawFile` logic so chunk math is testable
/// without needing a live serial connection.
func rawSendChunks(data: Data, chunkSize: Int) -> [Data] {
    guard chunkSize > 0 else { return [] }
    var chunks: [Data] = []
    var offset = 0
    while offset < data.count {
        let end = min(offset + chunkSize, data.count)
        chunks.append(data[offset..<end])
        offset = end
    }
    return chunks
}
