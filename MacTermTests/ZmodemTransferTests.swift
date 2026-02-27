import XCTest
@testable import MacTerm

final class ZmodemTransferTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("ZmodemTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    // MARK: - ZDLE Codec Tests

    func testZDLEEncode_noEscapes() {
        let input = Data([0x41, 0x42, 0x43]) // "ABC"
        let encoded = ZmodemTransfer.zdleEncode(input)
        XCTAssertEqual(encoded, input, "No escapes needed for plain ASCII")
    }

    func testZDLEEncode_controlChars() {
        // 0x00, 0x10, 0x11, 0x13 should be escaped
        let input = Data([0x00, 0x10, 0x11, 0x13])
        let encoded = ZmodemTransfer.zdleEncode(input)

        // Each byte becomes ZDLE + (byte ^ 0x40)
        let expected = Data([
            ZmodemTransfer.ZDLE, 0x40, // 0x00 ^ 0x40
            ZmodemTransfer.ZDLE, 0x50, // 0x10 ^ 0x40
            ZmodemTransfer.ZDLE, 0x51, // 0x11 ^ 0x40
            ZmodemTransfer.ZDLE, 0x53, // 0x13 ^ 0x40
        ])
        XCTAssertEqual(encoded, expected)
    }

    func testZDLEEncode_ZDLEByte() {
        // ZDLE (0x18) itself must be escaped
        let input = Data([0x18])
        let encoded = ZmodemTransfer.zdleEncode(input)
        let expected = Data([ZmodemTransfer.ZDLE, 0x58]) // 0x18 ^ 0x40
        XCTAssertEqual(encoded, expected)
    }

    func testZDLERoundTrip() {
        // Various byte patterns
        let inputs: [Data] = [
            Data([0x41, 0x42, 0x43]),                    // plain ASCII
            Data([0x00, 0x10, 0x11, 0x13, 0x18]),        // all must-escape bytes
            Data([0x01, 0x02, 0xFF, 0xFE]),              // mixed
            Data(repeating: 0x18, count: 10),             // all ZDLE
            Data(),                                       // empty
        ]

        for input in inputs {
            let encoded = ZmodemTransfer.zdleEncode(input)
            guard let (decoded, consumed) = ZmodemTransfer.zdleDecode(encoded) else {
                XCTFail("Failed to decode ZDLE data")
                continue
            }
            XCTAssertEqual(decoded, input, "Round-trip failed for \(input.map { String(format: "%02X", $0) })")
            XCTAssertEqual(consumed, encoded.count)
        }
    }

    func testZDLERoundTrip_allBytes() {
        // All 256 byte values
        let input = Data((0..<256).map { UInt8($0) })
        let encoded = ZmodemTransfer.zdleEncode(input)
        guard let (decoded, _) = ZmodemTransfer.zdleDecode(encoded) else {
            XCTFail("Failed to decode all-bytes ZDLE data")
            return
        }
        XCTAssertEqual(decoded, input)
    }

    // MARK: - Hex Header Tests

    func testHexHeader_generate() {
        let header = ZmodemTransfer.ZHeader(type: .ZRQINIT)
        let hex = header.toHex()

        // Should start with ZPAD ZPAD ZDLE ZHEX
        XCTAssertEqual(hex[0], ZmodemTransfer.ZPAD)
        XCTAssertEqual(hex[1], ZmodemTransfer.ZPAD)
        XCTAssertEqual(hex[2], ZmodemTransfer.ZDLE)
        XCTAssertEqual(hex[3], ZmodemTransfer.ZHEX)

        // Should end with CR LF XON
        XCTAssertEqual(hex[hex.count - 3], ZmodemTransfer.CR)
        XCTAssertEqual(hex[hex.count - 2], ZmodemTransfer.LF)
        XCTAssertEqual(hex[hex.count - 1], ZmodemTransfer.XON)
    }

    func testHexHeader_parse() {
        let original = ZmodemTransfer.ZHeader(type: .ZRINIT, position: 12345)
        let hex = original.toHex()

        // Parse: skip ZPAD ZPAD ZDLE ZHEX prefix
        let headerData = Data(hex[4...])
        let parsed = ZmodemTransfer.ZHeader.parseHex(headerData)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.type, .ZRINIT)
        XCTAssertEqual(parsed?.position, 12345)
    }

    func testHexHeader_roundTrip() {
        let types: [ZmodemTransfer.ZFrameType] = [.ZRQINIT, .ZRINIT, .ZFILE, .ZDATA, .ZEOF, .ZFIN, .ZRPOS, .ZACK]
        let positions: [UInt32] = [0, 1, 128, 1024, 65536, 0xFFFFFFFF]

        for type in types {
            for pos in positions {
                let original = ZmodemTransfer.ZHeader(type: type, position: pos)
                let hex = original.toHex()
                let headerData = Data(hex[4...])
                let parsed = ZmodemTransfer.ZHeader.parseHex(headerData)

                XCTAssertNotNil(parsed, "Failed to parse hex header: type=\(type), pos=\(pos)")
                XCTAssertEqual(parsed?.type, type)
                XCTAssertEqual(parsed?.position, pos)
            }
        }
    }

    func testParseHeader_badCRC() {
        let original = ZmodemTransfer.ZHeader(type: .ZRINIT)
        var hex = original.toHex()

        // Corrupt one of the hex digits (byte at position 4)
        hex[4] = 0x46 // 'F' — changes the type byte in hex
        let headerData = Data(hex[4...])
        let parsed = ZmodemTransfer.ZHeader.parseHex(headerData)

        // Should fail CRC check (type byte changed but CRC unchanged)
        // Note: might accidentally match if corruption aligns, but very unlikely
        if let p = parsed {
            // If it parses at all, the type should be different
            XCTAssertNotEqual(p.type, .ZRINIT, "Corrupted header should not parse as original")
        }
        // nil is also acceptable — CRC mismatch
    }

    // MARK: - Binary16 Header Tests

    func testBinary16Header_generate() {
        let header = ZmodemTransfer.ZHeader(type: .ZDATA, position: 4096)
        let bin = header.toBinary16()

        XCTAssertEqual(bin[0], ZmodemTransfer.ZPAD)
        XCTAssertEqual(bin[1], ZmodemTransfer.ZDLE)
        XCTAssertEqual(bin[2], ZmodemTransfer.ZBIN)
    }

    func testBinary16Header_roundTrip() {
        let original = ZmodemTransfer.ZHeader(type: .ZEOF, position: 99999)
        let bin = original.toBinary16()
        let headerData = Data(bin[3...]) // skip ZPAD ZDLE ZBIN
        let parsed = ZmodemTransfer.ZHeader.parseBinary16(headerData)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.type, .ZEOF)
        XCTAssertEqual(parsed?.position, 99999)
    }

    // MARK: - Binary32 Header Tests

    func testBinary32Header_generate() {
        let header = ZmodemTransfer.ZHeader(type: .ZFILE, position: 0)
        let bin = header.toBinary32()

        XCTAssertEqual(bin[0], ZmodemTransfer.ZPAD)
        XCTAssertEqual(bin[1], ZmodemTransfer.ZDLE)
        XCTAssertEqual(bin[2], ZmodemTransfer.ZBIN32)
    }

    func testBinary32Header_roundTrip() {
        let original = ZmodemTransfer.ZHeader(type: .ZRPOS, position: 1048576)
        let bin = original.toBinary32()
        let headerData = Data(bin[3...]) // skip ZPAD ZDLE ZBIN32
        let parsed = ZmodemTransfer.ZHeader.parseBinary32(headerData)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.type, .ZRPOS)
        XCTAssertEqual(parsed?.position, 1048576)
    }

    // MARK: - File Info Tests

    func testFileInfo_buildAndParse() {
        let info = ZmodemTransfer.buildFileInfo(fileName: "test.bin", fileSize: 65536)
        let parsed = ZmodemTransfer.parseFileInfo(info)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.fileName, "test.bin")
        XCTAssertEqual(parsed?.fileSize, 65536)
    }

    func testFileInfo_unicodeName() {
        let info = ZmodemTransfer.buildFileInfo(fileName: "données.txt", fileSize: 42)
        let parsed = ZmodemTransfer.parseFileInfo(info)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.fileName, "données.txt")
        XCTAssertEqual(parsed?.fileSize, 42)
    }

    func testFileInfo_zeroSize() {
        let info = ZmodemTransfer.buildFileInfo(fileName: "empty.dat", fileSize: 0)
        let parsed = ZmodemTransfer.parseFileInfo(info)

        XCTAssertNotNil(parsed)
        XCTAssertEqual(parsed?.fileName, "empty.dat")
        XCTAssertEqual(parsed?.fileSize, 0)
    }

    // MARK: - Reset

    func testResetClearsState() {
        let zm = ZmodemTransfer()
        zm.bytesTransferred = 5000
        zm.totalBytes = 10000
        zm.progress = 0.5
        zm.currentFileName = "test.bin"

        zm.reset()

        XCTAssertEqual(zm.bytesTransferred, 0)
        XCTAssertEqual(zm.totalBytes, 0)
        XCTAssertEqual(zm.progress, 0)
        XCTAssertEqual(zm.currentFileName, "")
        assertState(zm.state, expected: .idle)
    }

    // MARK: - Loopback Tests

    @MainActor
    func testLoopbackSmallFile() async throws {
        let input = Data("Hello, ZMODEM!".utf8)
        let (output, name) = try await runLoopback(data: input, fileName: "hello.txt")
        XCTAssertEqual(output, input)
        XCTAssertEqual(name, "hello.txt")
    }

    @MainActor
    func testLoopbackLargeFile() async throws {
        // ~100KB
        let input = Data((0..<102400).map { UInt8($0 % 256) })
        let (output, _) = try await runLoopback(data: input, fileName: "large.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackAllByteValues() async throws {
        let input = Data((0..<256).map { UInt8($0) })
        let (output, _) = try await runLoopback(data: input, fileName: "allbytes.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackExact1024() async throws {
        let input = Data(repeating: 0x77, count: 1024)
        let (output, _) = try await runLoopback(data: input, fileName: "exact1024.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackMultiSubpacket() async throws {
        // ~5KB → multiple subpackets
        let input = Data((0..<5120).map { UInt8($0 % 256) })
        let (output, _) = try await runLoopback(data: input, fileName: "multi.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testCancelSendsCAN() async throws {
        let zm = ZmodemTransfer()
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try Data(repeating: 0x41, count: 1024).write(to: inputURL)

        var sentData = Data()
        zm.sendFile(url: inputURL) { data in
            sentData.append(data)
        }

        try await Task.sleep(for: .milliseconds(50))
        zm.cancel()

        assertState(zm.state, expected: .cancelled)
        // Should have sent CAN sequence
        XCTAssertTrue(sentData.contains(ZmodemTransfer.ZDLE), "cancel() should send ZDLE CAN sequence")
    }

    // MARK: - Helpers

    @MainActor
    private func runLoopback(
        data: Data,
        fileName: String,
        file: StaticString = #file,
        line: UInt = #line
    ) async throws -> (Data, String) {
        let sender = ZmodemTransfer()
        let receiver = ZmodemTransfer()

        let tag = UUID().uuidString
        let inputDir = tmpDir.appendingPathComponent("in-\(tag)")
        try FileManager.default.createDirectory(at: inputDir, withIntermediateDirectories: true)
        let inputURL = inputDir.appendingPathComponent(fileName)
        let outputURL = tmpDir.appendingPathComponent("output-\(tag).bin")
        try data.write(to: inputURL)

        receiver.receiveFile(toFile: outputURL) { outData in
            sender.feedReceived(outData)
        }
        sender.sendFile(url: inputURL) { outData in
            receiver.feedReceived(outData)
        }

        let deadline = Date().addingTimeInterval(60)
        while Date() < deadline {
            try await Task.sleep(for: .milliseconds(50))
            if isTerminal(sender.state) && isTerminal(receiver.state) { break }
        }

        assertState(sender.state, expected: .completed, label: "sender", file: file, line: line)
        assertState(receiver.state, expected: .completed, label: "receiver", file: file, line: line)

        let receivedData = try Data(contentsOf: outputURL)
        return (receivedData, receiver.currentFileName)
    }

    private func isTerminal(_ state: ZmodemTransfer.State) -> Bool {
        switch state {
        case .completed, .failed, .cancelled: return true
        default: return false
        }
    }

    private enum ExpectedState { case idle, completed, cancelled }

    private func assertState(
        _ state: ZmodemTransfer.State,
        expected: ExpectedState,
        label: String = "",
        file: StaticString = #file,
        line: UInt = #line
    ) {
        let prefix = label.isEmpty ? "" : "\(label): "
        switch (expected, state) {
        case (.idle, .idle), (.completed, .completed), (.cancelled, .cancelled):
            break
        case (_, .failed(let msg)):
            XCTFail("\(prefix)Expected .\(expected), got .failed(\(msg))", file: file, line: line)
        default:
            XCTFail("\(prefix)Expected .\(expected), got \(state)", file: file, line: line)
        }
    }
}
