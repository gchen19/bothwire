import Foundation

/// Passive Modbus RTU decoder using timer-based framing.
///
/// RTU frames have no explicit start marker — framing relies on silence gaps
/// (3.5 character times). Since we receive data in chunks from the serial layer,
/// we buffer bytes and use a short timer (default 5ms) to detect frame boundaries.
///
/// Frame structure: [Slave Address (1)] [Function Code (1)] [Data (N)] [CRC16 (2)]
///
/// Color scheme:
/// - Valid request → cyan
/// - Valid response → green
/// - Exception response (FC | 0x80) → yellow
/// - CRC error → red
class ModbusRTUDecoder: ProtocolDecoderType {
    let name = "Modbus RTU"
    let decoderID = "modbus-rtu"
    let supportsANSIInjection = false

    private var buffer = Data()
    private var pendingDirection: DataDirection = .rx
    private var pendingMessages: [DecodedMessage] = []
    private var frameTimer: DispatchWorkItem?
    private let framingDelay: TimeInterval

    init(framingDelay: TimeInterval = 0.005) {
        self.framingDelay = framingDelay
    }

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        // Cancel any pending timer
        frameTimer?.cancel()

        // If direction changes, flush current buffer as a frame
        if !buffer.isEmpty && direction != pendingDirection {
            let flushed = processFrame(Array(buffer), direction: pendingDirection)
            pendingMessages.append(contentsOf: flushed)
            buffer = Data()
        }

        buffer.append(data)
        pendingDirection = direction

        // Set a timer to process the frame after the framing delay
        let workItem = DispatchWorkItem { [weak self] in
            guard let self = self else { return }
            let frame = Array(self.buffer)
            self.buffer = Data()
            let messages = self.processFrame(frame, direction: self.pendingDirection)
            self.pendingMessages.append(contentsOf: messages)
        }
        frameTimer = workItem
        DispatchQueue.main.asyncAfter(deadline: .now() + framingDelay, execute: workItem)

        // Return any messages accumulated from previous timer firings
        let result = pendingMessages
        pendingMessages = []
        return result
    }

    /// Synchronous decode for testing — processes data immediately without timer.
    func decodeImmediate(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        frameTimer?.cancel()

        if !buffer.isEmpty && direction != pendingDirection {
            let flushed = processFrame(Array(buffer), direction: pendingDirection)
            pendingMessages.append(contentsOf: flushed)
            buffer = Data()
        }

        let frame = Array(data)
        let messages = processFrame(frame, direction: direction)

        let result = pendingMessages + messages
        pendingMessages = []
        return result
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        // Binary protocol — ANSI injection doesn't apply
        return nil
    }

    func reset() {
        frameTimer?.cancel()
        buffer = Data()
        pendingMessages = []
    }

    // MARK: - Frame Processing

    private func processFrame(_ bytes: [UInt8], direction: DataDirection) -> [DecodedMessage] {
        guard bytes.count >= 4 else { return [] }  // Minimum: slave(1) + FC(1) + CRC(2)

        let slave = bytes[0]
        let functionCode = bytes[1]
        let crcReceived = UInt16(bytes[bytes.count - 2]) | (UInt16(bytes[bytes.count - 1]) << 8)
        let crcComputed = ModbusPDU.crc16(Array(bytes[0..<(bytes.count - 2)]))
        let crcValid = crcReceived == crcComputed

        let pduData = Array(bytes[2..<(bytes.count - 2)])
        let isResponse = ModbusPDU.isLikelyResponse(functionCode: functionCode, pduData: pduData)

        // Color selection
        let color: ANSIHighlight
        if !crcValid {
            color = .red
        } else if functionCode & 0x80 != 0 {
            color = .yellow
        } else if isResponse {
            color = .green
        } else {
            color = .cyan
        }

        let fcName = ModbusPDU.functionCodeName(functionCode)
        let crcStr = crcValid ? "" : " [CRC ERROR]"
        let dirStr = isResponse ? "Response" : "Request"
        let summary = "[\(slave)] \(fcName) \(dirStr)\(crcStr)"

        var fields = ModbusPDU.parsePDUFields(slave: slave, functionCode: functionCode, pduData: pduData, isResponse: isResponse)

        // CRC field
        fields.append(DecodedField(
            name: "CRC16",
            value: String(format: "0x%04X (%@)", crcReceived, crcValid ? "Valid" : "INVALID — expected 0x\(String(format: "%04X", crcComputed))"),
            color: crcValid ? .green : .red
        ))

        // Raw hex dump
        fields.append(DecodedField(
            name: "Raw",
            value: bytes.map { String(format: "%02X", $0) }.joined(separator: " "),
            color: .gray
        ))

        let message = DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields,
            rawBytes: Data(bytes)
        )

        return [message]
    }
}
