import Foundation

// MARK: - Protocol Dictionary Definition

/// A user-supplied protocol dictionary loaded from a JSON file.
/// Defines protocol-specific message knowledge: framing, message type patterns,
/// field extraction, value lookups, and error code translations.
///
/// Supports any text or binary protocol: AT commands, NMEA, HL7, Modbus,
/// HDLC/PPP, MQTT, protobuf, custom sensor protocols, etc.
struct ProtocolDictionaryDefinition: Identifiable, Codable {
    var id: UUID
    var type: String  // must be "protocol-dictionary" (or "at-dictionary" for legacy)
    var name: String
    var description: String?
    var version: String?
    var vendor: String?

    var framing: FramingDef?
    var `protocol`: ProtocolSettings?
    var categories: [String: CategoryDef]?
    var messageTypes: [MessageTypeDef]
    var errors: [String: [String: String]]?

    init(id: UUID = UUID(), type: String = "protocol-dictionary", name: String, description: String? = nil,
         version: String? = nil, vendor: String? = nil, framing: FramingDef? = nil,
         `protocol`: ProtocolSettings? = nil, categories: [String: CategoryDef]? = nil,
         messageTypes: [MessageTypeDef] = [], errors: [String: [String: String]]? = nil) {
        self.id = id
        self.type = type
        self.name = name
        self.description = description
        self.version = version
        self.vendor = vendor
        self.framing = framing
        self.protocol = `protocol`
        self.categories = categories
        self.messageTypes = messageTypes
        self.errors = errors
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decodeIfPresent(UUID.self, forKey: .id) ?? UUID()
        self.type = try container.decode(String.self, forKey: .type)
        self.name = try container.decode(String.self, forKey: .name)
        self.description = try container.decodeIfPresent(String.self, forKey: .description)
        self.version = try container.decodeIfPresent(String.self, forKey: .version)
        self.vendor = try container.decodeIfPresent(String.self, forKey: .vendor)
        self.framing = try container.decodeIfPresent(FramingDef.self, forKey: .framing)
        self.protocol = try container.decodeIfPresent(ProtocolSettings.self, forKey: .protocol)
        self.categories = try container.decodeIfPresent([String: CategoryDef].self, forKey: .categories)
        self.messageTypes = try container.decode([MessageTypeDef].self, forKey: .messageTypes)
        self.errors = try container.decodeIfPresent([String: [String: String]].self, forKey: .errors)
    }

    // MARK: - Framing

    struct FramingDef: Codable {
        var method: String?  // "newline", "startEnd", "regex", "byteFlag", "lengthField"
        var startPattern: String?
        var endPattern: String?
        var flagByte: String?
        var byteStuffing: ByteStuffingDef?
        var lengthField: LengthFieldDef?
    }

    struct ByteStuffingDef: Codable {
        var method: String?     // "xor" (default) or "cobs"
        var escapeChar: String?
        var xorMask: String?
    }

    struct LengthFieldDef: Codable {
        var headerSize: Int
        var lengthOffset: Int
        var lengthEncoding: String?  // "uint8", "uint16be", "uint16le", "uint32be", "varint", "ber"
        var lengthAdjust: Int?
    }

    // MARK: - Protocol Settings

    struct ProtocolSettings: Codable {
        var delimiter: String?
        var quoteChar: String?
        var caseSensitive: Bool?
    }

    // MARK: - Category

    struct CategoryDef: Codable {
        var label: String
        var color: String  // ANSIHighlight raw value
    }

    // MARK: - Message Type

    struct MessageTypeDef: Identifiable, Codable {
        var id: String
        var label: String
        var pattern: String
        var direction: String?  // "tx", "rx", or nil (both)
        var category: String?
        var color: String?  // ANSIHighlight raw value
        var summaryTemplate: String?
        var extraction: ExtractionDef?
        var fields: [FieldDef]?
    }

    // MARK: - Extraction

    struct ExtractionDef: Codable {
        var method: String?  // "delimiter", "regex", "sequential"
        var prefixPattern: String?
        var delimiter: String?
        var quoteChar: String?
        var pattern: String?
    }

    // MARK: - Field

    struct FieldDef: Codable {
        var name: String
        var label: String?
        var index: Int?
        var description: String?
        var values: [String: String]?
        var color: String?
        var byteCount: Int?
        var bits: BitsDef?
        var format: String?  // "decimal", "hex", "binary", "ascii"
        var encoding: String?  // "raw", "uint8", "uint16be", etc.
    }

    struct BitsDef: Codable {
        var offset: Int
        var length: Int
    }
}

// MARK: - Legacy AT Dictionary Migration

