import Foundation
#if canImport(Combine)
import Combine
#endif

/// YMODEM file transfer protocol implementation for serial connections.
///
/// Extends XMODEM with CRC-16, 1024-byte blocks, filename/size metadata,
/// and batch transfer support. Uses the same async pattern as XmodemTransfer.
class YmodemTransfer: ObservableObject {
    // Protocol constants
    static let SOH: UInt8 = 0x01   // 128-byte data block header
    static let STX: UInt8 = 0x02   // 1024-byte data block header
    static let EOT: UInt8 = 0x04   // End of transmission
    static let ACK: UInt8 = 0x06   // Acknowledge
    static let NAK: UInt8 = 0x15   // Negative acknowledge
    static let CAN: UInt8 = 0x18   // Cancel transfer
    static let CRC_INIT: UInt8 = 0x43  // 'C' — request CRC mode
    static let SUB: UInt8 = 0x1A   // Padding byte

    static let SMALL_BLOCK = 128
    static let LARGE_BLOCK = 1024

    enum State {
        case idle
        case sending
        case receiving
        case completed
        case failed(String)
        case cancelled
    }

    enum Direction {
        case send
        case receive
    }

    @Published var state: State = .idle
    @Published var progress: Double = 0
    @Published var blockNumber: Int = 0
    @Published var totalBlocks: Int = 0
    @Published var direction: Direction = .send
    @Published var currentFileName: String = ""
    @Published var currentFileSize: Int = 0

    private var sendFunction: ((Data) throws -> Void)?
    private var receivedBuffer = Data()
    private var pendingContinuation: CheckedContinuation<Data, Never>?
    private var pendingByteCount: Int = 0
    private var transferTask: Task<Void, Never>?
    private let bufferLock = NSLock()

    // MARK: - Data Feed (from serial interceptor)

    func feedReceived(_ data: Data) {
        var continuationToResume: CheckedContinuation<Data, Never>?
        var resultForContinuation = Data()

        bufferLock.withLock {
            receivedBuffer.append(data)

            if let continuation = pendingContinuation, receivedBuffer.count >= pendingByteCount {
                resultForContinuation = Data(receivedBuffer.prefix(pendingByteCount))
                receivedBuffer.removeFirst(pendingByteCount)
                pendingContinuation = nil
                pendingByteCount = 0
                continuationToResume = continuation
            }
        }

        continuationToResume?.resume(returning: resultForContinuation)
    }

    private func waitForBytes(count: Int, timeout: TimeInterval) async -> Data? {
        let immediate: Data? = bufferLock.withLock {
            if receivedBuffer.count >= count {
                let result = Data(receivedBuffer.prefix(count))
                receivedBuffer.removeFirst(count)
                return result
            }
            return nil
        }
        if let immediate { return immediate }

        return await withTaskGroup(of: Data?.self) { group in
            group.addTask {
                await withCheckedContinuation { continuation in
                    var shouldResume = false
                    var result = Data()

                    self.bufferLock.withLock {
                        self.pendingByteCount = count
                        self.pendingContinuation = continuation
                        if self.receivedBuffer.count >= count {
                            result = Data(self.receivedBuffer.prefix(count))
                            self.receivedBuffer.removeFirst(count)
                            self.pendingContinuation = nil
                            self.pendingByteCount = 0
                            shouldResume = true
                        }
                    }

                    if shouldResume {
                        continuation.resume(returning: result)
                    }
                }
            }

            group.addTask {
                try? await Task.sleep(for: .seconds(timeout))
                return nil
            }

            if let result = await group.next() {
                group.cancelAll()
                if result == nil {
                    var contToResume: CheckedContinuation<Data, Never>?
                    var partial = Data()

                    self.bufferLock.withLock {
                        if let cont = self.pendingContinuation {
                            self.pendingContinuation = nil
                            self.pendingByteCount = 0
                            partial = Data(self.receivedBuffer.prefix(count))
                            self.receivedBuffer.removeAll()
                            contToResume = cont
                        }
                    }

                    contToResume?.resume(returning: partial)
                }
                return result
            }
            return nil
        }
    }

    private func waitForByte(timeout: TimeInterval) async -> UInt8? {
        guard let data = await waitForBytes(count: 1, timeout: timeout) else { return nil }
        return data.isEmpty ? nil : data[0]
    }

    // MARK: - Pure Functions

