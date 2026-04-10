import Foundation
#if canImport(Combine)
import Combine
#endif

/// ZMODEM file transfer protocol implementation for serial connections.
///
/// Features streaming data (no per-block ACK), ZDLE escape encoding,
/// CRC-16/CRC-32, crash recovery via ZRPOS, and auto-start detection.
class ZmodemTransfer: ObservableObject {
    // Protocol constants
    static let ZPAD: UInt8 = 0x2A   // '*'
    static let ZDLE: UInt8 = 0x18   // Escape character
    static let ZHEX: UInt8 = 0x42   // 'B' — hex header
    static let ZBIN: UInt8 = 0x41   // 'A' — binary header (CRC-16)
    static let ZBIN32: UInt8 = 0x43 // 'C' — binary header (CRC-32)

    static let XON: UInt8 = 0x11
    static let XOFF: UInt8 = 0x13
    static let CR: UInt8 = 0x0D
    static let LF: UInt8 = 0x0A

    // Subpacket terminators (embedded in ZDLE-escaped stream)
    static let ZCRCW: UInt8 = 0x6B  // 'k' — end of frame, wait for response
    static let ZCRCE: UInt8 = 0x68  // 'h' — end of frame, no response expected
    static let ZCRCG: UInt8 = 0x69  // 'i' — streaming, no response needed
    static let ZCRCQ: UInt8 = 0x6A  // 'j' — streaming, ZACK requested

    // Data subpacket size
    static let SUBPACKET_SIZE = 1024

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
    @Published var bytesTransferred: Int = 0
    @Published var totalBytes: Int = 0
    @Published var direction: Direction = .send
    @Published var currentFileName: String = ""

    private var sendFunction: ((Data) throws -> Void)?
    private var receivedBuffer = Data()
    private var pendingContinuation: CheckedContinuation<Data, Never>?
    private var pendingByteCount: Int = 0
    private var transferTask: Task<Void, Never>?
    private let bufferLock = NSLock()

    // MARK: - Data Feed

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

    /// Drain received buffer looking for a specific byte pattern (header detection).
    /// Returns all bytes consumed up to and including the match, or nil on timeout.
    private func waitForPattern(_ pattern: [UInt8], timeout: TimeInterval) async -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        var matchIndex = 0