extension ProtocolDictionaryDefinition {
    /// Convert a legacy AT dictionary JSON structure to ProtocolDictionaryDefinition.
    static func fromLegacyATDictionary(data: Data) throws -> ProtocolDictionaryDefinition {
        let legacy = try JSONDecoder().decode(LegacyATDictionary.self, from: data)
        guard legacy.type == "at-dictionary" else {
            throw ProtocolDictionaryError.invalidType(legacy.type)
        }

        var messageTypes: [MessageTypeDef] = []

        // Convert commands dict into messageTypes
        for (cmdName, cmdDef) in legacy.commands.sorted(by: { $0.key < $1.key }) {
            let upperCmd = cmdName.uppercased()

            // TX write pattern: AT+CMD=params
            if let writeFields = cmdDef.writeFields {
                let fields = writeFields.map { f in
                    FieldDef(
                        name: f.name,
                        index: f.index,
                        description: f.description,
                        values: f.values
                    )
                }
                let escapedCmd = NSRegularExpression.escapedPattern(for: upperCmd)
                messageTypes.append(MessageTypeDef(
                    id: "tx-write-\(cmdName)",
                    label: cmdDef.description ?? cmdName,
                    pattern: "^AT\(escapedCmd)=",
                    direction: "tx",
                    category: cmdDef.category,
                    extraction: ExtractionDef(
                        method: "delimiter",
                        prefixPattern: "^AT[^=]+=",
                        delimiter: ","
                    ),
                    fields: fields
                ))
            }

            // TX execute/read pattern: AT+CMD? or AT+CMD
            let escapedCmd = NSRegularExpression.escapedPattern(for: upperCmd)
            messageTypes.append(MessageTypeDef(
                id: "tx-exec-\(cmdName)",
                label: cmdDef.description ?? cmdName,
                pattern: "^AT\(escapedCmd)",
                direction: "tx",
                category: cmdDef.category
            ))

            // RX response pattern: +CMD: values
            if let responseFields = cmdDef.responseFields {
                let fields = responseFields.map { f in
                    FieldDef(
                        name: f.name,
                        index: f.index,
                        description: f.description,
                        values: f.values
                    )
                }
                let escapedCmdRx = NSRegularExpression.escapedPattern(for: cmdName)
                let isURC = cmdDef.isURC ?? false
                let summary = isURC ? "URC: \(cmdName)" : "\(cmdName) — \(cmdDef.description ?? "")"
                messageTypes.append(MessageTypeDef(
                    id: "rx-resp-\(cmdName)",
                    label: cmdDef.description ?? cmdName,
                    pattern: "^\\\(escapedCmdRx):\\s*",
                    direction: "rx",
                    category: cmdDef.category,
                    summaryTemplate: summary,
                    extraction: ExtractionDef(
                        method: "delimiter",
                        prefixPattern: "^\\\(escapedCmdRx):\\s*",
                        delimiter: ","
                    ),
                    fields: fields
                ))
            }
        }

        // Add standard AT patterns (OK, ERROR, etc.)
        messageTypes.append(MessageTypeDef(
            id: "rx-ok",
            label: "OK",
            pattern: "^OK$",
            direction: "rx",
            color: "green",
            summaryTemplate: "OK"
        ))
        messageTypes.append(MessageTypeDef(
            id: "rx-cme-error",
            label: "CME Error",
            pattern: "^\\+CME ERROR:\\s*",
            direction: "rx",
            color: "red",
            extraction: ExtractionDef(
                method: "delimiter",
                prefixPattern: "^\\+CME ERROR:\\s*"
            ),
            fields: [FieldDef(name: "Code", index: 0)]
        ))
        messageTypes.append(MessageTypeDef(
            id: "rx-cms-error",
            label: "CMS Error",
            pattern: "^\\+CMS ERROR:\\s*",
            direction: "rx",
            color: "red",
            extraction: ExtractionDef(
                method: "delimiter",
                prefixPattern: "^\\+CMS ERROR:\\s*"
            ),
            fields: [FieldDef(name: "Code", index: 0)]
        ))
        messageTypes.append(MessageTypeDef(
            id: "rx-error",
            label: "ERROR",
            pattern: "^ERROR$",
            direction: "rx",
            color: "red",
            summaryTemplate: "Error: ERROR"
        ))
        messageTypes.append(MessageTypeDef(
            id: "tx-at",
            label: "AT Command",
            pattern: "^AT",
            direction: "tx",
            color: "cyan"
        ))

        return ProtocolDictionaryDefinition(
            type: "protocol-dictionary",
            name: legacy.name,
            description: legacy.description,
            version: legacy.version,
            vendor: legacy.vendor,
            framing: FramingDef(method: "newline"),
            protocol: ProtocolSettings(delimiter: ",", quoteChar: "\"", caseSensitive: false),
            categories: legacy.categories?.mapValues { CategoryDef(label: $0.label, color: $0.color) },
            messageTypes: messageTypes,
            errors: legacy.errors
        )
    }

    /// Legacy AT dictionary structure for migration.
    private struct LegacyATDictionary: Codable {
        var type: String
        var name: String
        var description: String?
        var version: String?
        var vendor: String?
        var categories: [String: LegacyCategoryDef]?
        var commands: [String: LegacyCommandDef]
        var errors: [String: [String: String]]?

        struct LegacyCategoryDef: Codable {
            var label: String
            var color: String
        }

        struct LegacyCommandDef: Codable {
            var description: String?
            var category: String?
            var writeFields: [LegacyFieldDef]?
            var responseFields: [LegacyFieldDef]?
            var testFields: [LegacyFieldDef]?
            var isURC: Bool?
        }

        struct LegacyFieldDef: Codable {
            var name: String
            var index: Int
            var description: String?
            var values: [String: String]?
        }
    }
}

// MARK: - Protocol Dictionary Decoder

