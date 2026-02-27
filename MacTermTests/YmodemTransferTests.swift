import XCTest
@testable import MacTerm

final class YmodemTransferTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("YmodemTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    // MARK: - Block 0 Tests

    func testBuildBlock0_format() {
        let block = YmodemTransfer.buildBlock0(fileName: "test.bin", fileSize: 1234)
        XCTAssertEqual(block.count, 128)

        // "test.bin\0" starts at byte 0
        let nameEnd = block.firstIndex(of: 0x00)!
        let name = String(data: Data(block[0..<nameEnd]), encoding: .utf8)
        XCTAssertEqual(name, "test.bin")

        // "1234\0" follows
        let sizeStart = nameEnd + 1
        let sizeEnd = block[sizeStart...].firstIndex(of: 0x00)!
        let sizeStr = String(data: Data(block[sizeStart..<sizeEnd]), encoding: .utf8)
        XCTAssertEqual(sizeStr, "1234")

        // Rest should be 0x00 padding
        for i in (sizeEnd + 1)..<128 {
            XCTAssertEqual(block[i], 0x00, "Byte \(i) should be 0x00 padding")
        }
    }

    func testParseBlock0_normal() {
        let block = YmodemTransfer.buildBlock0(fileName: "hello.txt", fileSize: 42)
        let result = YmodemTransfer.parseBlock0(block)
        XCTAssertNotNil(result)
        XCTAssertEqual(result?.fileName, "hello.txt")
        XCTAssertEqual(result?.fileSize, 42)
    }

    func testParseBlock0_unicodeName() {
        let block = YmodemTransfer.buildBlock0(fileName: "café.txt", fileSize: 100)
        let result = YmodemTransfer.parseBlock0(block)
        XCTAssertNotNil(result)
        XCTAssertEqual(result?.fileName, "café.txt")
        XCTAssertEqual(result?.fileSize, 100)
    }

    func testParseBlock0_null() {
        // Null block (all zeros) = end of batch
        let block = Data(repeating: 0x00, count: 128)
        XCTAssertNil(YmodemTransfer.parseBlock0(block))
    }

    func testParseBlock0_noSize() {
        // Build a block with filename but no size
        var block = Data()
        block.append(contentsOf: "test.bin".utf8)
        block.append(0x00) // null after filename
        // Fill rest with zeros (no size string)
        while block.count < 128 { block.append(0x00) }

        let result = YmodemTransfer.parseBlock0(block)
        XCTAssertNotNil(result)
        XCTAssertEqual(result?.fileName, "test.bin")
        XCTAssertEqual(result?.fileSize, 0)
    }

    func testParseBlock0_roundTrip() {
        let names = ["file.bin", "long-filename-with-dashes.dat", "a.b"]
        let sizes = [0, 1, 128, 1024, 65536, 1048576]

        for name in names {
            for size in sizes {
                let block = YmodemTransfer.buildBlock0(fileName: name, fileSize: size)
                let result = YmodemTransfer.parseBlock0(block)
                XCTAssertNotNil(result, "Round-trip failed for \(name)/\(size)")
                XCTAssertEqual(result?.fileName, name)
                XCTAssertEqual(result?.fileSize, size)
            }
        }
    }

    // MARK: - Block Splitting Tests

    func testSplitBlocks_small() {
        let ym = YmodemTransfer()
        let data = Data(repeating: 0x41, count: 50)
        let blocks = ym.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 1)
        XCTAssertFalse(blocks[0].isLarge, "50 bytes → SOH (small) block")
        XCTAssertEqual(blocks[0].data.count, 128)
    }

    func testSplitBlocks_exact128() {
        let ym = YmodemTransfer()
        let data = Data(repeating: 0x42, count: 128)
        let blocks = ym.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 1)
        XCTAssertFalse(blocks[0].isLarge, "Exactly 128 bytes → SOH block")
    }

    func testSplitBlocks_129bytes() {
        let ym = YmodemTransfer()
        let data = Data(repeating: 0x43, count: 129)
        let blocks = ym.splitIntoBlocks(data)
        // 129 bytes: first chunk > 128, so use STX (1024), gets all data
        XCTAssertEqual(blocks.count, 1)
        XCTAssertTrue(blocks[0].isLarge, "129 bytes → STX block")
        XCTAssertEqual(blocks[0].data.count, 1024)
    }

    func testSplitBlocks_exact1024() {
        let ym = YmodemTransfer()
        let data = Data(repeating: 0x44, count: 1024)
        let blocks = ym.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 1)
        XCTAssertTrue(blocks[0].isLarge)
        XCTAssertEqual(blocks[0].data.count, 1024)
    }

    func testSplitBlocks_multiBlock() {
        let ym = YmodemTransfer()
        // 3000 bytes → 2 STX blocks (1024+1024) + 1 STX block (952 padded to 1024)
        let data = Data(repeating: 0x45, count: 3000)
        let blocks = ym.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 3)
        XCTAssertTrue(blocks[0].isLarge)
        XCTAssertTrue(blocks[1].isLarge)
        // Last block: 3000 - 2048 = 952, which is > 128, so STX
        XCTAssertTrue(blocks[2].isLarge)
    }

    func testSplitBlocks_1025bytes() {
        let ym = YmodemTransfer()
        // 1025 bytes: 1 STX (1024) + 1 SOH (1 byte padded to 128)
        let data = Data(repeating: 0x46, count: 1025)
        let blocks = ym.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 2)
        XCTAssertTrue(blocks[0].isLarge)
        XCTAssertFalse(blocks[1].isLarge, "1 remaining byte → SOH block")
    }

    // MARK: - Packet Structure Tests

    func testPacketStructure_SOH() {
        let payload = Data(repeating: 0x55, count: 128)
        let packet = YmodemTransfer.buildPacket(data: payload, seqNum: 3, isLarge: false)

        XCTAssertEqual(packet.count, 128 + 5) // SOH + seq + ~seq + 128 + CRC(2)
        XCTAssertEqual(packet[0], YmodemTransfer.SOH)
        XCTAssertEqual(packet[1], 3)    // seqNum
        XCTAssertEqual(packet[2], 0xFC) // ~3
        XCTAssertEqual(Data(packet[3..<131]), payload)

        let crc = TransferCRC.crc16(payload)
        XCTAssertEqual(packet[131], UInt8(crc >> 8))
        XCTAssertEqual(packet[132], UInt8(crc & 0xFF))
    }

    func testPacketStructure_STX() {
        let payload = Data(repeating: 0xAA, count: 1024)
        let packet = YmodemTransfer.buildPacket(data: payload, seqNum: 1, isLarge: true)

        XCTAssertEqual(packet.count, 1024 + 5)
        XCTAssertEqual(packet[0], YmodemTransfer.STX)
        XCTAssertEqual(packet[1], 1)
        XCTAssertEqual(packet[2], 0xFE)
    }

    // MARK: - Reset

    func testResetClearsState() {
        let ym = YmodemTransfer()
        ym.blockNumber = 5
        ym.totalBlocks = 10
        ym.progress = 0.5
        ym.currentFileName = "test.bin"
        ym.currentFileSize = 1024

        ym.reset()

        XCTAssertEqual(ym.blockNumber, 0)
        XCTAssertEqual(ym.totalBlocks, 0)
        XCTAssertEqual(ym.progress, 0)
        XCTAssertEqual(ym.currentFileName, "")
        XCTAssertEqual(ym.currentFileSize, 0)
        assertState(ym.state, expected: .idle)
    }

    // MARK: - Loopback Tests

    @MainActor
    func testLoopbackSmallFile() async throws {
        let input = Data("Hello, YMODEM!".utf8)
        let (output, name) = try await runLoopback(data: input, fileName: "hello.txt")
        XCTAssertEqual(output, input)
        XCTAssertEqual(name, "hello.txt")
    }

    @MainActor
    func testLoopbackExact128() async throws {
        let input = Data(repeating: 0x55, count: 128)
        let (output, _) = try await runLoopback(data: input, fileName: "exact128.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackExact1024() async throws {
        let input = Data(repeating: 0x66, count: 1024)
        let (output, _) = try await runLoopback(data: input, fileName: "exact1024.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackMultiBlock() async throws {
        // ~3KB → multiple blocks
        let input = Data((0..<3000).map { UInt8($0 % 256) })
        let (output, _) = try await runLoopback(data: input, fileName: "multi.bin")
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackLargeFile() async throws {
        // ~64KB
        let input = Data((0..<65536).map { UInt8($0 % 256) })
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
    func testLoopbackFileWith0x1A() async throws {
        // YMODEM uses file size from Block 0, so 0x1A bytes should survive
        let input = Data([0x41, 0x1A, 0x1A, 0x42])
        let (output, _) = try await runLoopback(data: input, fileName: "sub.bin")
        XCTAssertEqual(output, input, "YMODEM should preserve 0x1A bytes (uses file size, not SUB stripping)")
    }

    @MainActor
    func testLoopbackFilenamePreserved() async throws {
        let input = Data("test".utf8)
        let sender = YmodemTransfer()
        let receiver = YmodemTransfer()

        let tag = UUID().uuidString
        let inputURL = tmpDir.appendingPathComponent("input-\(tag).bin")
        let outputURL = tmpDir.appendingPathComponent("output-\(tag).bin")
        try input.write(to: inputURL)

        receiver.receiveFile(toFile: outputURL) { outData in
            sender.feedReceived(outData)
        }
        sender.sendFile(url: inputURL) { outData in
            receiver.feedReceived(outData)
        }

        let deadline = Date().addingTimeInterval(30)
        while Date() < deadline {
            try await Task.sleep(for: .milliseconds(50))
            if isTerminal(sender.state) && isTerminal(receiver.state) { break }
        }

        assertState(sender.state, expected: .completed, label: "sender")
        assertState(receiver.state, expected: .completed, label: "receiver")

        // The receiver should have captured the filename from Block 0
        let expectedName = inputURL.lastPathComponent
        XCTAssertEqual(receiver.currentFileName, expectedName)
    }

    // MARK: - Error Handling Tests

    @MainActor
    func testReceiveRejectsBadCRC() async throws {
        let receiver = YmodemTransfer()
        let outputURL = tmpDir.appendingPathComponent("output.bin")

        var responses: [Data] = []
        receiver.receiveFile(toFile: outputURL) { data in
            responses.append(data)
        }

        // Wait for initial 'C'
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(responses.count, 1)
        XCTAssertEqual(responses[0], Data([YmodemTransfer.CRC_INIT]))

        // Build Block 0 with bad CRC
        let block0Data = YmodemTransfer.buildBlock0(fileName: "test.bin", fileSize: 10)
        var packet = Data([YmodemTransfer.SOH, 0x00, 0xFF])
        packet.append(block0Data)
        let crc = TransferCRC.crc16(block0Data)
        packet.append(UInt8((crc >> 8) ^ 0xFF)) // corrupt CRC
        packet.append(UInt8(crc & 0xFF))

        receiver.feedReceived(packet)
        try await Task.sleep(for: .milliseconds(200))

        // Receiver should NAK or fail
        if case .failed(let msg) = receiver.state {
            XCTAssertTrue(msg.contains("CRC"), "Expected CRC error, got: \(msg)")
        } else {
            // Check for NAK response
            XCTAssertGreaterThanOrEqual(responses.count, 2)
            XCTAssertEqual(responses.last, Data([YmodemTransfer.NAK]))
        }

        receiver.cancel()
    }

    @MainActor
    func testCancelSendsCAN() async throws {
        let ym = YmodemTransfer()
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try Data(repeating: 0x41, count: 1024).write(to: inputURL)

        var sentCAN = false
        ym.sendFile(url: inputURL) { data in
            if data.contains(YmodemTransfer.CAN) { sentCAN = true }
        }

        try await Task.sleep(for: .milliseconds(50))
        ym.cancel()

        assertState(ym.state, expected: .cancelled)
        XCTAssertTrue(sentCAN, "cancel() should send CAN bytes")
    }

    @MainActor
    func testSendCancelledByReceiver() async throws {
        let ym = YmodemTransfer()
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try Data(repeating: 0x41, count: 128).write(to: inputURL)

        ym.sendFile(url: inputURL) { _ in }

        // Send CAN instead of 'C'
        try await Task.sleep(for: .milliseconds(50))
        ym.feedReceived(Data([YmodemTransfer.CAN]))

        try await Task.sleep(for: .milliseconds(300))

        if case .failed(let msg) = ym.state {
            XCTAssertTrue(msg.lowercased().contains("cancel"),
                          "Expected cancellation message, got: \(msg)")
        } else {
            XCTFail("Expected .failed state, got \(ym.state)")
        }
    }

    // MARK: - Helpers

    @MainActor
    private func runLoopback(
        data: Data,
        fileName: String,
        file: StaticString = #file,
        line: UInt = #line
    ) async throws -> (Data, String) {
        let sender = YmodemTransfer()
        let receiver = YmodemTransfer()

        let tag = UUID().uuidString
        // Use a subdirectory with UUID to avoid name collisions, but keep the
        // actual filename clean so the sender transmits just "fileName"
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

        let deadline = Date().addingTimeInterval(30)
        while Date() < deadline {
            try await Task.sleep(for: .milliseconds(50))
            if isTerminal(sender.state) && isTerminal(receiver.state) { break }
        }

        assertState(sender.state, expected: .completed, label: "sender", file: file, line: line)
        assertState(receiver.state, expected: .completed, label: "receiver", file: file, line: line)

        let receivedData = try Data(contentsOf: outputURL)
        return (receivedData, receiver.currentFileName)
    }

    private func isTerminal(_ state: YmodemTransfer.State) -> Bool {
        switch state {
        case .completed, .failed, .cancelled: return true
        default: return false
        }
    }

    private enum ExpectedState { case idle, completed, cancelled }

    private func assertState(
        _ state: YmodemTransfer.State,
        expected: ExpectedState,
        label: String = "",
        file: StaticString = #file,
        line: UInt = #line
    ) {
        let prefix = label.isEmpty ? "" : "\(label): "
        switch (expected, state) {
        case (.idle, .idle), (.completed, .completed), (.cancelled, .cancelled):
            break
        default:
            XCTFail("\(prefix)Expected .\(expected), got \(state)", file: file, line: line)
        }
    }
}
