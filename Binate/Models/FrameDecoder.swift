import Foundation

// MARK: - Frame Format Configuration

/// Describes a binary frame format with start bytes, length field, and checksum.
struct FrameFormat: Identifiable, Codable, Hashable {
    var id = UUID()
    var name: String
    var startBytes: [UInt8]
    var lengthFieldOffset: Int       // byte offset of the length field from start of frame
    var lengthFieldSize: Int         // 1 or 2 bytes
    var lengthIncludesHeader: Bool   // whether length value includes the header bytes
    var bigEndian: Bool              // endianness of the length field
    var checksumType: ChecksumType

    enum ChecksumType: String, Codable, CaseIterable, Hashable {
        case none
        case xor
        case sum8
    }

    /// Default format: 2-byte start (0xAA 0x55), 1-byte length at offset 2, XOR checksum.
    static let defaultFormat = FrameFormat(
        name: "Default",
        startBytes: [0xAA, 0x55],
        lengthFieldOffset: 2,
        lengthFieldSize: 1,
        lengthIncludesHeader: false,
        bigEndian: true,
        checksumType: .xor
    )
}

// MARK: - Frame Decoder

/// Configurable binary frame decoder.
///
/// Detects frames by start bytes, reads length from a configurable offset,
/// validates optional checksum, and produces structured decoded messages.
class FrameDecoder: ProtocolDecoderType {
    let name: String
    let decoderID: String
    let supportsANSIInjection = false

    let format: FrameFormat
    private var buffer = Data()

    init(format: FrameFormat = .defaultFormat) {
        self.format = format
        self.name = "Frame: \(format.name)"
        self.decoderID = "frame-\(format.id.uuidString)"
    }

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        buffer.append(data)
        var messages: [DecodedMessage] = []

        while let frame = extractFrame() {
            messages.append(parseFrame(frame, direction: direction))
        }

        // Prevent unbounded buffer growth — discard old data if no start bytes found
        if buffer.count > 4096 {
            if let startIdx = findStartBytes(in: buffer) {
                buffer = Data(buffer[startIdx...])
            } else {
                buffer = Data()
            }
        }

        return messages
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        // Binary frames don't get ANSI injection
        return nil
    }

    func reset() {
        buffer = Data()
    }

    // MARK: - Frame Extraction

    private func extractFrame() -> Data? {
        guard let startIdx = findStartBytes(in: buffer) else { return nil }

        // Discard garbage before the start bytes
        if startIdx > 0 {
            buffer = Data(buffer[startIdx...])
        }

        let headerSize = format.startBytes.count
        let lengthEnd = format.lengthFieldOffset + format.lengthFieldSize

        // Need at least up to end of length field
        guard buffer.count >= lengthEnd else { return nil }

        // Read length
        let lengthBytes = buffer[format.lengthFieldOffset..<lengthEnd]
        let payloadLength: Int
        if format.lengthFieldSize == 1 {
            payloadLength = Int(lengthBytes[format.lengthFieldOffset])
        } else {
            let b0 = Int(lengthBytes[format.lengthFieldOffset])
            let b1 = Int(lengthBytes[format.lengthFieldOffset + 1])
            payloadLength = format.bigEndian ? (b0 << 8 | b1) : (b1 << 8 | b0)
        }

        // Calculate total frame size
        let totalLength: Int
        if format.lengthIncludesHeader {
            totalLength = payloadLength + (format.checksumType != .none ? 1 : 0)
        } else {
            totalLength = lengthEnd + payloadLength + (format.checksumType != .none ? 1 : 0)
        }

        guard totalLength > 0 && totalLength < 65536 else {
            // Invalid length — skip past start bytes
            buffer = Data(buffer[headerSize...])
            return nil
        }

        guard buffer.count >= totalLength else { return nil }

        let frame = Data(buffer[0..<totalLength])
        buffer = Data(buffer[totalLength...])

        // Validate checksum if configured
        if format.checksumType != .none {
            let checksumByte = frame[frame.count - 1]
            let dataToCheck = frame[0..<(frame.count - 1)]
            let computed = computeChecksum(dataToCheck, type: format.checksumType)
            if computed != checksumByte {
                // Bad checksum — return as error frame
                return frame
            }
        }

        return frame
    }

    private func findStartBytes(in data: Data) -> Int? {
        guard !format.startBytes.isEmpty else { return 0 }
        let pattern = format.startBytes
        guard data.count >= pattern.count else { return nil }

        for i in 0...(data.count - pattern.count) {
            var match = true
            for j in 0..<pattern.count {
                if data[i + j] != pattern[j] {
                    match = false
                    break
                }
            }
            if match { return i }
        }
        return nil
    }

    private func parseFrame(_ frame: Data, direction: DataDirection) -> DecodedMessage {
        let headerSize = format.startBytes.count
        let lengthEnd = format.lengthFieldOffset + format.lengthFieldSize

        // Validate checksum
        var checksumValid = true
        if format.checksumType != .none {
            let checksumByte = frame[frame.count - 1]
            let dataToCheck = frame[0..<(frame.count - 1)]
            let computed = computeChecksum(dataToCheck, type: format.checksumType)
            checksumValid = (computed == checksumByte)
        }

        let color: ANSIHighlight = checksumValid ? .cyan : .red
        let checkStr = checksumValid ? "" : " [BAD CHECKSUM]"
        let summary = "\(format.name) [\(frame.count) bytes]\(checkStr)"

        var fields: [DecodedField] = []
        fields.append(DecodedField(
            name: "Start",
            value: format.startBytes.map { String(format: "0x%02X", $0) }.joined(separator: " "),
            color: .cyan
        ))

        if lengthEnd <= frame.count {
            let lengthBytes = frame[format.lengthFieldOffset..<lengthEnd]
            fields.append(DecodedField(
                name: "Length",
                value: lengthBytes.map { String(format: "0x%02X", $0) }.joined(separator: " "),
                color: .yellow
            ))
        }

        // Payload
        let payloadStart = lengthEnd
        let payloadEnd = format.checksumType != .none ? frame.count - 1 : frame.count
        if payloadStart < payloadEnd {
            let payload = frame[payloadStart..<payloadEnd]
            fields.append(DecodedField(
                name: "Payload",
                value: payload.map { String(format: "%02X", $0) }.joined(separator: " "),
                color: nil
            ))
            fields.append(DecodedField(
                name: "Payload Size",
                value: "\(payload.count) bytes",
                color: nil
            ))
        }

        if format.checksumType != .none && frame.count > 0 {
            fields.append(DecodedField(
                name: "Checksum",
                value: String(format: "0x%02X (%@)", frame[frame.count - 1],
                              checksumValid ? "Valid" : "INVALID"),
                color: checksumValid ? .green : .red
            ))
        }

        // Hex dump
        fields.append(DecodedField(
            name: "Raw",
            value: frame.map { String(format: "%02X", $0) }.joined(separator: " "),
            color: .gray
        ))

        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields,
            rawBytes: frame
        )
    }

    // MARK: - Checksum

    func computeChecksum(_ data: Data, type: FrameFormat.ChecksumType) -> UInt8 {
        switch type {
        case .none: return 0
        case .xor:
            var result: UInt8 = 0
            for byte in data { result ^= byte }
            return result
        case .sum8:
            var result: UInt8 = 0
            for byte in data { result &+= byte }
            return result
        }
    }
}
