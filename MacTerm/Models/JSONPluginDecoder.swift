import Foundation

// MARK: - JSON Decoder Definition

/// A user-defined decoder loaded from a JSON file.
struct JSONDecoderDefinition: Identifiable, Codable {
    var id = UUID()
    var name: String
    var description: String?
    var rules: [DecoderRule]

    struct DecoderRule: Identifiable, Codable {
        var id = UUID()
        var label: String
        var pattern: String?        // regex pattern (text-based matching)
        var hexPattern: String?     // hex byte pattern, e.g., "AA 55 ?? 01"
        var color: String           // ANSIHighlight raw value
        var direction: String?      // "TX", "RX", or nil for both
    }
}

// MARK: - JSON Plugin Decoder

/// User-extensible decoder loaded from JSON definition files.
/// Supports regex patterns (for text data) and hex byte patterns (for binary data).
class JSONPluginDecoder: ProtocolDecoderType {
    let name: String
    let decoderID: String
    let supportsANSIInjection = true

    let definition: JSONDecoderDefinition
    private var compiledRules: [(rule: JSONDecoderDefinition.DecoderRule, regex: NSRegularExpression?)] = []
    private var rxBuffer = Data()
    private var txBuffer = Data()

    init(definition: JSONDecoderDefinition) {
        self.definition = definition
        self.name = definition.name
        self.decoderID = "json-\(definition.id.uuidString)"
        compileRules()
    }

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        let lines = bufferAndSplitLines(data, direction: direction)
        var messages: [DecodedMessage] = []

        for line in lines {
            for (rule, regex) in compiledRules {
                // Check direction filter
                if let ruleDir = rule.direction {
                    if ruleDir.uppercased() != direction.rawValue { continue }
                }

                if let regex = regex, let text = String(data: line.data(using: .utf8) ?? Data(), encoding: .utf8) {
                    let range = NSRange(text.startIndex..., in: text)
                    if regex.firstMatch(in: text, range: range) != nil {
                        let color = ANSIHighlight(rawValue: rule.color) ?? .gray
                        messages.append(DecodedMessage(
                            timestamp: Date(),
                            direction: direction,
                            decoderName: name,
                            summary: "\(rule.label): \(line)",
                            color: color,
                            fields: [
                                DecodedField(name: "Rule", value: rule.label, color: color),
                                DecodedField(name: "Pattern", value: rule.pattern ?? "", color: nil),
                                DecodedField(name: "Match", value: line, color: nil)
                            ],
                            rawBytes: line.data(using: .utf8) ?? Data()
                        ))
                        break  // First matching rule wins
                    }
                }

                // Hex pattern matching against raw bytes
                if let hexPattern = rule.hexPattern {
                    if let lineData = line.data(using: .utf8), matchesHexPattern(lineData, pattern: hexPattern) {
                        let color = ANSIHighlight(rawValue: rule.color) ?? .gray
                        messages.append(DecodedMessage(
                            timestamp: Date(),
                            direction: direction,
                            decoderName: name,
                            summary: "\(rule.label): \(line)",
                            color: color,
                            fields: [
                                DecodedField(name: "Rule", value: rule.label, color: color),
                                DecodedField(name: "Hex Pattern", value: hexPattern, color: nil)
                            ],
                            rawBytes: line.data(using: .utf8) ?? Data()
                        ))
                        break
                    }
                }
            }
        }

        return messages
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        guard let text = String(data: data, encoding: .utf8) else { return nil }

        var result = text
        var didColorize = false

        for (rule, regex) in compiledRules {
            // Check direction filter
            if let ruleDir = rule.direction {
                if ruleDir.uppercased() != direction.rawValue { continue }
            }

            guard let regex = regex else { continue }
            let color = ANSIHighlight(rawValue: rule.color) ?? .gray

            let range = NSRange(result.startIndex..., in: result)
            let matches = regex.matches(in: result, range: range)

            if matches.isEmpty { continue }

            // Replace matches from end to start to preserve indices
            var mutableResult = result
            for match in matches.reversed() {
                guard let matchRange = Range(match.range, in: mutableResult) else { continue }
                let matched = String(mutableResult[matchRange])
                let colored = "\(color.sgrCode)\(matched)\(ANSIHighlight.reset)"
                mutableResult.replaceSubrange(matchRange, with: colored)
                didColorize = true
            }
            result = mutableResult
        }

        guard didColorize else { return nil }
        return result.data(using: .utf8)
    }

    func reset() {
        rxBuffer = Data()
        txBuffer = Data()
    }

    // MARK: - Private

    private func compileRules() {
        compiledRules = definition.rules.map { rule in
            var regex: NSRegularExpression?
            if let pattern = rule.pattern {
                regex = try? NSRegularExpression(pattern: pattern, options: [])
            }
            return (rule: rule, regex: regex)
        }
    }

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
                let line = String(text[lastEnd..<i]).trimmingCharacters(in: .whitespacesAndNewlines)
                if !line.isEmpty {
                    lines.append(line)
                }
                lastEnd = text.index(after: i)
            }
        }

        let remainder = String(text[lastEnd...])
        switch direction {
        case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
        case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
        }

        return lines
    }

    /// Match a hex byte pattern like "AA 55 ?? 01" against data.
    /// ?? is a wildcard matching any byte.
    func matchesHexPattern(_ data: Data, pattern: String) -> Bool {
        let patternBytes = pattern.split(separator: " ")
        guard data.count >= patternBytes.count else { return false }

        // Sliding window search
        let patternCount = patternBytes.count
        guard data.count >= patternCount else { return false }

        for offset in 0...(data.count - patternCount) {
            var match = true
            for (i, token) in patternBytes.enumerated() {
                if token == "??" { continue }
                guard let expected = UInt8(String(token), radix: 16) else {
                    match = false
                    break
                }
                if data[offset + i] != expected {
                    match = false
                    break
                }
            }
            if match { return true }
        }
        return false
    }

    // MARK: - Static Loading

    /// Load a JSONDecoderDefinition from a JSON file URL.
    static func loadDefinition(from url: URL) throws -> JSONDecoderDefinition {
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(JSONDecoderDefinition.self, from: data)
    }
}