/// Protocol-agnostic decoder driven by a JSON schema.
/// Supports configurable framing, regex-based message classification,
/// delimiter/regex/sequential field extraction, value maps, and ANSI injection.
class ProtocolDictionaryDecoder: ProtocolDecoderType {
    let name: String
    let decoderID: String
    let supportsANSIInjection = true

    let definition: ProtocolDictionaryDefinition

    /// Pre-compiled regex patterns for message types (index-matched to messageTypes).
    private let compiledPatterns: [(regex: NSRegularExpression, index: Int)]

    /// Pre-compiled extraction patterns.
    private let compiledExtractionPrefixes: [String: NSRegularExpression]
    private let compiledExtractionPatterns: [String: NSRegularExpression]

    /// Framing
    private let framingMethod: FramingMethod
    private let flagByte: UInt8?
    private let escapeChar: UInt8?
    private let xorMask: UInt8?
    private let stuffingMethod: StuffingMethod
    private let startPatternRegex: NSRegularExpression?
    private let endPatternRegex: NSRegularExpression?
    private let lengthFieldConfig: ProtocolDictionaryDefinition.LengthFieldDef?

    /// Protocol settings
    private let delimiter: Character
    private let quoteChar: Character
    private let caseSensitive: Bool

    /// Buffers
    private var rxBuffer = Data()
    private var txBuffer = Data()

    private enum FramingMethod {
        case newline
        case startEnd
        case regex
        case byteFlag
        case lengthField
    }

    private enum StuffingMethod {
        case none
        case xor
        case cobs
    }

    init(definition: ProtocolDictionaryDefinition) {
        self.definition = definition
        self.name = definition.name
        self.decoderID = "proto-dict-\(definition.id.uuidString)"

        // Protocol settings
        let proto = definition.protocol
        self.delimiter = proto?.delimiter?.first ?? ","
        self.quoteChar = proto?.quoteChar?.first ?? "\""
        self.caseSensitive = proto?.caseSensitive ?? false

        // Framing
        let framingDef = definition.framing
        let method = framingDef?.method ?? "newline"
        switch method {
        case "startEnd": self.framingMethod = .startEnd
        case "regex": self.framingMethod = .regex
        case "byteFlag": self.framingMethod = .byteFlag
        case "lengthField": self.framingMethod = .lengthField
        default: self.framingMethod = .newline
        }

        // Flag byte + byte stuffing
        self.flagByte = Self.parseHexByte(framingDef?.flagByte)
        self.escapeChar = Self.parseHexByte(framingDef?.byteStuffing?.escapeChar)
        self.xorMask = Self.parseHexByte(framingDef?.byteStuffing?.xorMask)
        switch framingDef?.byteStuffing?.method {
        case "cobs": self.stuffingMethod = .cobs
        case "xor": self.stuffingMethod = .xor
        default: self.stuffingMethod = (self.escapeChar != nil) ? .xor : .none
        }

        // Start/end patterns
        let options: NSRegularExpression.Options = (proto?.caseSensitive ?? false) ? [] : [.caseInsensitive]
        self.startPatternRegex = Self.compileRegex(framingDef?.startPattern, options: options)
        self.endPatternRegex = Self.compileRegex(framingDef?.endPattern, options: options)

        // Length field
        self.lengthFieldConfig = framingDef?.lengthField

        // Pre-compile message type patterns
        var compiled: [(regex: NSRegularExpression, index: Int)] = []
        var prefixes: [String: NSRegularExpression] = [:]
        var patterns: [String: NSRegularExpression] = [:]

        for (i, mt) in definition.messageTypes.enumerated() {
            if let regex = Self.compileRegex(mt.pattern, options: options) {
                compiled.append((regex: regex, index: i))
            }
            // Pre-compile extraction patterns
            if let extraction = mt.extraction {
                if let prefix = extraction.prefixPattern,
                   let regex = Self.compileRegex(prefix, options: options) {
                    prefixes[mt.id] = regex
                }
                if extraction.method == "regex",
                   let pattern = extraction.pattern,
                   let regex = Self.compileRegex(pattern, options: options) {
                    patterns[mt.id] = regex
                }
            }
        }
        self.compiledPatterns = compiled
        self.compiledExtractionPrefixes = prefixes
        self.compiledExtractionPatterns = patterns
    }

