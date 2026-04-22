import Foundation

/// NMEA 0183 decoder. Detects `$...*XX\r\n` sentences, validates XOR checksum,
/// parses fields by sentence type (GPGGA, GPRMC, etc.).
class NMEADecoder: ProtocolDecoderType {
    let name = "NMEA 0183"
    let decoderID = "nmea-0183"
    let supportsANSIInjection = true

    private var rxBuffer = Data()
    private var txBuffer = Data()

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        let sentences = bufferAndSplitSentences(data, direction: direction)
        return sentences.compactMap { parseSentence($0, direction: direction) }
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        // Only colorize if it looks like NMEA data
        guard text.contains("$") else { return nil }

        var result = ""
        var remaining = text

        while let dollarIdx = remaining.firstIndex(of: "$") {
            // Pass through any non-NMEA text before the $
            let prefix = String(remaining[remaining.startIndex..<dollarIdx])
            result += prefix

            remaining = String(remaining[dollarIdx...])

            // Look for the end of the sentence (newline character)
            if let nlIdx = remaining.firstIndex(where: { $0.isNewline }) {
                let sentence = String(remaining[remaining.startIndex..<nlIdx])
                let trimmed = sentence.trimmingCharacters(in: .whitespacesAndNewlines)

                if validateChecksum(trimmed) {
                    result += "\(ANSIHighlight.cyan.sgrCode)\(sentence)\(ANSIHighlight.reset)"
                } else {
                    result += "\(ANSIHighlight.red.sgrCode)\(sentence)\(ANSIHighlight.reset)"
                }
                let afterNL = remaining.index(after: nlIdx)
                remaining = String(remaining[afterNL...])
            } else {
                // Incomplete sentence, pass through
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

    // MARK: - Sentence Parsing

    private func bufferAndSplitSentences(_ data: Data, direction: DataDirection) -> [String] {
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

        var sentences: [String] = []
        var searchStart = text.startIndex

        while searchStart < text.endIndex {
            guard let dollarIdx = text[searchStart...].firstIndex(of: "$") else { break }

            // Find end of sentence (\r\n or \n)
            // Note: Swift treats \r\n as a single Character (grapheme cluster),
            // so we must use .isNewline instead of comparing to "\r" or "\n".
            guard let crIdx = text[dollarIdx...].firstIndex(where: { $0.isNewline }) else {
                // Incomplete — keep from $ onward in buffer
                let remainder = String(text[dollarIdx...])
                switch direction {
                case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
                case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
                }
                return sentences
            }

            let endIdx = text.index(after: crIdx)

            let sentence = String(text[dollarIdx..<crIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
            if !sentence.isEmpty {
                sentences.append(sentence)
            }
            searchStart = endIdx
        }

        // Clear buffer — all data consumed
        switch direction {
        case .rx: rxBuffer = Data()
        case .tx: txBuffer = Data()
        }

        return sentences
    }

    private func parseSentence(_ sentence: String, direction: DataDirection) -> DecodedMessage? {
        guard sentence.hasPrefix("$") else { return nil }

        let checksumValid = validateChecksum(sentence)

        // Strip $ prefix and optional *XX checksum
        var body = String(sentence.dropFirst())
        if let starIdx = body.lastIndex(of: "*") {
            body = String(body[body.startIndex..<starIdx])
        }

        let parts = body.split(separator: ",", omittingEmptySubsequences: false).map(String.init)
        guard let sentenceType = parts.first, !sentenceType.isEmpty else { return nil }

        let color: ANSIHighlight = checksumValid ? .cyan : .red
        let checkStr = checksumValid ? "" : " [BAD CHECKSUM]"
        let summary = "\(sentenceType)\(checkStr)"

        var fields: [DecodedField] = []
        fields.append(DecodedField(name: "Sentence", value: sentenceType, color: .cyan))
        fields.append(DecodedField(name: "Checksum", value: checksumValid ? "Valid" : "INVALID", color: checksumValid ? .green : .red))

        // Parse known sentence types
        let fieldNames = fieldNamesForType(sentenceType)
        for i in 1..<parts.count {
            let fieldName = i - 1 < fieldNames.count ? fieldNames[i - 1] : "Field \(i)"
            fields.append(DecodedField(name: fieldName, value: parts[i], color: nil))
        }

        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields,
            rawBytes: sentence.data(using: .utf8) ?? Data()
        )
    }

    // MARK: - Checksum

    /// Validates NMEA XOR checksum: XOR of all bytes between $ and *.
    func validateChecksum(_ sentence: String) -> Bool {
        guard sentence.hasPrefix("$") else { return false }
        guard let starIdx = sentence.lastIndex(of: "*") else { return false }

        let bodyStart = sentence.index(after: sentence.startIndex)
        let body = sentence[bodyStart..<starIdx]
        let checksumStr = sentence[sentence.index(after: starIdx)...]

        guard checksumStr.count == 2,
              let expected = UInt8(String(checksumStr), radix: 16) else { return false }

        var computed: UInt8 = 0
        for byte in body.utf8 {
            computed ^= byte
        }

        return computed == expected
    }

    // MARK: - Field Names

    private func fieldNamesForType(_ type: String) -> [String] {
        switch type {
        case "GPGGA", "GNGGA":
            return ["Time", "Latitude", "N/S", "Longitude", "E/W",
                    "Fix Quality", "Satellites", "HDOP", "Altitude", "Alt Unit",
                    "Geoid Sep", "Geoid Unit", "DGPS Age", "DGPS Station"]
        case "GPRMC", "GNRMC":
            return ["Time", "Status", "Latitude", "N/S", "Longitude", "E/W",
                    "Speed (knots)", "Course", "Date", "Mag Variation", "Var Dir", "Mode"]
        case "GPGSV", "GNGSV":
            return ["Total Messages", "Message Num", "Satellites in View",
                    "PRN 1", "Elev 1", "Azim 1", "SNR 1",
                    "PRN 2", "Elev 2", "Azim 2", "SNR 2",
                    "PRN 3", "Elev 3", "Azim 3", "SNR 3",
                    "PRN 4", "Elev 4", "Azim 4", "SNR 4"]
        case "GPGSA", "GNGSA":
            return ["Mode", "Fix Type", "PRN 1", "PRN 2", "PRN 3", "PRN 4",
                    "PRN 5", "PRN 6", "PRN 7", "PRN 8", "PRN 9", "PRN 10",
                    "PRN 11", "PRN 12", "PDOP", "HDOP", "VDOP"]
        case "GPVTG", "GNVTG":
            return ["Course True", "T", "Course Mag", "M",
                    "Speed Knots", "N", "Speed Km/h", "K", "Mode"]
        default:
            return []
        }
    }
}
