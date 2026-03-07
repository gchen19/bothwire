import Foundation

/// Passive Modbus ASCII decoder using line-based framing.
///
/// ASCII frames start with `:` and end with `\r\n`. The hex-encoded content
/// between them is decoded into bytes: [Unit ID (1)] [FC (1)] [Data (N)] [LRC (1)].
///
/// Color scheme:
/// - Valid request → cyan
/// - Valid response → green
/// - Exception response (FC | 0x80) → yellow
/// - LRC error → red
class ModbusASCIIDecoder: ProtocolDecoderType {
    let name = "Modbus ASCII"
    let decoderID = "modbus-ascii"
    let supportsANSIInjection = true

    private var rxBuffer = Data()
    private var txBuffer = Data()

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        let lines = bufferAndSplitLines(data, direction: direction)
        return lines.compactMap { processLine($0, direction: direction) }
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        guard text.contains(":") else { return nil }

        var result = ""
        var remaining = text

        while let colonIdx = remaining.firstIndex(of: ":") {
            // Pass through text before the colon
            let prefix = String(remaining[remaining.startIndex..<colonIdx])
            result += prefix

            remaining = String(remaining[colonIdx...])

            // Look for end of frame (newline)
            if let nlIdx = remaining.firstIndex(where: { $0.isNewline }) {
                let frame = String(remaining[remaining.startIndex..<nlIdx])
                let trimmed = frame.trimmingCharacters(in: .whitespacesAndNewlines)

                // Only colorize valid Modbus ASCII frames (: followed by hex)
                if trimmed.hasPrefix(":") && trimmed.count >= 3 {
                    let hexStr = String(trimmed.dropFirst())
                    if let bytes = hexDecode(hexStr), bytes.count >= 2 {
                        let lrcValid = validateLRC(bytes)
                        let functionCode = bytes[1]
                        let color: ANSIHighlight
                        if !lrcValid {
                            color = .red
                        } else if functionCode & 0x80 != 0 {
                            color = .yellow
                        } else {
                            let pduData = bytes.count > 2 ? Array(bytes[2..<(bytes.count - 1)]) : []
                            let isResp = ModbusPDU.isLikelyResponse(functionCode: functionCode, pduData: pduData)
                            color = isResp ? .green : .cyan
                        }
                        result += "\(color.sgrCode)\(frame)\(ANSIHighlight.reset)"
                    } else {
                        result += frame
                    }
                } else {
                    result += frame
                }

                let afterNL = remaining.index(after: nlIdx)
                // Include the newline character
                let nlChar = String(remaining[nlIdx..<afterNL])
                result += nlChar
                remaining = String(remaining[afterNL...])
            } else {
                // Incomplete frame
                result += remaining
                remaining = ""
            }
        }
        result += remaining

        guard let resultData = result.data(using: .utf8), resultData != data else { return nil }
        return resultData
    }

    func reset() {
        rxBuffer = Data()
        txBuffer = Data()
    }

    // MARK: - Line Buffering

    private func bufferAndSplitLines(_ data: Data, direction: DataDirection) -> [String] {
        switch direction {
        case .rx: rxBuffer.append(data)
        case .tx: txBuffer.append(data)
        }

        let buffer: Data
        switch direction {
        case .rx: buffer = rxBuffer
        case .tx: buffer = txBuffer
        }

        guard let text = String(data: buffer, encoding: .utf8) else { return [] }

        var lines: [String] = []
        var lastEnd = text.startIndex

        for i in text.indices {
            if text[i].isNewline {
                let line = String(text[lastEnd..<i])
                let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    lines.append(trimmed)
                }
                lastEnd = text.index(after: i)
            }
        }

        // Keep remainder in buffer
        let remainder = String(text[lastEnd...])
        switch direction {
        case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
        case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
        }

        return lines
    }

    // MARK: - Frame Processing

    private func processLine(_ line: String, direction: DataDirection) -> DecodedMessage? {
        guard line.hasPrefix(":") else { return nil }

        let hexStr = String(line.dropFirst())
        guard let bytes = hexDecode(hexStr), bytes.count >= 2 else { return nil }

        let lrcValid = validateLRC(bytes)
        let unitID = bytes[0]
        let functionCode = bytes[1]

        // PDU data is between FC and LRC
        let pduData = bytes.count > 2 ? Array(bytes[2..<(bytes.count - 1)]) : []
        let isResponse = ModbusPDU.isLikelyResponse(functionCode: functionCode, pduData: pduData)

        // Color selection
        let color: ANSIHighlight
        if !lrcValid {
            color = .red
        } else if functionCode & 0x80 != 0 {
            color = .yellow
        } else if isResponse {
            color = .green
        } else {
            color = .cyan
        }

        let fcName = ModbusPDU.functionCodeName(functionCode)
        let lrcStr = lrcValid ? "" : " [LRC ERROR]"
        let dirStr = isResponse ? "Response" : "Request"
        let summary = "[\(unitID)] \(fcName) \(dirStr)\(lrcStr)"

        var fields = ModbusPDU.parsePDUFields(unitID: unitID, functionCode: functionCode, pduData: pduData, isResponse: isResponse)

        // LRC field
        let receivedLRC = bytes.last!
        let computedLRC = ModbusPDU.lrc(Array(bytes[0..<(bytes.count - 1)]))
        fields.append(DecodedField(
            name: "LRC",
            value: String(format: "0x%02X (%@)", receivedLRC, lrcValid ? "Valid" : "INVALID — expected 0x\(String(format: "%02X", computedLRC))"),
            color: lrcValid ? .green : .red
        ))

        // Raw frame
        fields.append(DecodedField(
            name: "Frame",
            value: line,
            color: .gray
        ))

        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields,
            rawBytes: line.data(using: .utf8) ?? Data()
        )
    }

    // MARK: - Helpers

    /// Decode a hex-ASCII string (e.g., "0103006B0003") into bytes.
    private func hexDecode(_ hex: String) -> [UInt8]? {
        guard hex.count >= 2 && hex.count % 2 == 0 else { return nil }
        var bytes: [UInt8] = []
        var index = hex.startIndex
        while index < hex.endIndex {
            let nextIndex = hex.index(index, offsetBy: 2)
            guard let byte = UInt8(hex[index..<nextIndex], radix: 16) else { return nil }
            bytes.append(byte)
            index = nextIndex
        }
        return bytes
    }

    /// Validate LRC: last byte should equal computed LRC of all preceding bytes.
    private func validateLRC(_ bytes: [UInt8]) -> Bool {
        guard bytes.count >= 2 else { return false }
        let dataBytes = Array(bytes[0..<(bytes.count - 1)])
        let receivedLRC = bytes.last!
        let computedLRC = ModbusPDU.lrc(dataBytes)
        return receivedLRC == computedLRC
    }
}
