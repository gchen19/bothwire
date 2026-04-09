import Foundation
#if canImport(Combine)
import Combine
#endif

/// XMODEM file transfer protocol implementation for serial connections.
///
/// Supports standard XMODEM with checksum (128-byte blocks).
/// Can both send and receive files.
class XmodemTransfer: ObservableObject {
    // XMODEM protocol constants
    static let SOH: UInt8 = 0x01
    static let EOT: UInt8 = 0x04
    static let ACK: UInt8 = 0x06
    static let NAK: UInt8 = 0x15
    static let CAN: UInt8 = 0x18
    static let SUB: UInt8 = 0x1A  // padding byte
    static let BLOCK_SIZE = 128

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

    private var sendFunction: ((Data) throws -> Void)?
    private var receivedBuffer = Data()
    private var pendingContinuation: CheckedContinuation<Data, Never>?
    private var pendingByteCount: Int = 0
    private var transferTask: Task<Void, Never>?
    private let bufferLock = NSLock()

    /// Feed received serial data into the XMODEM engine.
    /// Called from the serial connection's data interceptor.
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

    /// Wait for a specific number of bytes with timeout.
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

    /// Wait for a single byte with timeout.
    private func waitForByte(timeout: TimeInterval) async -> UInt8? {
        guard let data = await waitForBytes(count: 1, timeout: timeout) else { return nil }
        return data.isEmpty ? nil : data[0]
    }

    // MARK: - Send

    /// Sends a file via XMODEM protocol.
    func sendFile(url: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .send
        self.state = .sending
        self.receivedBuffer.removeAll()

        transferTask = Task { @MainActor in
            do {
                #if os(macOS)
                _ = url.startAccessingSecurityScopedResource()
                defer { url.stopAccessingSecurityScopedResource() }
                #endif

                let fileData = try Data(contentsOf: url)
                let blocks = splitIntoBlocks(fileData)
                self.totalBlocks = blocks.count

                // Wait for receiver's NAK to start transfer
                var gotNAK = false
                for _ in 0..<60 {
                    if Task.isCancelled { self.state = .cancelled; return }
                    if let byte = await self.waitForByte(timeout: 1) {
                        if byte == Self.NAK {
                            gotNAK = true
                            break
                        } else if byte == Self.CAN {
                            self.state = .failed("Transfer cancelled by receiver")
                            return
                        }
                    }
                }

                guard gotNAK else {
                    self.state = .failed("Receiver did not respond (timeout waiting for NAK)")
                    return
                }

                // Send each block
                var seqNum: UInt8 = 1
                for (index, block) in blocks.enumerated() {
                    if Task.isCancelled { self.state = .cancelled; return }

                    var retries = 0
                    while retries < 10 {
                        // Build packet: SOH + seqNum + ~seqNum + 128 bytes + checksum
                        var packet = Data([Self.SOH, seqNum, ~seqNum])
                        packet.append(block)
                        packet.append(self.checksum(block))

                        try send(packet)

                        // Wait for response
                        guard let response = await self.waitForByte(timeout: 10) else {
                            retries += 1
                            continue
                        }

                        if response == Self.ACK {
                            break  // Block accepted
                        } else if response == Self.NAK {
                            retries += 1
                            continue  // Retry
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

                // Send EOT
                try send(Data([Self.EOT]))
                _ = await self.waitForByte(timeout: 10)  // Wait for ACK

                self.state = .completed

            } catch {
                self.state = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Receive

    /// Receives a file via XMODEM protocol.
    func receiveFile(to url: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .receive
        self.state = .receiving
        self.receivedBuffer.removeAll()

        transferTask = Task { @MainActor in
            do {
                var fileData = Data()

                // Send initial NAK to start transfer
                try send(Data([Self.NAK]))

                var expectedSeq: UInt8 = 1

                while true {
                    if Task.isCancelled { self.state = .cancelled; return }

                    // Wait for SOH or EOT
                    guard let header = await self.waitForByte(timeout: 10) else {
                        self.state = .failed("Timeout waiting for data")
                        return
                    }

                    if header == Self.EOT {
                        // Transfer complete
                        try send(Data([Self.ACK]))
                        break
                    }

                    if header == Self.CAN {
                        self.state = .failed("Transfer cancelled by sender")
                        return
                    }

                    guard header == Self.SOH else {
                        // Unexpected byte, send NAK
                        try send(Data([Self.NAK]))
                        continue
                    }

                    // Read: seqNum + ~seqNum + 128 bytes + checksum = 131 bytes
                    guard let blockData = await self.waitForBytes(count: 131, timeout: 10),
                          blockData.count == 131 else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    let seqNum = blockData[0]
                    let seqComp = blockData[1]
                    let payload = Data(blockData[2..<130])
                    let receivedChecksum = blockData[130]

                    // Validate
                    guard seqNum == expectedSeq,
                          seqNum &+ seqComp == 0xFF,
                          self.checksum(payload) == receivedChecksum else {
                        try send(Data([Self.NAK]))
                        continue
                    }

                    fileData.append(payload)
                    try send(Data([Self.ACK]))

                    expectedSeq = expectedSeq &+ 1
                    self.blockNumber += 1
                    self.totalBlocks = self.blockNumber
                }

                // Strip trailing SUB padding from last block
                while fileData.last == Self.SUB {
                    fileData.removeLast()
                }

                try fileData.write(to: url)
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
        // Send CAN to remote
        try? sendFunction?(Data([Self.CAN, Self.CAN, Self.CAN]))
    }

    func reset() {
        transferTask?.cancel()
        state = .idle
        progress = 0
        blockNumber = 0
        totalBlocks = 0
        receivedBuffer.removeAll()
        pendingContinuation = nil
    }

    // MARK: - Helpers

    func splitIntoBlocks(_ data: Data) -> [Data] {
        var blocks: [Data] = []
        var offset = 0
        while offset < data.count {
            let end = min(offset + Self.BLOCK_SIZE, data.count)
            var block = Data(data[offset..<end])
            // Pad last block with SUB (0x1A)
            while block.count < Self.BLOCK_SIZE {
                block.append(Self.SUB)
            }
            blocks.append(block)
            offset += Self.BLOCK_SIZE
        }
        return blocks
    }

    func checksum(_ data: Data) -> UInt8 {
        var sum: UInt8 = 0
        for byte in data {
            sum = sum &+ byte
        }
        return sum
    }
}

#if MACTERM_GUI
import SwiftUI
import UniformTypeIdentifiers

/// A placeholder FileDocument used for the file exporter (XMODEM receive).
/// The actual file content is written by XmodemTransfer after the transfer completes.
struct XmodemReceiveDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.data] }
    static var writableContentTypes: [UTType] { [.data] }

    init() {}

    init(configuration: ReadConfiguration) throws {
        // Not used for reading
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        // Return empty data — XMODEM will overwrite the file
        FileWrapper(regularFileWithContents: Data())
    }
}
#endif