        while Date() < deadline {
            if Task.isCancelled { return false }

            if let byte = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) {
                if byte == pattern[matchIndex] {
                    matchIndex += 1
                    if matchIndex == pattern.count {
                        return true
                    }
                } else {
                    matchIndex = byte == pattern[0] ? 1 : 0
                }
            } else {
                return false
            }
        }
        return false
    }

    // MARK: - ZDLE Codec

    /// Bytes that must be ZDLE-escaped in ZMODEM data.
    private static let mustEscape: Set<UInt8> = [
        0x00, 0x10, 0x11, 0x13, 0x0D, 0x18, // ZDLE
        0x80, 0x8D, 0x90, 0x91, 0x93
    ]

    /// ZDLE-encode data: escape control characters.
    static func zdleEncode(_ data: Data) -> Data {
        var result = Data()
        for byte in data {
            if mustEscape.contains(byte) {
                result.append(ZDLE)
                result.append(byte ^ 0x40)
            } else {
                result.append(byte)
            }
        }
        return result
    }

    /// ZDLE-decode data: unescape ZDLE sequences.
    /// Returns (decoded data, bytes consumed from input).
    /// Returns nil if the data is incomplete (ends mid-escape).
    static func zdleDecode(_ data: Data) -> (decoded: Data, consumed: Int)? {
        var result = Data()
        var i = 0
        while i < data.count {
            if data[i] == ZDLE {
                if i + 1 >= data.count {
                    return nil // incomplete escape
                }
                let next = data[i + 1]
                // Check for subpacket terminators
                if next == ZCRCW || next == ZCRCE || next == ZCRCG || next == ZCRCQ {
                    // This is a frame end marker, not data
                    return (result, i)
                }
                result.append(next ^ 0x40)
                i += 2
            } else {
                result.append(data[i])
                i += 1
            }
        }
        return (result, i)
    }

    /// ZDLE-encode a single byte.
    private static func zdleEncodeByte(_ byte: UInt8) -> Data {
        if mustEscape.contains(byte) {
            return Data([ZDLE, byte ^ 0x40])
        }
        return Data([byte])
    }

    // MARK: - Frame Types

    enum ZFrameType: UInt8 {
        case ZRQINIT = 0    // Request init (sender → receiver)
        case ZRINIT  = 1    // Receiver init (receiver → sender)
        case ZSINIT  = 2    // Sender init
        case ZACK    = 3    // Acknowledge
        case ZFILE   = 4    // File header
        case ZSKIP   = 5    // Skip file
        case ZNAK    = 6    // NAK (request retransmit)
        case ZABORT  = 7    // Abort
        case ZFIN    = 8    // Finish session
        case ZRPOS   = 9    // Resume position
        case ZDATA   = 10   // Data header
        case ZEOF    = 11   // End of file
        case ZFERR   = 12   // File error
        case ZCRC    = 13   // CRC request
        case ZCHALLENGE = 14 // Challenge
        case ZCOMPL  = 15   // Complete
        case ZCAN    = 16   // Cancel
    }

    struct ZHeader {
        let type: ZFrameType
        let p0: UInt8   // position byte 0 (LSB)
        let p1: UInt8
        let p2: UInt8
        let p3: UInt8   // position byte 3 (MSB)

        var position: UInt32 {
            UInt32(p0) | (UInt32(p1) << 8) | (UInt32(p2) << 16) | (UInt32(p3) << 24)
        }

        init(type: ZFrameType, position: UInt32 = 0) {
            self.type = type
            self.p0 = UInt8(position & 0xFF)
            self.p1 = UInt8((position >> 8) & 0xFF)
            self.p2 = UInt8((position >> 16) & 0xFF)
            self.p3 = UInt8((position >> 24) & 0xFF)
        }

        init(type: ZFrameType, p0: UInt8, p1: UInt8, p2: UInt8, p3: UInt8) {
            self.type = type
            self.p0 = p0
            self.p1 = p1
            self.p2 = p2
            self.p3 = p3
        }

        /// Generate a hex header: ZPAD ZPAD ZDLE ZHEX type+flags(hex) CRC16(hex) CR LF
        func toHex() -> Data {
            let headerBytes = Data([type.rawValue, p0, p1, p2, p3])
            let crc = TransferCRC.crc16(headerBytes)

            var result = Data([ZmodemTransfer.ZPAD, ZmodemTransfer.ZPAD, ZmodemTransfer.ZDLE, ZmodemTransfer.ZHEX])
            // Encode type + 4 flag bytes as hex ASCII
            for byte in headerBytes {
                result.append(contentsOf: hexChar(byte >> 4))
                result.append(contentsOf: hexChar(byte & 0x0F))
            }
            // CRC as hex ASCII
            result.append(contentsOf: hexChar(UInt8((crc >> 12) & 0x0F)))
            result.append(contentsOf: hexChar(UInt8((crc >> 8) & 0x0F)))
            result.append(contentsOf: hexChar(UInt8((crc >> 4) & 0x0F)))
            result.append(contentsOf: hexChar(UInt8(crc & 0x0F)))
            // Terminator
            result.append(ZmodemTransfer.CR)
            result.append(ZmodemTransfer.LF)
            // XON to release flow control
            result.append(ZmodemTransfer.XON)
            return result
        }

        /// Generate a binary CRC-16 header: ZPAD ZDLE ZBIN [ZDLE-encoded type+flags+CRC16]
        func toBinary16() -> Data {
            let headerBytes = Data([type.rawValue, p0, p1, p2, p3])
            let crc = TransferCRC.crc16(headerBytes)
            let crcBytes = Data([UInt8(crc & 0xFF), UInt8(crc >> 8)]) // little-endian

            var result = Data([ZmodemTransfer.ZPAD, ZmodemTransfer.ZDLE, ZmodemTransfer.ZBIN])
            result.append(ZmodemTransfer.zdleEncode(headerBytes))
            result.append(ZmodemTransfer.zdleEncode(crcBytes))
            return result
        }

        /// Generate a binary CRC-32 header: ZPAD ZDLE ZBIN32 [ZDLE-encoded type+flags+CRC32]
        func toBinary32() -> Data {
            let headerBytes = Data([type.rawValue, p0, p1, p2, p3])
            let crc = TransferCRC.crc32(headerBytes)
            let crcBytes = Data([
                UInt8(crc & 0xFF),
                UInt8((crc >> 8) & 0xFF),
                UInt8((crc >> 16) & 0xFF),
                UInt8((crc >> 24) & 0xFF)
            ])

            var result = Data([ZmodemTransfer.ZPAD, ZmodemTransfer.ZDLE, ZmodemTransfer.ZBIN32])
            result.append(ZmodemTransfer.zdleEncode(headerBytes))
            result.append(ZmodemTransfer.zdleEncode(crcBytes))
            return result
        }

        /// Parse a header given the format byte and remaining data.
        /// The data should start after ZPAD ZDLE <format>.
        static func parse(format: UInt8, data: Data) -> ZHeader? {
            switch format {
            case ZmodemTransfer.ZHEX:
                return parseHex(data)
            case ZmodemTransfer.ZBIN:
                return parseBinary16(data)
            case ZmodemTransfer.ZBIN32:
                return parseBinary32(data)
            default:
                return nil
            }
        }

        /// Parse hex header data (after ZPAD ZPAD ZDLE ZHEX).
        /// Expects 14 hex chars (5 bytes type+flags + 2 bytes CRC = 7 bytes = 14 hex chars)
        /// followed by CR LF.
        static func parseHex(_ data: Data) -> ZHeader? {
            guard data.count >= 14 else { return nil }

            var bytes = [UInt8]()
            for i in stride(from: 0, to: 14, by: 2) {
                guard let hi = unhexChar(data[i]),
                      let lo = unhexChar(data[i + 1]) else {
                    return nil
                }
                bytes.append((hi << 4) | lo)
            }

            // bytes: [type, p0, p1, p2, p3, crcHi, crcLo]
            let headerBytes = Data(bytes[0..<5])
            let expectedCRC = TransferCRC.crc16(headerBytes)
            let receivedCRC = (UInt16(bytes[5]) << 8) | UInt16(bytes[6])

            guard expectedCRC == receivedCRC else { return nil }

            guard let frameType = ZFrameType(rawValue: bytes[0]) else { return nil }
            return ZHeader(type: frameType, p0: bytes[1], p1: bytes[2], p2: bytes[3], p3: bytes[4])
        }

        /// Parse binary CRC-16 header data (ZDLE-encoded, after ZPAD ZDLE ZBIN).
        static func parseBinary16(_ data: Data) -> ZHeader? {
            guard let (decoded, _) = ZmodemTransfer.zdleDecode(data) else { return nil }
            return parseBinary16FromDecoded(decoded)
        }

        /// Parse binary CRC-16 from already-decoded bytes.
        static func parseBinary16FromDecoded(_ decoded: Data) -> ZHeader? {
            guard decoded.count >= 7 else { return nil } // 5 header + 2 CRC

            let headerBytes = Data(decoded[0..<5])
            let expectedCRC = TransferCRC.crc16(headerBytes)
            let receivedCRC = UInt16(decoded[5]) | (UInt16(decoded[6]) << 8) // little-endian

            guard expectedCRC == receivedCRC else { return nil }

            guard let frameType = ZFrameType(rawValue: decoded[0]) else { return nil }
            return ZHeader(type: frameType, p0: decoded[1], p1: decoded[2], p2: decoded[3], p3: decoded[4])
        }

        /// Parse binary CRC-32 header data (ZDLE-encoded, after ZPAD ZDLE ZBIN32).
        static func parseBinary32(_ data: Data) -> ZHeader? {
            guard let (decoded, _) = ZmodemTransfer.zdleDecode(data) else { return nil }
            return parseBinary32FromDecoded(decoded)
        }

        /// Parse binary CRC-32 from already-decoded bytes.
        static func parseBinary32FromDecoded(_ decoded: Data) -> ZHeader? {
            guard decoded.count >= 9 else { return nil } // 5 header + 4 CRC

            let headerBytes = Data(decoded[0..<5])
            let expectedCRC = TransferCRC.crc32(headerBytes)
            let receivedCRC = UInt32(decoded[5]) | (UInt32(decoded[6]) << 8) |
                              (UInt32(decoded[7]) << 16) | (UInt32(decoded[8]) << 24)

            guard expectedCRC == receivedCRC else { return nil }

            guard let frameType = ZFrameType(rawValue: decoded[0]) else { return nil }
            return ZHeader(type: frameType, p0: decoded[1], p1: decoded[2], p2: decoded[3], p3: decoded[4])
        }

        // Hex encoding helpers
        private static let hexChars: [UInt8] = Array("0123456789abcdef".utf8)

        private func hexChar(_ nibble: UInt8) -> [UInt8] {
            [ZHeader.hexChars[Int(nibble & 0x0F)]]
        }

        private static func unhexChar(_ c: UInt8) -> UInt8? {
            switch c {
            case 0x30...0x39: return c - 0x30 // '0'-'9'
            case 0x41...0x46: return c - 0x41 + 10 // 'A'-'F'
            case 0x61...0x66: return c - 0x61 + 10 // 'a'-'f'
            default: return nil
            }
        }
    }

    // MARK: - Header Parsing from Stream

    /// Read and parse a ZMODEM header from the receive buffer.
    /// Looks for ZPAD [ZPAD] ZDLE <format> <header data>.
    private func readHeader(timeout: TimeInterval) async -> ZHeader? {
        let deadline = Date().addingTimeInterval(timeout)

        while Date() < deadline {
            if Task.isCancelled { return nil }

            guard let byte = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                return nil
            }

            // Look for ZPAD
            if byte != Self.ZPAD { continue }

            // May have second ZPAD
            guard let next = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                return nil
            }

            var formatByte: UInt8
            if next == Self.ZPAD {
                // Two ZPADs — next should be ZDLE
                guard let zdle = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)),
                      zdle == Self.ZDLE else {
                    continue
                }
                guard let fmt = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                    continue
                }
                formatByte = fmt
            } else if next == Self.ZDLE {
                guard let fmt = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                    continue
                }
                formatByte = fmt
            } else {
                continue
            }

            switch formatByte {
            case Self.ZHEX:
                // Read 14 hex chars + CR LF
                guard let hexData = await waitForBytes(count: 16, timeout: 5) else { continue }
                if let header = ZHeader.parseHex(hexData) {
                    // Consume optional XON after hex header
                    bufferLock.withLock {
                        if receivedBuffer.first == Self.XON {
                            receivedBuffer.removeFirst()
                        }
                    }
                    return header
                }

            case Self.ZBIN:
                // Read ZDLE-encoded header byte-by-byte: 5 header + 2 CRC = 7 decoded bytes
                if let decoded = await readZDLEBytes(count: 7, timeout: 5) {
                    if let header = ZHeader.parseBinary16FromDecoded(decoded) {
                        return header
                    }
                }

            case Self.ZBIN32:
                // Read ZDLE-encoded header byte-by-byte: 5 header + 4 CRC = 9 decoded bytes
                if let decoded = await readZDLEBytes(count: 9, timeout: 5) {
                    if let header = ZHeader.parseBinary32FromDecoded(decoded) {
                        return header
                    }
                }

            default:
                continue
            }
        }
        return nil
    }

    /// Read a specific number of ZDLE-decoded bytes from the stream, byte-by-byte.
    private func readZDLEBytes(count: Int, timeout: TimeInterval) async -> Data? {
        let deadline = Date().addingTimeInterval(timeout)
        var decoded = Data()

        while decoded.count < count {
            if Task.isCancelled { return nil }
            guard let byte = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                return nil
            }
            if byte == Self.ZDLE {
                guard let next = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                    return nil
                }
                decoded.append(next ^ 0x40)
            } else {
                decoded.append(byte)
            }
        }

        return decoded
    }

    // MARK: - Data Subpacket Handling

    /// Build a ZMODEM data subpacket: ZDLE-encoded data + ZDLE + terminator + CRC-32.
    private func buildSubpacket(data: Data, terminator: UInt8) -> Data {
        // CRC covers: raw data + terminator byte
        var crcInput = data
        crcInput.append(terminator)
        let crc = TransferCRC.crc32(crcInput)

        var result = Self.zdleEncode(data)
        result.append(Self.ZDLE)
        result.append(terminator)

        // CRC-32, little-endian, ZDLE-encoded
        let crcBytes = Data([
            UInt8(crc & 0xFF),
            UInt8((crc >> 8) & 0xFF),
            UInt8((crc >> 16) & 0xFF),
            UInt8((crc >> 24) & 0xFF)
        ])
        result.append(Self.zdleEncode(crcBytes))
        return result
    }

    /// Read a data subpacket from the stream.
    /// Returns (decoded data, terminator type) or nil on error.
    private func readSubpacket(timeout: TimeInterval) async -> (data: Data, terminator: UInt8)? {
        let deadline = Date().addingTimeInterval(timeout)
        var decoded = Data()

        while Date() < deadline {
            if Task.isCancelled { return nil }

            guard let byte = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                return nil
            }

            if byte == Self.ZDLE {
                guard let next = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                    return nil
                }

                // Check for subpacket terminators
                if next == Self.ZCRCW || next == Self.ZCRCE || next == Self.ZCRCG || next == Self.ZCRCQ {
                    // Read CRC-32 (4 bytes, ZDLE-encoded, so up to 8 bytes)
                    var crcDecoded = Data()
                    while crcDecoded.count < 4 {
                        guard let cb = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                            return nil
                        }
                        if cb == Self.ZDLE {
                            guard let cb2 = await waitForByte(timeout: max(0.1, deadline.timeIntervalSinceNow)) else {
                                return nil
                            }
                            crcDecoded.append(cb2 ^ 0x40)
                        } else {
                            crcDecoded.append(cb)
                        }
                    }

                    // Validate CRC-32
                    var crcInput = decoded
                    crcInput.append(next) // terminator is part of CRC
                    let expectedCRC = TransferCRC.crc32(crcInput)
                    let receivedCRC = UInt32(crcDecoded[0]) |
                                      (UInt32(crcDecoded[1]) << 8) |
                                      (UInt32(crcDecoded[2]) << 16) |
                                      (UInt32(crcDecoded[3]) << 24)

                    guard expectedCRC == receivedCRC else {
                        return nil // CRC error
                    }

                    return (decoded, next)
                }

                // Regular ZDLE-escaped byte
                decoded.append(next ^ 0x40)
            } else {
                decoded.append(byte)
            }
        }
        return nil
    }

    // MARK: - File Metadata

    /// Build ZMODEM file metadata subpacket: "filename\0size moddate ...\0"
    static func buildFileInfo(fileName: String, fileSize: Int) -> Data {
        var info = Data()
        info.append(contentsOf: fileName.utf8)
        info.append(0x00) // null separator
        info.append(contentsOf: "\(fileSize) 0 0 0".utf8) // size modtime mode serialno
        info.append(0x00) // null terminator
        return info
    }

    /// Parse ZMODEM file metadata subpacket.
    static func parseFileInfo(_ data: Data) -> (fileName: String, fileSize: Int)? {
        guard let firstNull = data.firstIndex(of: 0x00) else { return nil }

        let nameData = Data(data[data.startIndex..<firstNull])
        guard let fileName = String(data: nameData, encoding: .utf8), !fileName.isEmpty else {
            return nil
        }

        let afterNull = firstNull + 1
        guard afterNull < data.endIndex else { return (fileName, 0) }

        let remaining = Data(data[afterNull...])
        // File size is the first space-separated field
        let sizeStr = String(data: remaining.prefix(while: { $0 != 0x20 && $0 != 0x00 }),
                             encoding: .utf8)
        let fileSize = sizeStr.flatMap { Int($0) } ?? 0

        return (fileName, fileSize)
    }

    // MARK: - Send

    /// Send a file via ZMODEM protocol.
    func sendFile(url: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .send
        self.state = .sending
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.bytesTransferred = 0

        transferTask = Task { @MainActor in
            do {
                #if os(macOS)
                _ = url.startAccessingSecurityScopedResource()
                defer { url.stopAccessingSecurityScopedResource() }
                #endif

                let fileData = try Data(contentsOf: url)
                let fileName = url.lastPathComponent
                self.currentFileName = fileName
                self.totalBytes = fileData.count

                // Step 1: Send "rz\r" + ZRQINIT
                try send(Data("rz\r".utf8))
                let zrqinit = ZHeader(type: .ZRQINIT)
                try send(zrqinit.toHex())

                // Step 2: Wait for ZRINIT
                guard let rinit = await self.readHeader(timeout: 60),
                      rinit.type == .ZRINIT else {
                    self.state = .failed("Timeout waiting for ZRINIT")
                    return
                }

                // Step 3: Send ZFILE + file info subpacket
                let zfile = ZHeader(type: .ZFILE)
                try send(zfile.toBinary32())
                let fileInfo = Self.buildFileInfo(fileName: fileName, fileSize: fileData.count)
                let fileInfoSubpacket = self.buildSubpacket(data: fileInfo, terminator: Self.ZCRCW)
                try send(fileInfoSubpacket)

                // Step 4: Wait for ZRPOS
                guard let rpos = await self.readHeader(timeout: 30),
                      rpos.type == .ZRPOS else {
                    if let skip = await self.readHeader(timeout: 1), skip.type == .ZSKIP {
                        self.state = .completed
                        return
                    }
                    self.state = .failed("Expected ZRPOS, transfer failed")
                    return
                }

                var offset = Int(rpos.position)
                self.bytesTransferred = offset

                // Step 5: Send ZDATA + streaming data subpackets
                let zdata = ZHeader(type: .ZDATA, position: UInt32(offset))
                try send(zdata.toBinary32())

                while offset < fileData.count {
                    if Task.isCancelled { self.state = .cancelled; return }

                    let chunkEnd = min(offset + Self.SUBPACKET_SIZE, fileData.count)
                    let chunk = Data(fileData[offset..<chunkEnd])
                    let isLast = chunkEnd >= fileData.count

                    // Use ZCRCE for last subpacket, ZCRCG for streaming
                    let terminator = isLast ? Self.ZCRCE : Self.ZCRCG
                    let subpacket = self.buildSubpacket(data: chunk, terminator: terminator)
                    try send(subpacket)

                    offset = chunkEnd
                    self.bytesTransferred = offset
                    if self.totalBytes > 0 {
                        self.progress = Double(offset) / Double(self.totalBytes)
                    }
                }

                // Step 6: Send ZEOF
                let zeof = ZHeader(type: .ZEOF, position: UInt32(fileData.count))
                try send(zeof.toBinary32())

                // Wait for ZRINIT (ready for next file)
                guard let rinit2 = await self.readHeader(timeout: 30),
                      rinit2.type == .ZRINIT else {
                    self.state = .failed("No ZRINIT after ZEOF")
                    return
                }

                // Step 7: Send ZFIN
                let zfin = ZHeader(type: .ZFIN)
                try send(zfin.toHex())

                // Wait for ZFIN response
                if let finResp = await self.readHeader(timeout: 10), finResp.type == .ZFIN {
                    try send(Data("OO".utf8))
                }

                self.state = .completed

            } catch {
                self.state = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Receive

    /// Receive a file via ZMODEM protocol.
    /// The destinationDir is the folder where the received file will be saved.
    func receiveFile(to destinationDir: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .receive
        self.state = .receiving
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.bytesTransferred = 0

        transferTask = Task { @MainActor in
            do {
                // Step 1: Wait for ZRQINIT (or rz\r prefix)
                guard let rqinit = await self.readHeader(timeout: 60),
                      rqinit.type == .ZRQINIT else {
                    self.state = .failed("Timeout waiting for ZRQINIT")
                    return
                }

                // Step 2: Send ZRINIT (advertise CRC-32, window size)
                let zrinit = ZHeader(type: .ZRINIT, p0: 0, p1: 0, p2: 0, p3: 0x23)
                // p3: CANFDX(0x01) | CANOVIO(0x02) | CANFC32(0x20) = 0x23
                try send(zrinit.toHex())

                // Step 3: Wait for ZFILE
                guard let zfile = await self.readHeader(timeout: 30),
                      zfile.type == .ZFILE else {
                    if let fin = await self.readHeader(timeout: 1), fin.type == .ZFIN {
                        try send(ZHeader(type: .ZFIN).toHex())
                        self.state = .completed
                        return
                    }
                    self.state = .failed("Expected ZFILE header")
                    return
                }

                // Read file info subpacket
                guard let fileInfoResult = await self.readSubpacket(timeout: 10) else {
                    self.state = .failed("Failed to read file info subpacket")
                    return
                }

                guard let metadata = Self.parseFileInfo(fileInfoResult.data) else {
                    self.state = .failed("Failed to parse file metadata")
                    return
                }

                self.currentFileName = metadata.fileName
                self.totalBytes = metadata.fileSize

                // Step 4: Send ZRPOS(0) to request file from beginning
                let zrpos = ZHeader(type: .ZRPOS, position: 0)
                try send(zrpos.toHex())

                // Step 5: Wait for ZDATA
                guard let zdata = await self.readHeader(timeout: 30),
                      zdata.type == .ZDATA else {
                    self.state = .failed("Expected ZDATA header")
                    return
                }

                // Step 6: Receive streaming data subpackets
                var fileData = Data()
                var receivingData = true

                while receivingData {
                    if Task.isCancelled { self.state = .cancelled; return }

                    guard let subpacket = await self.readSubpacket(timeout: 30) else {
                        self.state = .failed("Error reading data subpacket")
                        return
                    }

                    fileData.append(subpacket.data)
                    self.bytesTransferred = fileData.count
                    if self.totalBytes > 0 {
                        self.progress = min(1.0, Double(fileData.count) / Double(self.totalBytes))
                    }

                    switch subpacket.terminator {
                    case Self.ZCRCG:
                        continue // streaming, keep reading
                    case Self.ZCRCQ:
                        // Send ZACK with current position
                        let zack = ZHeader(type: .ZACK, position: UInt32(fileData.count))
                        try send(zack.toHex())
                    case Self.ZCRCE, Self.ZCRCW:
                        receivingData = false // end of data
                    default:
                        receivingData = false
                    }
                }

                // Step 7: Wait for ZEOF
                guard let zeof = await self.readHeader(timeout: 10),
                      zeof.type == .ZEOF else {
                    self.state = .failed("Expected ZEOF header")
                    return
                }

                // Send ZRINIT (ready for next file)
                try send(zrinit.toHex())

                // Step 8: Wait for ZFIN
                if let fin = await self.readHeader(timeout: 10), fin.type == .ZFIN {
                    try send(ZHeader(type: .ZFIN).toHex())
                }

                // Truncate to declared file size if needed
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

    /// Receive a file via ZMODEM, writing to a specific file URL (for testing).
    func receiveFile(toFile fileURL: URL, send: @escaping (Data) throws -> Void) {
        guard case .idle = state else { return }

        self.sendFunction = send
        self.direction = .receive
        self.state = .receiving
        self.receivedBuffer.removeAll()
        self.progress = 0
        self.bytesTransferred = 0

        transferTask = Task { @MainActor in
            do {
                guard let rqinit = await self.readHeader(timeout: 60),
                      rqinit.type == .ZRQINIT else {
                    self.state = .failed("Timeout waiting for ZRQINIT")
                    return
                }

                let zrinit = ZHeader(type: .ZRINIT, p0: 0, p1: 0, p2: 0, p3: 0x23)
                try send(zrinit.toHex())

                guard let zfile = await self.readHeader(timeout: 30),
                      zfile.type == .ZFILE else {
                    if let fin = await self.readHeader(timeout: 1), fin.type == .ZFIN {
                        try send(ZHeader(type: .ZFIN).toHex())
                        self.state = .completed
                        return
                    }
                    self.state = .failed("Expected ZFILE header")
                    return
                }

                guard let fileInfoResult = await self.readSubpacket(timeout: 10) else {
                    self.state = .failed("Failed to read file info subpacket")
                    return
                }

                guard let metadata = Self.parseFileInfo(fileInfoResult.data) else {
                    self.state = .failed("Failed to parse file metadata")
                    return
                }

                self.currentFileName = metadata.fileName
                self.totalBytes = metadata.fileSize

                let zrpos = ZHeader(type: .ZRPOS, position: 0)
                try send(zrpos.toHex())

                guard let zdata = await self.readHeader(timeout: 30),
                      zdata.type == .ZDATA else {
                    self.state = .failed("Expected ZDATA header")
                    return
                }

                var fileData = Data()
                var receivingData = true

                while receivingData {
                    if Task.isCancelled { self.state = .cancelled; return }

                    guard let subpacket = await self.readSubpacket(timeout: 30) else {
                        self.state = .failed("Error reading data subpacket")
                        return
                    }

                    fileData.append(subpacket.data)
                    self.bytesTransferred = fileData.count
                    if self.totalBytes > 0 {
                        self.progress = min(1.0, Double(fileData.count) / Double(self.totalBytes))
                    }

                    switch subpacket.terminator {
                    case Self.ZCRCG:
                        continue
                    case Self.ZCRCQ:
                        let zack = ZHeader(type: .ZACK, position: UInt32(fileData.count))
                        try send(zack.toHex())
                    case Self.ZCRCE, Self.ZCRCW:
                        receivingData = false
                    default:
                        receivingData = false
                    }
                }

                guard let zeof = await self.readHeader(timeout: 10),
                      zeof.type == .ZEOF else {
                    self.state = .failed("Expected ZEOF header")
                    return
                }

                try send(zrinit.toHex())

                if let fin = await self.readHeader(timeout: 10), fin.type == .ZFIN {
                    try send(ZHeader(type: .ZFIN).toHex())
                }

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
        // Send 5 CANs (standard ZMODEM abort)
        let canSeq = Data(repeating: Self.ZDLE, count: 5) + Data(repeating: 0x08, count: 5)
        try? sendFunction?(canSeq)
    }

    func reset() {
        transferTask?.cancel()
        state = .idle
        progress = 0
        bytesTransferred = 0
        totalBytes = 0
        currentFileName = ""
        receivedBuffer.removeAll()
        pendingContinuation = nil
    }
}
