import XCTest
@testable import MacTerm

final class XmodemTransferTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("XmodemTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    // MARK: - Checksum Tests

    func testChecksumEmpty() {
        let x = XmodemTransfer()
        XCTAssertEqual(x.checksum(Data()), 0)
    }

    func testChecksumSingleByte() {
        let x = XmodemTransfer()
        XCTAssertEqual(x.checksum(Data([0x41])), 0x41)
    }

    func testChecksumWrapsAt256() {
        let x = XmodemTransfer()
        XCTAssertEqual(x.checksum(Data([0xFF, 0x01])), 0x00)
        XCTAssertEqual(x.checksum(Data([0xFF, 0x02])), 0x01)
    }

    func testChecksumKnownValue() {
        let x = XmodemTransfer()
        XCTAssertEqual(x.checksum(Data([1, 2, 3, 4, 5])), 15)
    }

    func testChecksumFullBlock() {
        let x = XmodemTransfer()
        let block = Data(repeating: 1, count: 128)
        XCTAssertEqual(x.checksum(block), 128) // 1*128 = 128
    }

    // MARK: - Block Splitting Tests

    func testSplitIntoBlocksEmpty() {
        let x = XmodemTransfer()
        XCTAssertEqual(x.splitIntoBlocks(Data()).count, 0)
    }

    func testSplitIntoBlocksSingleByte() {
        let x = XmodemTransfer()
        let blocks = x.splitIntoBlocks(Data([0x41]))
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(blocks[0].count, 128)
        XCTAssertEqual(blocks[0][0], 0x41)
        // Remaining bytes are SUB padding
        for i in 1..<128 {
            XCTAssertEqual(blocks[0][i], XmodemTransfer.SUB, "Byte \(i) should be SUB")
        }
    }

    func testSplitIntoBlocksExactBlockSize() {
        let x = XmodemTransfer()
        let data = Data(repeating: 0x42, count: 128)
        let blocks = x.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(blocks[0], data)
    }

    func testSplitIntoBlocksMultipleExact() {
        let x = XmodemTransfer()
        let data = Data(repeating: 0x43, count: 256)
        let blocks = x.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 2)
        XCTAssertEqual(blocks[0], Data(repeating: 0x43, count: 128))
        XCTAssertEqual(blocks[1], Data(repeating: 0x43, count: 128))
    }

    func testSplitIntoBlocksPartialLastBlock() {
        let x = XmodemTransfer()
        let data = Data(repeating: 0x44, count: 130)
        let blocks = x.splitIntoBlocks(data)
        XCTAssertEqual(blocks.count, 2)
        XCTAssertEqual(blocks[0], Data(repeating: 0x44, count: 128))
        XCTAssertEqual(blocks[1].count, 128)
        XCTAssertEqual(blocks[1][0], 0x44)
        XCTAssertEqual(blocks[1][1], 0x44)
        for i in 2..<128 {
            XCTAssertEqual(blocks[1][i], XmodemTransfer.SUB, "Byte \(i) should be SUB")
        }
    }

    // MARK: - Reset

    func testResetClearsState() {
        let x = XmodemTransfer()
        x.blockNumber = 5
        x.totalBlocks = 10
        x.progress = 0.5

        x.reset()

        XCTAssertEqual(x.blockNumber, 0)
        XCTAssertEqual(x.totalBlocks, 0)
        XCTAssertEqual(x.progress, 0)
        assertState(x.state, expected: .idle)
    }

    // MARK: - Protocol Loopback Tests
    //
    // These wire two XmodemTransfer instances together: the sender's
    // "send" closure feeds bytes into the receiver, and vice versa.
    // Both run as @MainActor Tasks that cooperatively interleave at
    // await points, giving us a full in-process protocol test with
    // no hardware required.

    @MainActor
    func testLoopbackSmallFile() async throws {
        let input = Data("Hello, XMODEM!".utf8)
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackExact128Bytes() async throws {
        let input = Data(repeating: 0x55, count: 128)
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackMultiBlock() async throws {
        // 300 bytes → 3 blocks (last one padded)
        let input = Data((0..<300).map { UInt8($0 % 256) })
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackLargeFile() async throws {
        // ~10 KB → 80 blocks
        let input = Data((0..<10240).map { UInt8($0 % 256) })
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackBinaryAllByteValues() async throws {
        // All 256 byte values — verifies control bytes (SOH, EOT, ACK,
        // NAK, CAN, SUB) pass through the data payload transparently
        let input = Data((0..<256).map { UInt8($0) })
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testLoopbackEmptyFile() async throws {
        let input = Data()
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
    }

    @MainActor
    func testSUBPaddingStripped() async throws {
        // 3-byte file: receiver must strip 125 bytes of 0x1A padding
        let input = Data([0x41, 0x42, 0x43])
        let output = try await runLoopback(data: input)
        XCTAssertEqual(output, input)
        XCTAssertEqual(output.count, 3, "Trailing SUB padding should be stripped")
    }

    @MainActor
    func testKnownLimitation_trailingSUBBytesAreStripped() async throws {
        // XMODEM cannot distinguish between legitimate trailing 0x1A bytes
        // and SUB padding. This is a known protocol limitation — document it.
        let input = Data([0x41, XmodemTransfer.SUB])
        let output = try await runLoopback(data: input)
        // The trailing 0x1A is stripped because it's indistinguishable from padding
        XCTAssertEqual(output, Data([0x41]))
        XCTAssertNotEqual(output, input,
                          "XMODEM strips trailing 0x1A — known protocol limitation")
    }

    // MARK: - Packet Structure Validation

    @MainActor
    func testPacketStructure() async throws {
        let xmodem = XmodemTransfer()
        let inputData = Data(repeating: 0x61, count: 128) // 'a' × 128
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try inputData.write(to: inputURL)

        var packets: [Data] = []
        xmodem.sendFile(url: inputURL) { data in
            packets.append(data)
        }

        // Yield so the send task starts, then provide NAK to initiate transfer
        try await Task.sleep(for: .milliseconds(50))
        xmodem.feedReceived(Data([XmodemTransfer.NAK]))
        try await Task.sleep(for: .milliseconds(300))

        // First captured packet should be the XMODEM data block
        XCTAssertGreaterThanOrEqual(packets.count, 1, "Should have sent at least one packet")
        let pkt = packets[0]
        XCTAssertEqual(pkt.count, 132, "SOH(1) + seq(1) + ~seq(1) + data(128) + checksum(1)")
        XCTAssertEqual(pkt[0], XmodemTransfer.SOH)
        XCTAssertEqual(pkt[1], 1, "First block sequence number")
        XCTAssertEqual(pkt[2], 0xFE, "Complement of sequence 1")

        let payload = Data(pkt[3..<131])
        XCTAssertEqual(payload, inputData)

        let expectedChecksum = inputData.reduce(0 as UInt8) { $0 &+ $1 }
        XCTAssertEqual(pkt[131], expectedChecksum, "Checksum byte")

        // ACK so sender proceeds to EOT
        xmodem.feedReceived(Data([XmodemTransfer.ACK]))
        try await Task.sleep(for: .milliseconds(300))

        XCTAssertEqual(packets.last, Data([XmodemTransfer.EOT]), "Last packet should be EOT")
    }

    // MARK: - Error Handling

    @MainActor
    func testReceiveRejectsBadChecksum() async throws {
        let receiver = XmodemTransfer()
        let outputURL = tmpDir.appendingPathComponent("output.bin")

        var responses: [Data] = []
        receiver.receiveFile(to: outputURL) { data in
            responses.append(data)
        }

        // Wait for the initial NAK
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(responses.count, 1)
        XCTAssertEqual(responses[0], Data([XmodemTransfer.NAK]))

        // Build a packet with an intentionally wrong checksum
        let payload = Data(repeating: 0x41, count: 128)
        let correctChecksum = payload.reduce(0 as UInt8) { $0 &+ $1 }
        var badPacket = Data([XmodemTransfer.SOH, 1, 0xFE])
        badPacket.append(payload)
        badPacket.append(correctChecksum &+ 1) // wrong

        receiver.feedReceived(badPacket)
        try await Task.sleep(for: .milliseconds(200))

        // Receiver should NAK the corrupted block
        XCTAssertGreaterThanOrEqual(responses.count, 2)
        XCTAssertEqual(responses[1], Data([XmodemTransfer.NAK]),
                       "Receiver should NAK a block with bad checksum")

        receiver.cancel()
    }

    @MainActor
    func testReceiveRejectsBadSequenceNumber() async throws {
        let receiver = XmodemTransfer()
        let outputURL = tmpDir.appendingPathComponent("output.bin")

        var responses: [Data] = []
        receiver.receiveFile(to: outputURL) { data in
            responses.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(responses.count, 1) // initial NAK

        // Build a packet with wrong sequence number (2 instead of expected 1)
        let payload = Data(repeating: 0x41, count: 128)
        let cksum = payload.reduce(0 as UInt8) { $0 &+ $1 }
        var badPacket = Data([XmodemTransfer.SOH, 2, 0xFD]) // seq=2, ~seq=0xFD
        badPacket.append(payload)
        badPacket.append(cksum)

        receiver.feedReceived(badPacket)
        try await Task.sleep(for: .milliseconds(200))

        XCTAssertGreaterThanOrEqual(responses.count, 2)
        XCTAssertEqual(responses[1], Data([XmodemTransfer.NAK]),
                       "Receiver should NAK a block with wrong sequence number")

        receiver.cancel()
    }

    @MainActor
    func testSendCancelledByReceiver() async throws {
        let xmodem = XmodemTransfer()
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try Data(repeating: 0x41, count: 128).write(to: inputURL)

        xmodem.sendFile(url: inputURL) { _ in }

        // Feed CAN instead of NAK
        try await Task.sleep(for: .milliseconds(50))
        xmodem.feedReceived(Data([XmodemTransfer.CAN]))

        try await Task.sleep(for: .milliseconds(300))

        if case .failed(let msg) = xmodem.state {
            XCTAssertTrue(msg.lowercased().contains("cancel"),
                          "Expected cancellation message, got: \(msg)")
        } else {
            XCTFail("Expected .failed state, got \(xmodem.state)")
        }
    }

    @MainActor
    func testReceiveCancelledBySender() async throws {
        let receiver = XmodemTransfer()
        let outputURL = tmpDir.appendingPathComponent("output.bin")

        receiver.receiveFile(to: outputURL) { _ in }

        // Wait for receiver to send initial NAK, then feed CAN
        try await Task.sleep(for: .milliseconds(100))
        receiver.feedReceived(Data([XmodemTransfer.CAN]))

        try await Task.sleep(for: .milliseconds(200))

        if case .failed(let msg) = receiver.state {
            XCTAssertTrue(msg.lowercased().contains("cancel"),
                          "Expected cancellation message, got: \(msg)")
        } else {
            XCTFail("Expected .failed state, got \(receiver.state)")
        }
    }

    // MARK: - Cancel

    @MainActor
    func testCancelSendsCAN() async throws {
        let xmodem = XmodemTransfer()
        let inputURL = tmpDir.appendingPathComponent("input.bin")
        try Data(repeating: 0x41, count: 1024).write(to: inputURL)

        var sentCAN = false
        xmodem.sendFile(url: inputURL) { data in
            if data.contains(XmodemTransfer.CAN) { sentCAN = true }
        }

        try await Task.sleep(for: .milliseconds(50))
        xmodem.cancel()

        assertState(xmodem.state, expected: .cancelled)
        XCTAssertTrue(sentCAN, "cancel() should send CAN bytes to remote")
    }

    // MARK: - Helpers

    @MainActor
    private func runLoopback(
        data: Data,
        file: StaticString = #file,
        line: UInt = #line
    ) async throws -> Data {
        let sender = XmodemTransfer()
        let receiver = XmodemTransfer()

        let tag = UUID().uuidString
        let inputURL = tmpDir.appendingPathComponent("input-\(tag).bin")
        let outputURL = tmpDir.appendingPathComponent("output-\(tag).bin")
        try data.write(to: inputURL)

        // Wire: receiver's outgoing bytes → sender's buffer, and vice versa
        receiver.receiveFile(to: outputURL) { outData in
            sender.feedReceived(outData)
        }
        sender.sendFile(url: inputURL) { outData in
            receiver.feedReceived(outData)
        }

        // Poll until both sides reach a terminal state (max 30 s)
        let deadline = Date().addingTimeInterval(30)
        while Date() < deadline {
            try await Task.sleep(for: .milliseconds(50))
            if isTerminal(sender.state) && isTerminal(receiver.state) { break }
        }

        assertState(sender.state, expected: .completed, label: "sender", file: file, line: line)
        assertState(receiver.state, expected: .completed, label: "receiver", file: file, line: line)

        return try Data(contentsOf: outputURL)
    }

    private func isTerminal(_ state: XmodemTransfer.State) -> Bool {
        switch state {
        case .completed, .failed, .cancelled: return true
        default: return false
        }
    }

    private enum ExpectedState { case idle, completed, cancelled }

    private func assertState(
        _ state: XmodemTransfer.State,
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
