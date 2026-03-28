import XCTest
@testable import MacTerm

final class HexLineTests: XCTestCase {

    // MARK: - HexLine offsetString

    func testOffsetStringZero() {
        let line = HexLine(offset: 0, bytes: [0x41], direction: .rx, timestamp: Date())
        XCTAssertEqual(line.offsetString, "00000000")
    }

    func testOffsetString255() {
        let line = HexLine(offset: 255, bytes: [0x41], direction: .rx, timestamp: Date())
        XCTAssertEqual(line.offsetString, "000000FF")
    }

    func testOffsetStringLargeValue() {
        let line = HexLine(offset: 0x1A2B3C, bytes: [0x41], direction: .rx, timestamp: Date())
        XCTAssertEqual(line.offsetString, "001A2B3C")
    }

    // MARK: - HexLine hexString

    func testHexString16Bytes() {
        let bytes: [UInt8] = Array(0x00...0x0F)
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let hex = line.hexString
        // Should contain all 16 bytes formatted as 2-digit hex
        XCTAssertTrue(hex.contains("00"))
        XCTAssertTrue(hex.contains("0F"))
        // Should have a gap at byte 8 (extra space)
        let parts = hex.components(separatedBy: "  ")
        XCTAssertEqual(parts.count, 2, "Should have two groups separated by double space")
    }

    func testHexStringPadsShortLine() {
        let bytes: [UInt8] = [0x41, 0x42]
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let hex = line.hexString
        XCTAssertTrue(hex.contains("41"))
        XCTAssertTrue(hex.contains("42"))
        // Remaining 14 positions should be spaces
        // The full hex string for 16 bytes worth of space should be consistent length
    }

    // MARK: - HexLine asciiString

    func testAsciiStringPrintableBytes() {
        let bytes: [UInt8] = Array("Hello World!1234".utf8)
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        XCTAssertEqual(line.asciiString, "|Hello World!1234|")
    }

    func testAsciiStringNonPrintableAsDot() {
        let bytes: [UInt8] = [0x00, 0x01, 0x1F, 0x41, 0x7F, 0x80, 0xFF]
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let ascii = line.asciiString
        // 0x00, 0x01, 0x1F → ".", 0x41 → "A", 0x7F → ".", 0x80 → ".", 0xFF → "."
        XCTAssertTrue(ascii.hasPrefix("|...A..."))
        // Remaining 9 bytes are padding spaces
        XCTAssertTrue(ascii.hasSuffix("|"))
    }

    func testAsciiStringPadsShortLine() {
        let bytes: [UInt8] = [0x41] // just "A"
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let ascii = line.asciiString
        // Should be |A               | (A + 15 spaces)
        XCTAssertTrue(ascii.hasPrefix("|A"))
        XCTAssertTrue(ascii.hasSuffix("|"))
        // Total length: | + 16 chars + | = 18
        XCTAssertEqual(ascii.count, 18)
    }

    // MARK: - HexLine hexParts colors

    func testHexPartsPrintableIsCyan() {
        let bytes: [UInt8] = [0x41] // 'A' — printable
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let parts = line.hexParts
        // First part should be the hex for 0x41 with cyan color
        let bytePart = parts.first { $0.text.contains("41") }
        XCTAssertNotNil(bytePart)
        XCTAssertEqual(bytePart?.color, LogPalette.bytePrint.color)
    }

    func testHexPartsControlIsRed() {
        let bytes: [UInt8] = [0x01] // control character
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let parts = line.hexParts
        let bytePart = parts.first { $0.text.contains("01") }
        XCTAssertNotNil(bytePart)
        XCTAssertEqual(bytePart?.color, LogPalette.byteCtrl.color)
    }

    func testHexPartsHighByteIsYellow() {
        let bytes: [UInt8] = [0x80] // high byte
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let parts = line.hexParts
        let bytePart = parts.first { $0.text.contains("80") }
        XCTAssertNotNil(bytePart)
        XCTAssertEqual(bytePart?.color, LogPalette.byteHigh.color)
    }

    func testHexParts0x7FIsRed() {
        let bytes: [UInt8] = [0x7F] // DEL — control character
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let parts = line.hexParts
        let bytePart = parts.first { $0.text.contains("7F") }
        XCTAssertNotNil(bytePart)
        XCTAssertEqual(bytePart?.color, LogPalette.byteCtrl.color)
    }

    // MARK: - HexLine fullString

    func testFullStringFormat() {
        let bytes: [UInt8] = Array(repeating: 0x41, count: 16)
        let line = HexLine(offset: 0, bytes: bytes, direction: .rx, timestamp: Date())
        let full = line.fullString
        XCTAssertTrue(full.hasPrefix("RX 00000000"))
        XCTAssertTrue(full.contains("|AAAAAAAAAAAAAAAA|"))
    }

    func testFullStringTXDirection() {
        let bytes: [UInt8] = [0x42]
        let line = HexLine(offset: 16, bytes: bytes, direction: .tx, timestamp: Date())
        let full = line.fullString
        XCTAssertTrue(full.hasPrefix("TX 00000010"))
    }