    // MARK: - ProtocolDecoderType

    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage] {
        let messages = extractMessages(data, direction: direction)
        return messages.compactMap { classifyMessage($0, direction: direction) }
    }

    func colorize(_ data: Data, direction: DataDirection) -> Data? {
        let messages = extractMessagesForColorize(data, direction: direction)
        if messages.isEmpty { return nil }

        var result = Data()
        for msg in messages {
            let color = classifyColor(msg, direction: direction)
            let colored = "\(color.sgrCode)\(msg)\(ANSIHighlight.reset)"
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

    // MARK: - Static Loading

    /// Load a ProtocolDictionaryDefinition from a JSON file URL.
    /// Supports both "protocol-dictionary" and legacy "at-dictionary" types.
    static func loadDefinition(from url: URL) throws -> ProtocolDictionaryDefinition {
        let data = try Data(contentsOf: url)

        // Peek at type field to handle legacy format
        guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = obj["type"] as? String else {
            throw ProtocolDictionaryError.invalidJSON
        }

        if type == "at-dictionary" {
            return try ProtocolDictionaryDefinition.fromLegacyATDictionary(data: data)
        }

        guard type == "protocol-dictionary" else {
            throw ProtocolDictionaryError.invalidType(type)
        }

        return try JSONDecoder().decode(ProtocolDictionaryDefinition.self, from: data)
    }

    // MARK: - Message Extraction (Framing)

    private func extractMessages(_ data: Data, direction: DataDirection) -> [String] {
        switch framingMethod {
        case .newline:
            return bufferAndSplitLines(data, direction: direction)
        case .startEnd:
            return bufferStartEnd(data, direction: direction)
        case .regex:
            return bufferRegex(data, direction: direction)
        case .byteFlag:
            return bufferByteFlag(data, direction: direction)
        case .lengthField:
            return bufferLengthField(data, direction: direction)
        }
    }

    /// For colorize, we split differently (preserve line endings for newline mode).
    private func extractMessagesForColorize(_ data: Data, direction: DataDirection) -> [String] {
        switch framingMethod {
        case .newline:
            return splitBufferedLines(data, direction: direction)
        default:
            // For non-newline framing, use the same extraction
            return extractMessages(data, direction: direction)
        }
    }

    // MARK: - Newline Framing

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

        let remainder = String(text[lastEnd...])
        switch direction {
        case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
        case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
        }

        return lines
    }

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

        if !current.isEmpty {
            lines.append(current)
        }

        return lines
    }

    // MARK: - StartEnd Framing

    private func bufferStartEnd(_ data: Data, direction: DataDirection) -> [String] {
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

        var messages: [String] = []
        var searchStart = text.startIndex

        while searchStart < text.endIndex {
            let searchRange = searchStart..<text.endIndex
            let nsRange = NSRange(searchRange, in: text)

            // Find start pattern
            guard let startRegex = startPatternRegex,
                  let startMatch = startRegex.firstMatch(in: text, range: nsRange) else {
                break
            }
            let startIdx = Range(startMatch.range, in: text)!.lowerBound

            // Find end pattern after start
            let afterStart = Range(startMatch.range, in: text)!.upperBound
            let endSearchRange = NSRange(afterStart..<text.endIndex, in: text)
            guard let endRegex = endPatternRegex,
                  let endMatch = endRegex.firstMatch(in: text, range: endSearchRange) else {
                break  // Incomplete message, keep buffering
            }
            let endIdx = Range(endMatch.range, in: text)!.upperBound

            let message = String(text[startIdx..<endIdx])
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                messages.append(trimmed)
            }
            searchStart = endIdx
        }

        // Keep remainder
        let remainder = String(text[searchStart...])
        switch direction {
        case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
        case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
        }

        return messages
    }

    // MARK: - Regex Framing

    private func bufferRegex(_ data: Data, direction: DataDirection) -> [String] {
        switch direction {
        case .rx: rxBuffer.append(data)
        case .tx: txBuffer.append(data)
        }

        let buffer: Data
        switch direction {
        case .rx: buffer = rxBuffer
        case .tx: buffer = txBuffer
        }

        guard let text = String(data: buffer, encoding: .utf8),
              let endRegex = endPatternRegex else { return [] }

        var messages: [String] = []
        let nsRange = NSRange(text.startIndex..<text.endIndex, in: text)
        let matches = endRegex.matches(in: text, range: nsRange)

        var lastEnd = text.startIndex
        for match in matches {
            guard let range = Range(match.range, in: text) else { continue }
            let message = String(text[lastEnd..<range.upperBound])
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                messages.append(trimmed)
            }
            lastEnd = range.upperBound
        }

        let remainder = String(text[lastEnd...])
        switch direction {
        case .rx: rxBuffer = remainder.data(using: .utf8) ?? Data()
        case .tx: txBuffer = remainder.data(using: .utf8) ?? Data()
        }

        return messages
    }

    // MARK: - ByteFlag Framing

    private func bufferByteFlag(_ data: Data, direction: DataDirection) -> [String] {
        switch direction {
        case .rx: rxBuffer.append(data)
        case .tx: txBuffer.append(data)
        }

        guard let flag = flagByte else { return [] }

        var buffer: Data
        switch direction {
        case .rx: buffer = rxBuffer
        case .tx: buffer = txBuffer
        }

        var messages: [String] = []
        var frameStart: Int? = nil

        var i = 0
        while i < buffer.count {
            if buffer[i] == flag {
                if let start = frameStart {
                    // End of frame
                    let frameData = Data(buffer[start..<i])
                    if !frameData.isEmpty {
                        let destuffed = deStuff(frameData)
                        let hex = destuffed.map { String(format: "%02X", $0) }.joined(separator: " ")
                        messages.append(hex)
                    }
                    frameStart = i + 1
                } else {
                    frameStart = i + 1
                }
            }
            i += 1
        }

        // Keep unprocessed data
        let keepFrom = frameStart ?? buffer.count
        let remainder = Data(buffer[keepFrom...])
        switch direction {
        case .rx: rxBuffer = remainder
        case .tx: txBuffer = remainder
        }

        return messages
    }

    /// De-stuff bytes based on the configured stuffing method.
    private func deStuff(_ data: Data) -> Data {
        switch stuffingMethod {
        case .none:
            return data
        case .xor:
            return deStuffXOR(data)
        case .cobs:
            return deStuffCOBS(data)
        }
    }

    /// XOR-based byte de-stuffing (HDLC/XBee style).
    private func deStuffXOR(_ data: Data) -> Data {
        guard let esc = escapeChar, let mask = xorMask else { return data }

        var result = Data()
        var i = 0
        while i < data.count {
            if data[i] == esc && i + 1 < data.count {
                result.append(data[i + 1] ^ mask)
                i += 2
            } else {
                result.append(data[i])
                i += 1
            }
        }
        return result
    }

    /// COBS (Consistent Overhead Byte Stuffing) decode.
    /// Each block starts with a code byte indicating the distance to the next
    /// zero byte (or end of block). Code 0xFF means 254 non-zero bytes follow
    /// with no implicit zero appended.
    private func deStuffCOBS(_ data: Data) -> Data {
        var result = Data()
        var i = 0

        while i < data.count {
            let code = Int(data[i])
            i += 1

            if code == 0 { break }  // unexpected zero in COBS data

            let count = code - 1
            guard i + count <= data.count else { break }  // truncated

            result.append(contentsOf: data[i..<(i + count)])
            i += count

            // Append implicit zero unless code is 0xFF (block-fill) or at end of data
            if code < 0xFF && i < data.count {
                result.append(0x00)
            }
        }

        return result
    }

    // MARK: - LengthField Framing

    private func bufferLengthField(_ data: Data, direction: DataDirection) -> [String] {
        switch direction {
        case .rx: rxBuffer.append(data)
        case .tx: txBuffer.append(data)
        }

        guard let config = lengthFieldConfig else { return [] }

        var messages: [String] = []

        while true {
            let buffer: Data
            switch direction {
            case .rx: buffer = rxBuffer
            case .tx: buffer = txBuffer
            }

            // Need at least headerSize bytes
            guard buffer.count >= config.headerSize else { break }

            // Decode length field
            let lengthResult = decodeLengthField(
                from: buffer,
                offset: config.lengthOffset,
                encoding: config.lengthEncoding ?? "uint8"
            )
            guard let (payloadLength, lengthFieldSize) = lengthResult else { break }

            let adjust = config.lengthAdjust ?? 0
            let totalPayload = payloadLength + adjust
            guard totalPayload >= 0 else { break }

            // For varint/ber, headerSize is the offset of the length field; actual header includes the length bytes
            let actualHeaderEnd = config.lengthOffset + lengthFieldSize
            let frameEnd = actualHeaderEnd + totalPayload

            guard buffer.count >= frameEnd else { break }  // Need more data

            let frameData = Data(buffer[0..<frameEnd])
            let hex = frameData.map { String(format: "%02X", $0) }.joined(separator: " ")
            messages.append(hex)

            // Consume frame
            let remainder = Data(buffer[frameEnd...])
            switch direction {
            case .rx: rxBuffer = remainder
            case .tx: txBuffer = remainder
            }
        }

        return messages
    }

    /// Decode a length field from data. Returns (value, bytesConsumed) or nil.
    private func decodeLengthField(from data: Data, offset: Int, encoding: String) -> (Int, Int)? {
        guard offset < data.count else { return nil }

        switch encoding {
        case "uint8":
            return (Int(data[offset]), 1)

        case "uint16be":
            guard offset + 1 < data.count else { return nil }
            let value = (Int(data[offset]) << 8) | Int(data[offset + 1])
            return (value, 2)

        case "uint16le":
            guard offset + 1 < data.count else { return nil }
            let value = Int(data[offset]) | (Int(data[offset + 1]) << 8)
            return (value, 2)

        case "uint32be":
            guard offset + 3 < data.count else { return nil }
            let value = (Int(data[offset]) << 24) | (Int(data[offset + 1]) << 16) |
                        (Int(data[offset + 2]) << 8) | Int(data[offset + 3])
            return (value, 4)

        case "varint":
            return decodeVarint(from: data, offset: offset)

        case "ber":
            return decodeBER(from: data, offset: offset)

        default:
            return (Int(data[offset]), 1)
        }
    }

    /// Decode a protobuf/MQTT-style varint.
    private func decodeVarint(from data: Data, offset: Int) -> (Int, Int)? {
        var value = 0
        var shift = 0
        var i = offset
        while i < data.count {
            let byte = data[i]
            value |= Int(byte & 0x7F) << shift
            i += 1
            if byte & 0x80 == 0 {
                return (value, i - offset)
            }
            shift += 7
            if shift >= 64 { return nil }  // Overflow protection
        }
        return nil  // Incomplete
    }

    /// Decode ASN.1 BER length encoding.
    private func decodeBER(from data: Data, offset: Int) -> (Int, Int)? {
        guard offset < data.count else { return nil }
        let first = data[offset]
        if first <= 127 {
            return (Int(first), 1)
        }
        let numBytes = Int(first & 0x7F)
        guard numBytes > 0, offset + numBytes < data.count else { return nil }
        var value = 0
        for j in 0..<numBytes {
            value = (value << 8) | Int(data[offset + 1 + j])
        }
        return (value, 1 + numBytes)
    }

    // MARK: - Classification

    private func classifyMessage(_ text: String, direction: DataDirection) -> DecodedMessage? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        // Find first matching message type
        let matchText = caseSensitive ? trimmed : trimmed
        let nsRange = NSRange(matchText.startIndex..<matchText.endIndex, in: matchText)

        for (regex, index) in compiledPatterns {
            let mt = definition.messageTypes[index]

            // Check direction filter
            if let dirFilter = mt.direction {
                if dirFilter == "tx" && direction != .tx { continue }
                if dirFilter == "rx" && direction != .rx { continue }
            }

            if regex.firstMatch(in: matchText, range: nsRange) != nil {
                return buildMessage(matchText, messageType: mt, direction: direction)
            }
        }

        // No match — return plain message
        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: trimmed,
            color: .gray,
            fields: [],
            rawBytes: trimmed.data(using: .utf8) ?? Data()
        )
    }

    // MARK: - Message Building

    private func buildMessage(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef, direction: DataDirection) -> DecodedMessage {
        let rawBytes = text.data(using: .utf8) ?? Data()
        let color = resolveColor(messageType)

        // Extract fields
        let fields = extractFields(text, messageType: messageType)

        // Build summary
        let summary = buildSummary(text, messageType: messageType, fields: fields)

        return DecodedMessage(
            timestamp: Date(),
            direction: direction,
            decoderName: name,
            summary: summary,
            color: color,
            fields: fields.map { DecodedField(name: $0.label ?? $0.name, value: $0.value, color: $0.fieldColor) },
            rawBytes: rawBytes
        )
    }

    // MARK: - Field Extraction

    private struct ExtractedField {
        let name: String
        let label: String?
        let value: String
        let fieldColor: ANSIHighlight?
    }

    private func extractFields(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef) -> [ExtractedField] {
        guard let fieldDefs = messageType.fields, !fieldDefs.isEmpty else { return [] }
        let extraction = messageType.extraction

        let method = extraction?.method ?? "delimiter"

        switch method {
        case "regex":
            return extractFieldsRegex(text, messageType: messageType, fieldDefs: fieldDefs)
        case "sequential":
            return extractFieldsSequential(text, messageType: messageType, fieldDefs: fieldDefs)
        default:
            return extractFieldsDelimiter(text, messageType: messageType, fieldDefs: fieldDefs)
        }
    }

    // MARK: - Delimiter Extraction

    private func extractFieldsDelimiter(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef, fieldDefs: [ProtocolDictionaryDefinition.FieldDef]) -> [ExtractedField] {
        let extraction = messageType.extraction
        var workText = text

        // Strip prefix if defined
        if let prefixRegex = compiledExtractionPrefixes[messageType.id] {
            let nsRange = NSRange(workText.startIndex..<workText.endIndex, in: workText)
            if let match = prefixRegex.firstMatch(in: workText, range: nsRange),
               let range = Range(match.range, in: workText) {
                workText = String(workText[range.upperBound...])
            }
        }

        // Split by delimiter
        let delim = extraction?.delimiter?.first ?? delimiter
        let quote = extraction?.quoteChar?.first ?? quoteChar
        let values = splitQuoted(workText, delimiter: delim, quoteChar: quote)

        var result: [ExtractedField] = []
        for fieldDef in fieldDefs {
            guard let idx = fieldDef.index, idx < values.count else { continue }
            let rawValue = values[idx]

            // Handle binary extraction for byte-indexed fields
            if isBinaryContent(text) {
                if let extracted = extractBinaryField(values: values, fieldDef: fieldDef) {
                    result.append(extracted)
                    continue
                }
            }

            let resolved = resolveFieldValue(rawValue, fieldDef: fieldDef)
            let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
            result.append(ExtractedField(
                name: fieldDef.name,
                label: fieldDef.label,
                value: resolved,
                fieldColor: fieldColor
            ))
        }
        return result
    }

    private func isBinaryContent(_ text: String) -> Bool {
        // Hex-formatted content: "XX XX XX..."
        let pattern = "^[0-9A-Fa-f]{2}( [0-9A-Fa-f]{2})+$"
        return text.range(of: pattern, options: .regularExpression) != nil
    }

    /// Extract a field from hex-encoded bytes (for binary protocols).
    private func extractBinaryField(values: [String], fieldDef: ProtocolDictionaryDefinition.FieldDef) -> ExtractedField? {
        guard let idx = fieldDef.index else { return nil }

        // Recombine as hex string, parse as bytes
        let hexString = values.joined(separator: " ")
        let bytes = hexStringToBytes(hexString)
        guard idx < bytes.count else { return nil }

        let byteCount = fieldDef.byteCount ?? 1
        guard idx + byteCount <= bytes.count else { return nil }

        // Combine bytes (big-endian)
        var combined: UInt64 = 0
        for b in 0..<byteCount {
            combined = (combined << 8) | UInt64(bytes[idx + b])
        }

        // Apply bit extraction if specified
        if let bits = fieldDef.bits {
            let mask: UInt64 = (1 << bits.length) - 1
            combined = (combined >> bits.offset) & mask
        }

        let displayValue = formatFieldValue(combined, fieldDef: fieldDef)
        let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
        let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }

        return ExtractedField(
            name: fieldDef.name,
            label: fieldDef.label,
            value: resolved,
            fieldColor: fieldColor
        )
    }

    // MARK: - Regex Extraction

    private func extractFieldsRegex(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef, fieldDefs: [ProtocolDictionaryDefinition.FieldDef]) -> [ExtractedField] {
        guard let regex = compiledExtractionPatterns[messageType.id] else { return [] }

        let nsRange = NSRange(text.startIndex..<text.endIndex, in: text)
        guard let match = regex.firstMatch(in: text, range: nsRange) else { return [] }

        var result: [ExtractedField] = []
        for fieldDef in fieldDefs {
            let captureRange = match.range(withName: fieldDef.name)
            guard captureRange.location != NSNotFound,
                  let range = Range(captureRange, in: text) else { continue }

            let rawValue = String(text[range])
            let resolved = resolveFieldValue(rawValue, fieldDef: fieldDef)
            let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
            result.append(ExtractedField(
                name: fieldDef.name,
                label: fieldDef.label,
                value: resolved,
                fieldColor: fieldColor
            ))
        }
        return result
    }

    // MARK: - Sequential Extraction

    private func extractFieldsSequential(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef, fieldDefs: [ProtocolDictionaryDefinition.FieldDef]) -> [ExtractedField] {
        // Convert hex string to bytes for sequential consumption
        let bytes = hexStringToBytes(text)
        guard !bytes.isEmpty else { return [] }

        var result: [ExtractedField] = []
        var offset = 0

        for fieldDef in fieldDefs {
            guard offset < bytes.count else { break }

            let encoding = fieldDef.encoding ?? "uint8"

            switch encoding {
            case "skip":
                let count = fieldDef.byteCount ?? 1
                offset += count
                continue

            case "varint":
                guard let (value, consumed) = decodeVarint(from: Data(bytes), offset: offset) else { break }
                let displayValue = formatFieldValue(UInt64(value), fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += consumed

            case "zigzag":
                guard let (rawValue, consumed) = decodeVarint(from: Data(bytes), offset: offset) else { break }
                let decoded = (rawValue >> 1) ^ (-(rawValue & 1))
                let displayValue = "\(decoded)"
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += consumed

            case "uint8":
                let value = UInt64(bytes[offset])
                let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 1

            case "uint16be":
                guard offset + 1 < bytes.count else { break }
                let value = UInt64(bytes[offset]) << 8 | UInt64(bytes[offset + 1])
                let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 2

            case "uint16le":
                guard offset + 1 < bytes.count else { break }
                let value = UInt64(bytes[offset]) | UInt64(bytes[offset + 1]) << 8
                let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 2

            case "uint32be":
                guard offset + 3 < bytes.count else { break }
                let value = UInt64(bytes[offset]) << 24 | UInt64(bytes[offset + 1]) << 16 |
                            UInt64(bytes[offset + 2]) << 8 | UInt64(bytes[offset + 3])
                let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 4

            case "uint32le":
                guard offset + 3 < bytes.count else { break }
                let value = UInt64(bytes[offset]) | UInt64(bytes[offset + 1]) << 8 |
                            UInt64(bytes[offset + 2]) << 16 | UInt64(bytes[offset + 3]) << 24
                let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 4

            case "float32le":
                guard offset + 3 < bytes.count else { break }
                let raw = UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8 |
                          UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
                let value = Float(bitPattern: raw)
                let displayValue = String(format: "%.2f", value)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 4

            case "float64le":
                guard offset + 7 < bytes.count else { break }
                var raw: UInt64 = 0
                for b in 0..<8 {
                    raw |= UInt64(bytes[offset + b]) << (b * 8)
                }
                let value = Double(bitPattern: raw)
                let displayValue = String(format: "%.4f", value)
                let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 8

            case "utf8":
                let count = fieldDef.byteCount ?? 1
                guard offset + count <= bytes.count else { break }
                let strBytes = Array(bytes[offset..<offset + count])
                let value = String(bytes: strBytes, encoding: .utf8) ?? ""
                let resolved = resolveFieldValue(value, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += count

            case "utf8_prefixed":
                guard offset + 1 < bytes.count else { break }
                let strLen = Int(bytes[offset]) << 8 | Int(bytes[offset + 1])
                guard offset + 2 + strLen <= bytes.count else { break }
                let strBytes = Array(bytes[offset + 2..<offset + 2 + strLen])
                let value = String(bytes: strBytes, encoding: .utf8) ?? ""
                let resolved = resolveFieldValue(value, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += 2 + strLen

            case "ber_tlv":
                // Read tag (1 byte simplified)
                guard offset < bytes.count else { break }
                offset += 1  // skip tag
                // Read BER length
                guard let (berLen, berConsumed) = decodeBER(from: Data(bytes), offset: offset) else { break }
                offset += berConsumed
                guard offset + berLen <= bytes.count else { break }
                let tlvBytes = Array(bytes[offset..<offset + berLen])
                let value = tlvBytes.map { String(format: "%02X", $0) }.joined(separator: " ")
                let resolved = resolveFieldValue(value, fieldDef: fieldDef)
                let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                offset += berLen

            default:  // "raw" or unknown
                let count = fieldDef.byteCount ?? 1
                guard offset + count <= bytes.count else { break }
                if count == 1 {
                    let value = UInt64(bytes[offset])
                    let displayValue = formatFieldValue(value, fieldDef: fieldDef)
                    let resolved = resolveFieldValue(displayValue, fieldDef: fieldDef)
                    let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                    result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                } else {
                    let slice = Array(bytes[offset..<offset + count])
                    let value = slice.map { String(format: "%02X", $0) }.joined(separator: " ")
                    let resolved = resolveFieldValue(value, fieldDef: fieldDef)
                    let fieldColor = fieldDef.color.flatMap { ANSIHighlight(rawValue: $0) }
                    result.append(ExtractedField(name: fieldDef.name, label: fieldDef.label, value: resolved, fieldColor: fieldColor))
                }
                offset += count
            }
        }

        return result
    }

    // MARK: - Value Resolution

    private func resolveFieldValue(_ value: String, fieldDef: ProtocolDictionaryDefinition.FieldDef) -> String {
        guard let values = fieldDef.values else { return value }
        if let resolved = values[value] {
            return "\(value) (\(resolved))"
        }
        return value
    }

    // MARK: - Field Formatting

    private func formatFieldValue(_ value: UInt64, fieldDef: ProtocolDictionaryDefinition.FieldDef) -> String {
        let format = fieldDef.format ?? "decimal"
        switch format {
        case "hex":
            return String(format: "0x%02X", value)
        case "binary":
            return "0b" + String(value, radix: 2)
        case "ascii":
            if value < 128, let scalar = Unicode.Scalar(UInt32(value)) {
                return String(Character(scalar))
            }
            return String(value)
        default:  // "decimal"
            return String(value)
        }
    }

    // MARK: - Summary

    private func buildSummary(_ text: String, messageType: ProtocolDictionaryDefinition.MessageTypeDef, fields: [ExtractedField]) -> String {
        guard let template = messageType.summaryTemplate else {
            return messageType.label
        }

        var result = template
        result = result.replacingOccurrences(of: "{__raw__}", with: text)

        for field in fields {
            result = result.replacingOccurrences(of: "{\(field.name)}", with: field.value)
        }

        return result
    }

    // MARK: - Color Resolution

    private func resolveColor(_ messageType: ProtocolDictionaryDefinition.MessageTypeDef) -> ANSIHighlight {
        // Per-message-type color
        if let colorStr = messageType.color, let color = ANSIHighlight(rawValue: colorStr) {
            return color
        }
        // Category color
        if let category = messageType.category,
           let categories = definition.categories,
           let catDef = categories[category],
           let color = ANSIHighlight(rawValue: catDef.color) {
            return color
        }
        return .gray
    }

    private func classifyColor(_ text: String, direction: DataDirection) -> ANSIHighlight {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .gray }

        let nsRange = NSRange(trimmed.startIndex..<trimmed.endIndex, in: trimmed)

        for (regex, index) in compiledPatterns {
            let mt = definition.messageTypes[index]

            if let dirFilter = mt.direction {
                if dirFilter == "tx" && direction != .tx { continue }
                if dirFilter == "rx" && direction != .rx { continue }
            }

            if regex.firstMatch(in: trimmed, range: nsRange) != nil {
                return resolveColor(mt)
            }
        }

        return .gray
    }

    // MARK: - Helpers

    private static func parseHexByte(_ hex: String?) -> UInt8? {
        guard let hex = hex else { return nil }
        let cleaned = hex.hasPrefix("0x") || hex.hasPrefix("0X") ? String(hex.dropFirst(2)) : hex
        return UInt8(cleaned, radix: 16)
    }

    private static func compileRegex(_ pattern: String?, options: NSRegularExpression.Options = []) -> NSRegularExpression? {
        guard let pattern = pattern else { return nil }
        return try? NSRegularExpression(pattern: pattern, options: options)
    }

    /// Split a delimited string, respecting quoted strings.
    func splitQuoted(_ input: String, delimiter: Character, quoteChar: Character) -> [String] {
        var result: [String] = []
        var current = ""
        var inQuotes = false

        for char in input {
            if char == quoteChar {
                inQuotes.toggle()
            } else if char == delimiter && !inQuotes {
                result.append(current.trimmingCharacters(in: .whitespaces))
                current = ""
            } else {
                current.append(char)
            }
        }

        let trimmed = current.trimmingCharacters(in: .whitespaces)
        if !trimmed.isEmpty || !result.isEmpty {
            result.append(trimmed)
        }

        return result
    }

    /// Parse hex string like "AA 55 03" into byte array.
    private func hexStringToBytes(_ hex: String) -> [UInt8] {
        let tokens = hex.split(separator: " ")
        var bytes: [UInt8] = []
        for token in tokens {
            if let byte = UInt8(token, radix: 16) {
                bytes.append(byte)
            }
        }
        return bytes
    }
}

// MARK: - Error Types

enum ProtocolDictionaryError: LocalizedError {
    case invalidType(String)
    case invalidJSON

    var errorDescription: String? {
        switch self {
        case .invalidType(let type):
            return "Invalid dictionary type '\(type)' — expected 'protocol-dictionary'"
        case .invalidJSON:
            return "Invalid JSON format"
        }
    }
}