    /// Build Block 0 (metadata block) containing filename and file size.
    /// Format: "filename\0filesize\0" padded to 128 bytes with 0x00.
    static func buildBlock0(fileName: String, fileSize: Int) -> Data {
        var block = Data()
        block.append(contentsOf: fileName.utf8)
        block.append(0x00) // null separator
        block.append(contentsOf: "\(fileSize)".utf8)
        block.append(0x00) // null terminator

        // Pad to 128 bytes with 0x00
        while block.count < SMALL_BLOCK {
            block.append(0x00)
        }
        // Truncate if somehow longer (shouldn't happen with reasonable filenames)
        if block.count > SMALL_BLOCK {
            block = Data(block.prefix(SMALL_BLOCK))
        }
        return block
    }

    /// Parse Block 0 to extract filename and file size.
    /// Returns nil for a null block (all zeros = end of batch).
    static func parseBlock0(_ data: Data) -> (fileName: String, fileSize: Int)? {
        guard data.count >= SMALL_BLOCK else { return nil }

        // Check for null block (end of batch)
        let block = Data(data.prefix(SMALL_BLOCK))
        if block.allSatisfy({ $0 == 0x00 }) {
            return nil
        }

        // Find the filename (null-terminated)
        guard let firstNull = block.firstIndex(of: 0x00) else { return nil }
        let fileNameData = Data(block[block.startIndex..<firstNull])
        guard let fileName = String(data: fileNameData, encoding: .utf8), !fileName.isEmpty else {
            return nil
        }

        // Parse file size after the first null
        let afterNull = firstNull + 1
        if afterNull < block.endIndex {
            let remaining = Data(block[afterNull...])
            if let secondNull = remaining.firstIndex(of: 0x00) {
                let sizeData = Data(remaining[remaining.startIndex..<secondNull])
                if let sizeStr = String(data: sizeData, encoding: .utf8),
                   let size = Int(sizeStr) {
                    return (fileName, size)
                }
            }
            // Try parsing to end of non-null data
            if let sizeStr = String(data: remaining.prefix(while: { $0 != 0x00 }), encoding: .utf8),
               let size = Int(sizeStr) {
                return (fileName, size)
            }
        }

        // Filename found but no valid size — return with size 0
        return (fileName, 0)
    }

    /// Split file data into YMODEM blocks.
    /// Prefers 1024-byte STX blocks; uses 128-byte SOH for the last partial block.
    func splitIntoBlocks(_ data: Data) -> [(data: Data, isLarge: Bool)] {
        var blocks: [(data: Data, isLarge: Bool)] = []
        var offset = 0

        while offset < data.count {
            let remaining = data.count - offset

            if remaining > Self.SMALL_BLOCK {
                // Use large (1024-byte) block
                let end = min(offset + Self.LARGE_BLOCK, data.count)
                var block = Data(data[offset..<end])
                // Pad with SUB if partial
                while block.count < Self.LARGE_BLOCK {
                    block.append(Self.SUB)
                }
                blocks.append((block, true))
                offset += Self.LARGE_BLOCK
            } else {
                // Use small (128-byte) block for final portion
                var block = Data(data[offset..<data.count])
                while block.count < Self.SMALL_BLOCK {
                    block.append(Self.SUB)
                }
                blocks.append((block, false))
                offset += Self.SMALL_BLOCK
            }
        }

        return blocks
    }

    /// Build a YMODEM packet: SOH/STX + seqNum + ~seqNum + data + CRC-Hi + CRC-Lo
    static func buildPacket(data: Data, seqNum: UInt8, isLarge: Bool) -> Data {
        var packet = Data()
        packet.append(isLarge ? STX : SOH)
        packet.append(seqNum)
        packet.append(~seqNum)
        packet.append(data)
        let crc = TransferCRC.crc16(data)
        packet.append(UInt8(crc >> 8))   // CRC high byte
        packet.append(UInt8(crc & 0xFF)) // CRC low byte
        return packet
    }

    // MARK: - Send

