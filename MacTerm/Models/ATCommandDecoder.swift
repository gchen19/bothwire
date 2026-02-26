import Foundation

/// Line-buffered AT command decoder.
///
/// Classifies:
/// - Commands (TX lines starting with "AT") → cyan
/// - "OK" responses → green
/// - "ERROR", "+CME ERROR", "+CMS ERROR" → red
/// - URCs (unsolicited result codes starting with "+") → yellow
/// - Other responses → gray
class ATCommandDecoder: ProtocolDecoderType {
    let name = "AT Commands"
    let decoderID = "at-commands"
    let supportsANSIInjection = true

    private var rxBuffer = Data()
    private var txBuffer = Data()

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        let lines = bufferAndSplitLines(data, direction: direction)
        return lines.compactMap { classifyLine($0, direction: direction) }
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        let lines = splitBufferedLines(data, direction: direction)
        if lines.isEmpty { return nil }

        var result = Data()
        for line in lines {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty { continue }

            let color = classifyColor(trimmed, direction: direction)
            let colored = "\(color.sgrCode)\(line)\(ANSIHighlight.reset)"
            if let coloredData = colored.data(using: .utf8) {
                result.append(coloredData)
            }
        }
        return result.isEmpty ? nil : result
    }

    func reset() {
        rxBuffer = Data()
        txBuffer = Data()
    }

    // MARK: - Private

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

        // Note: Swift treats \r\n as a single Character (grapheme cluster),
        // so we must use .isNewline instead of comparing to "\r" or "\n".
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

    /// Split lines for colorize — similar to bufferAndSplitLines but preserves line endings.
    private func splitBufferedLines(_ data: Data, direction: DataDirection) -> [String] {
        guard let text = String(data: data, encoding: .utf8) else { return [] }

        var lines: [String] = []
        var current = ""

        for char in text {
            current.append(char)
            if char.isNewline {
                lines.append(current)
                current = ""
            }
        }

        // Don't emit incomplete lines for colorize — they'll come in next chunk
        // But we still return them so the caller can decide
        if !current.isEmpty {
            lines.append(current)
        }

        return lines
    }

    private func classifyLine(_ line: String, direction: DataDirection) -> DecodedMessage? {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let color = classifyColor(trimmed, direction: direction)
        let summary: String

        if direction == .tx && trimmed.uppercased().hasPrefix("AT") {
            summary = "Command: \(trimmed)"
        } else if trimmed == "OK" {
            summary = "OK"
        } else if trimmed.hasPrefix("ERROR") || trimmed.hasPrefix("+CME ERROR") || trimmed.hasPrefix("+CMS ERROR") {
            summary = "Error: \(trimmed)"
        } else if trimmed.hasPrefix("+") {
            // URC or information response
            let parts = trimmed.split(separator: ":", maxSplits: 1)
            if parts.count == 2 {
                summary = "URC: \(parts[0].trimmingCharacters(in: .whitespaces))"
            } else {
                summary = "Response: \(trimmed)"
            }
        } else {
            summary = trimmed
        }

        var fields: [DecodedField] = []

        // Parse +CMD: value1,value2 into fields
        if trimmed.hasPrefix("+") {
            let parts = trimmed.split(separator: ":", maxSplits: 1)
            if parts.count == 2 {
                let cmd = String(parts[0])
                let values = parts[1].trimmingCharacters(in: .whitespaces)
                fields.append(DecodedField(name: "Command", value: cmd, color: .cyan))
                let valueList = values.split(separator: ",")
                for (i, val) in valueList.enumerated() {
                    fields.append(DecodedField(
                        name: "Param \(i + 1)",
                        value: val.trimmingCharacters(in: .whitespaces),
                        color: nil
                    ))
                }
            }
        }

        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields,
            rawBytes: trimmed.data(using: .utf8) ?? Data()
        )
    }

    private func classifyColor(_ line: String, direction: DataDirection) -> ANSIHighlight {
        let upper = line.uppercased()
        if direction == .tx && upper.hasPrefix("AT") {
            return .cyan
        }
        if line == "OK" {
            return .green
        }
        if line.hasPrefix("ERROR") || line.hasPrefix("+CME ERROR") || line.hasPrefix("+CMS ERROR") {
            return .red
        }
        if line.hasPrefix("+") {
            return .yellow
        }
        return .gray
    }
}