    // MARK: - HexDataStore appendRX

    func testAppendRXProducesLinesAt16ByteBoundaries() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        // 32 bytes should produce 2 complete lines
        store.appendRX(Data(repeating: 0x41, count: 32))
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 2)
        XCTAssertEqual(store.lines[0].bytes.count, 16)
        XCTAssertEqual(store.lines[1].bytes.count, 16)
    }

    func testAppendTXTracksSeparately() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 16))
        store.appendTX(Data(repeating: 0x42, count: 16))
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 2)
        XCTAssertEqual(store.lines[0].direction, .rx)
        XCTAssertEqual(store.lines[1].direction, .tx)
    }

    // MARK: - HexDataStore byte counters

    func testByteCounters() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 10))
        store.appendTX(Data(repeating: 0x42, count: 5))
        XCTAssertEqual(store.rxByteCount, 10)
        XCTAssertEqual(store.txByteCount, 5)
        XCTAssertEqual(store.totalByteCount, 15)
    }

    // MARK: - HexDataStore clear

    func testClear() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 32))
        store.appendTX(Data(repeating: 0x42, count: 16))
        store.publishStaged()

        store.clear()

        XCTAssertTrue(store.lines.isEmpty)
        XCTAssertEqual(store.rxByteCount, 0)
        XCTAssertEqual(store.txByteCount, 0)
        XCTAssertEqual(store.totalByteCount, 0)
    }

    // MARK: - HexDataStore isPaused

    func testIsPausedSuppressesData() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.isPaused = true
        store.appendRX(Data(repeating: 0x41, count: 32))
        store.publishStaged()
        XCTAssertTrue(store.lines.isEmpty)
        XCTAssertEqual(store.rxByteCount, 0)
    }

    // MARK: - HexDataStore offsets

    func testMultipleAppendsProduceCorrectOffsets() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 48)) // 3 lines
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 3)
        XCTAssertEqual(store.lines[0].offset, 0)
        XCTAssertEqual(store.lines[1].offset, 16)
        XCTAssertEqual(store.lines[2].offset, 32)
    }

    // MARK: - HexDataStore flushPending

    func testPartialLineStaysInPendingUntilFlush() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 10)) // < 16, stays pending
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 0, "Partial line should stay in pending buffer")

        store.flushPending()
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 1, "flushPending should emit the partial line")
        XCTAssertEqual(store.lines[0].bytes.count, 10)
    }

    func testFlushPendingBothRXAndTX() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.appendRX(Data(repeating: 0x41, count: 5))
        store.appendTX(Data(repeating: 0x42, count: 7))
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 0)

        store.flushPending()
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 2)
        XCTAssertEqual(store.lines[0].direction, .rx)
        XCTAssertEqual(store.lines[1].direction, .tx)
    }

    // MARK: - HexDataStore ring buffer eviction

    func testMaxLinesEviction() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        store.maxLines = 10
        // Append 20 lines worth of data (320 bytes)
        store.appendRX(Data(repeating: 0x41, count: 320))
        store.publishStaged()
        XCTAssertEqual(store.lines.count, 10, "Should be capped at maxLines")
        // First line offset should be 160 (lines 10-19 remain)
        XCTAssertEqual(store.lines[0].offset, 160)
    }

    // MARK: - Multi-Observer Tests

    func testMultipleLinesFlushedObservers() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        var observer1Lines: [HexLine] = []
        var observer2Lines: [HexLine] = []

        let token1 = UUID()
        let token2 = UUID()
        store.linesFlushedObservers[token1] = { lines in observer1Lines.append(contentsOf: lines) }
        store.linesFlushedObservers[token2] = { lines in observer2Lines.append(contentsOf: lines) }

        store.appendRX(Data(repeating: 0x41, count: 16))

        XCTAssertEqual(observer1Lines.count, 1)
        XCTAssertEqual(observer2Lines.count, 1)

        store.linesFlushedObservers.removeValue(forKey: token1)
        store.linesFlushedObservers.removeValue(forKey: token2)
    }

    func testRemoveOneLinesFlushedObserver() {
        let store = HexDataStore(skipTimers: true); store.isViewVisible = true
        var observer1Count = 0
        var observer2Count = 0

        let token1 = UUID()
        let token2 = UUID()
        store.linesFlushedObservers[token1] = { _ in observer1Count += 1 }
        store.linesFlushedObservers[token2] = { _ in observer2Count += 1 }

        // Both fire
        store.appendRX(Data(repeating: 0x41, count: 16))
        XCTAssertEqual(observer1Count, 1)
        XCTAssertEqual(observer2Count, 1)

        // Remove one
        store.linesFlushedObservers.removeValue(forKey: token1)

        store.appendRX(Data(repeating: 0x42, count: 16))
        XCTAssertEqual(observer1Count, 1) // unchanged
        XCTAssertEqual(observer2Count, 2) // still fires

        store.linesFlushedObservers.removeValue(forKey: token2)
    }
}