    /// Send a file via YMODEM protocol.
    func sendFile(url: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .send
        self.state = .sending
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.blockNumber = 0

        transferTask = Task { @MainActor in
            do {
                #if os(macOS)
                _ = url.startAccessingSecurityScopedResource()
                defer { url.stopAccessingSecurityScopedResource() }
                #endif

                let fileData = try Data(contentsOf: url)
                let fileName = url.lastPathComponent
                self.currentFileName = fileName
                self.currentFileSize = fileData.count

                let blocks = self.splitIntoBlocks(fileData)
                self.totalBlocks = blocks.count

                // Step 1: Wait for receiver's 'C' (CRC mode request)
                var gotC = false
                for _ in 0..<60 {
                    if Task.isCancelled { self.state = .cancelled; return }
                    if let byte = await self.waitForByte(timeout: 1) {
                        if byte == Self.CRC_INIT {
                            gotC = true
                            break
                        } else if byte == Self.CAN {
                            self.state = .failed("Transfer cancelled by receiver")
                            return
                        }
                    }
                }
                guard gotC else {
                    self.state = .failed("Receiver did not respond (timeout waiting for 'C')")
                    return
                }

                // Step 2: Send Block 0 (metadata)
                let block0Data = Self.buildBlock0(fileName: fileName, fileSize: fileData.count)
                let block0Packet = Self.buildPacket(data: block0Data, seqNum: 0x00, isLarge: false)
                try send(block0Packet)

                // Wait for ACK
                guard let ack1 = await self.waitForByte(timeout: 10), ack1 == Self.ACK else {
                    self.state = .failed("No ACK for Block 0")
                    return
                }

                // Wait for 'C' to start data transfer
                guard let c2 = await self.waitForByte(timeout: 10), c2 == Self.CRC_INIT else {
                    self.state = .failed("No 'C' after Block 0 ACK")
                    return
                }

                // Step 3: Send data blocks
                var seqNum: UInt8 = 1
                for (index, block) in blocks.enumerated() {
                    if Task.isCancelled { self.state = .cancelled; return }

                    var retries = 0
                    while retries < 10 {
                        let packet = Self.buildPacket(data: block.data, seqNum: seqNum, isLarge: block.isLarge)
                        try send(packet)

                        guard let response = await self.waitForByte(timeout: 10) else {
                            retries += 1
                            continue
                        }

                        if response == Self.ACK {
                            break
                        } else if response == Self.NAK {
                            retries += 1
                            continue
                        } else if response == Self.CAN {
                            self.state = .failed("Transfer cancelled by receiver")
                            return
                        }
                    }

                    if retries >= 10 {
                        self.state = .failed("Too many retries on block \(index + 1)")
                        return
                    }

                    seqNum = seqNum &+ 1
                    self.blockNumber = index + 1
                    self.progress = Double(index + 1) / Double(blocks.count)
                }

                // Step 4: Dual-EOT handshake
                try send(Data([Self.EOT]))
                if let eotResp = await self.waitForByte(timeout: 10), eotResp == Self.NAK {
                    // Send second EOT
                    try send(Data([Self.EOT]))
                    _ = await self.waitForByte(timeout: 10) // Wait for ACK
                }

                // Step 5: Wait for 'C', send null Block 0 (end of batch)
                if let c3 = await self.waitForByte(timeout: 10), c3 == Self.CRC_INIT {
                    let nullBlock0 = Data(repeating: 0x00, count: Self.SMALL_BLOCK)
                    let nullPacket = Self.buildPacket(data: nullBlock0, seqNum: 0x00, isLarge: false)
                    try send(nullPacket)
                    _ = await self.waitForByte(timeout: 10) // Wait for ACK
                }

                self.state = .completed

            } catch {
                self.state = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Receive

    /// Receive a file via YMODEM protocol.
    /// The destinationDir is the folder where the received file will be saved.
    /// The filename comes from Block 0 metadata.
    func receiveFile(to destinationDir: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .receive
        self.state = .receiving
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.blockNumber = 0

        transferTask = Task { @MainActor in
            do {
                // Send 'C' to request CRC mode
                try send(Data([Self.CRC_INIT]))

                // Receive Block 0
                guard let header0 = await self.waitForByte(timeout: 60) else {
                    self.state = .failed("Timeout waiting for Block 0")
                    return
                }

                guard header0 == Self.SOH else {
                    if header0 == Self.CAN {
                        self.state = .failed("Transfer cancelled by sender")
                    } else {
                        self.state = .failed("Expected SOH for Block 0, got 0x\(String(format: "%02X", header0))")
                    }
                    return
                }

                // Read Block 0: seqNum(1) + ~seqNum(1) + data(128) + CRC(2) = 132 bytes
                guard let block0Raw = await self.waitForBytes(count: 132, timeout: 10),
                      block0Raw.count == 132 else {
                    self.state = .failed("Incomplete Block 0")
                    return
                }

                let seq0 = block0Raw[0]
                let seqComp0 = block0Raw[1]
                let block0Data = Data(block0Raw[2..<130])
                let crcHi0 = block0Raw[130]
                let crcLo0 = block0Raw[131]

                // Validate Block 0
                guard seq0 == 0x00, seq0 &+ seqComp0 == 0xFF else {
                    try send(Data([Self.NAK]))
                    self.state = .failed("Bad sequence number in Block 0")
                    return
                }

                let expectedCRC0 = TransferCRC.crc16(block0Data)
                let receivedCRC0 = (UInt16(crcHi0) << 8) | UInt16(crcLo0)
                guard expectedCRC0 == receivedCRC0 else {
                    try send(Data([Self.NAK]))
                    self.state = .failed("CRC error in Block 0")
                    return
                }

                // Check for null block (end of batch)
                guard let metadata = Self.parseBlock0(block0Data) else {
                    try send(Data([Self.ACK]))
                    self.state = .completed
                    return
                }

                self.currentFileName = metadata.fileName
                self.currentFileSize = metadata.fileSize

                // ACK Block 0 + send 'C' to start data transfer
                try send(Data([Self.ACK, Self.CRC_INIT]))

                // Receive data blocks
                var fileData = Data()
                var expectedSeq: UInt8 = 1

                while true {
                    if Task.isCancelled { self.state = .cancelled; return }

                    guard let header = await self.waitForByte(timeout: 10) else {
                        self.state = .failed("Timeout waiting for data block")
                        return
                    }

                    if header == Self.EOT {
                        // Dual-EOT: NAK the first EOT, wait for second
                        try send(Data([Self.NAK]))
                        guard let eot2 = await self.waitForByte(timeout: 10), eot2 == Self.EOT else {
                            // If we don't get second EOT, accept anyway
                            break
                        }
                        try send(Data([Self.ACK]))
                        break
                    }

                    if header == Self.CAN {
                        self.state = .failed("Transfer cancelled by sender")
                        return
                    }

                    let isLarge = header == Self.STX
                    let blockSize = isLarge ? Self.LARGE_BLOCK : Self.SMALL_BLOCK
                    guard header == Self.SOH || header == Self.STX else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    // Read: seqNum(1) + ~seqNum(1) + data(blockSize) + CRC(2)
                    let readSize = 2 + blockSize + 2
                    guard let blockRaw = await self.waitForBytes(count: readSize, timeout: 10),
                          blockRaw.count == readSize else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    let seqNum = blockRaw[0]
                    let seqComp = blockRaw[1]
                    let payload = Data(blockRaw[2..<(2 + blockSize)])
                    let crcHi = blockRaw[2 + blockSize]
                    let crcLo = blockRaw[2 + blockSize + 1]

                    // Validate sequence number
                    guard seqNum == expectedSeq, seqNum &+ seqComp == 0xFF else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    // Validate CRC
                    let expectedCRC = TransferCRC.crc16(payload)
                    let receivedCRC = (UInt16(crcHi) << 8) | UInt16(crcLo)
                    guard expectedCRC == receivedCRC else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    fileData.append(payload)
                    try send(Data([Self.ACK]))

                    expectedSeq = expectedSeq &+ 1
                    self.blockNumber += 1
                    self.totalBlocks = self.blockNumber
                    if self.currentFileSize > 0 {
                        self.progress = min(1.0, Double(fileData.count) / Double(self.currentFileSize))
                    }
                }

                // Send 'C' for next file in batch, then expect null Block 0
                try send(Data([Self.CRC_INIT]))
                if let nextHeader = await self.waitForByte(timeout: 10), nextHeader == Self.SOH {
                    // Read the null Block 0
                    if let nullBlock = await self.waitForBytes(count: 132, timeout: 10),
                       nullBlock.count == 132 {
                        let nullPayload = Data(nullBlock[2..<130])
                        if Self.parseBlock0(nullPayload) == nil {
                            // Null block — end of batch, ACK it
                            try send(Data([Self.ACK]))
                        }
                    }
                }

                // Truncate to actual file size (removes SUB padding)
                if metadata.fileSize > 0 && fileData.count > metadata.fileSize {
                    fileData = Data(fileData.prefix(metadata.fileSize))
                }

                // Write file
                let fileURL = destinationDir.appendingPathComponent(metadata.fileName)
                try fileData.write(to: fileURL)

                self.state = .completed

            } catch {
                self.state = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Receive (to specific file URL, for testing)

    /// Receive a file via YMODEM, writing to a specific file URL.
    /// Used for testing where the filename from Block 0 is captured but written to a known path.
    func receiveFile(toFile fileURL: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .receive
        self.state = .receiving
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.blockNumber = 0

        transferTask = Task { @MainActor in
            do {
                try send(Data([Self.CRC_INIT]))

                guard let header0 = await self.waitForByte(timeout: 60) else {
                    self.state = .failed("Timeout waiting for Block 0")
                    return
                }

                guard header0 == Self.SOH else {
                    if header0 == Self.CAN {
                        self.state = .failed("Transfer cancelled by sender")
                    } else {
                        self.state = .failed("Expected SOH for Block 0, got 0x\(String(format: "%02X", header0))")
                    }
                    return
                }

                guard let block0Raw = await self.waitForBytes(count: 132, timeout: 10),
                      block0Raw.count == 132 else {
                    self.state = .failed("Incomplete Block 0")
                    return
                }

                let seq0 = block0Raw[0]
                let seqComp0 = block0Raw[1]
                let block0Data = Data(block0Raw[2..<130])
                let crcHi0 = block0Raw[130]
                let crcLo0 = block0Raw[131]

                guard seq0 == 0x00, seq0 &+ seqComp0 == 0xFF else {
                    try send(Data([Self.NAK]))
                    self.state = .failed("Bad sequence number in Block 0")
                    return
                }

                let expectedCRC0 = TransferCRC.crc16(block0Data)
                let receivedCRC0 = (UInt16(crcHi0) << 8) | UInt16(crcLo0)
                guard expectedCRC0 == receivedCRC0 else {
                    try send(Data([Self.NAK]))
                    self.state = .failed("CRC error in Block 0")
                    return
                }

                guard let metadata = Self.parseBlock0(block0Data) else {
                    try send(Data([Self.ACK]))
                    self.state = .completed
                    return
                }

                self.currentFileName = metadata.fileName
                self.currentFileSize = metadata.fileSize

                try send(Data([Self.ACK, Self.CRC_INIT]))

                var fileData = Data()
                var expectedSeq: UInt8 = 1

                while true {
                    if Task.isCancelled { self.state = .cancelled; return }

                    guard let header = await self.waitForByte(timeout: 10) else {
                        self.state = .failed("Timeout waiting for data block")
                        return
                    }

                    if header == Self.EOT {
                        try send(Data([Self.NAK]))
                        guard let eot2 = await self.waitForByte(timeout: 10), eot2 == Self.EOT else {
                            break
                        }
                        try send(Data([Self.ACK]))
                        break
                    }

                    if header == Self.CAN {
                        self.state = .failed("Transfer cancelled by sender")
                        return
                    }

                    let isLarge = header == Self.STX
                    let blockSize = isLarge ? Self.LARGE_BLOCK : Self.SMALL_BLOCK
                    guard header == Self.SOH || header == Self.STX else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    let readSize = 2 + blockSize + 2
                    guard let blockRaw = await self.waitForBytes(count: readSize, timeout: 10),
                          blockRaw.count == readSize else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    let seqNum = blockRaw[0]
                    let seqComp = blockRaw[1]
                    let payload = Data(blockRaw[2..<(2 + blockSize)])
                    let crcHi = blockRaw[2 + blockSize]
                    let crcLo = blockRaw[2 + blockSize + 1]

                    guard seqNum == expectedSeq, seqNum &+ seqComp == 0xFF else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    let expectedCRC = TransferCRC.crc16(payload)
                    let receivedCRC = (UInt16(crcHi) << 8) | UInt16(crcLo)
                    guard expectedCRC == receivedCRC else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    fileData.append(payload)
                    try send(Data([Self.ACK]))

                    expectedSeq = expectedSeq &+ 1
                    self.blockNumber += 1
                    self.totalBlocks = self.blockNumber
                    if self.currentFileSize > 0 {
                        self.progress = min(1.0, Double(fileData.count) / Double(self.currentFileSize))
                    }
                }

                // Handle end-of-batch null Block 0
                try send(Data([Self.CRC_INIT]))
                if let nextHeader = await self.waitForByte(timeout: 10), nextHeader == Self.SOH {
                    if let nullBlock = await self.waitForBytes(count: 132, timeout: 10),
                       nullBlock.count == 132 {
                        let nullPayload = Data(nullBlock[2..<130])
                        if Self.parseBlock0(nullPayload) == nil {
                            try send(Data([Self.ACK]))
                        }
                    }
                }

                // Truncate to actual file size
                if metadata.fileSize > 0 && fileData.count > metadata.fileSize {
                    fileData = Data(fileData.prefix(metadata.fileSize))
                }

                try fileData.write(to: fileURL)
                self.state = .completed

            } catch {
                self.state = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Control

    func cancel() {
        transferTask?.cancel()
        state = .cancelled
        try? sendFunction?(Data([Self.CAN, Self.CAN, Self.CAN]))
    }

    func reset() {
        transferTask?.cancel()
        state = .idle
        progress = 0
        blockNumber = 0
        totalBlocks = 0
        currentFileName = ""
        currentFileSize = 0
        receivedBuffer.removeAll()
        pendingContinuation = nil
    }
}
