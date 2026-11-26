import Foundation
#if canImport(Combine)
import Combine
#endif

// MARK: - Register Interpretation

/// How to interpret raw 16-bit register values.
enum RegisterDataType: String, CaseIterable, Identifiable, Codable {
    case uint16 = "UInt16"
    case int16 = "Int16"
    case hex = "Hex"
    case binary = "Binary"
    case float32 = "Float32"
    case int32 = "Int32"
    case uint32 = "UInt32"

    var id: String { rawValue }

    /// Number of consecutive registers needed for this type.
    var registerCount: Int {
        switch self {
        case .uint16, .int16, .hex, .binary: return 1
        case .float32, .int32, .uint32: return 2
        }
    }
}

/// Word order for 32-bit values spanning two registers.
enum WordOrder: String, CaseIterable, Identifiable, Codable {
    case bigEndian = "Big Endian (AB CD)"
    case littleEndian = "Little Endian (CD AB)"

    var id: String { rawValue }
}

/// Interprets raw register values into human-readable strings.
struct RegisterInterpreter {

    /// Format a single 16-bit register value.
    static func format(_ value: UInt16, as type: RegisterDataType) -> String {
        switch type {
        case .uint16:
            return "\(value)"
        case .int16:
            return "\(Int16(bitPattern: value))"
        case .hex:
            return String(format: "0x%04X", value)
        case .binary:
            let binary = String(value, radix: 2)
            return "0b" + String(repeating: "0", count: max(0, 16 - binary.count)) + binary
        case .float32, .int32, .uint32:
            return String(format: "0x%04X", value) // Single register, show hex
        }
    }

    /// Format a 32-bit value from two consecutive registers.
    static func format32(highReg: UInt16, lowReg: UInt16, as type: RegisterDataType, wordOrder: WordOrder) -> String {
        let combined: UInt32
        switch wordOrder {
        case .bigEndian:
            combined = (UInt32(highReg) << 16) | UInt32(lowReg)
        case .littleEndian:
            combined = (UInt32(lowReg) << 16) | UInt32(highReg)
        }

        switch type {
        case .float32:
            let float = Float(bitPattern: combined)
            if float.isNaN || float.isInfinite {
                return String(format: "0x%08X (NaN/Inf)", combined)
            }
            return String(format: "%.6g", float)
        case .int32:
            return "\(Int32(bitPattern: combined))"
        case .uint32:
            return "\(combined)"
        default:
            return String(format: "0x%08X", combined)
        }
    }
}

// MARK: - Modbus Client

/// A register value read from a server device.
struct RegisterValue: Identifiable {
    let id = UUID()
    let address: UInt16
    let rawValue: UInt16
    let timestamp: Date
}

/// Result of a Modbus read/write operation.
enum ModbusResult {
    case registers([RegisterValue])
    case coils([Bool])
    case success
    case exception(ModbusException)
}

/// Log entry for the raw frame log.
struct ModbusFrameLogEntry: Identifiable {
    let id = UUID()
    let timestamp: Date
    let direction: DataDirection
    let rawBytes: [UInt8]
    let summary: String
    let fields: [DecodedField]
    let color: ANSIHighlight
}

/// High-level Modbus Client that sends requests and parses responses.
///
/// Supports FC01-FC07, FC0F, FC10 via any `ModbusTransport`.
class ModbusClient: ObservableObject {
    let transport: ModbusTransport

    /// Default timeout for requests (seconds).
    @Published var timeout: TimeInterval = 1.0

    /// Default number of retries on timeout/error.
    @Published var retries: Int = 0

    /// Frame log for debugging.
    @Published var frameLog: [ModbusFrameLogEntry] = []

    /// Maximum frame log entries.
    var maxLogEntries = 1000

    init(transport: ModbusTransport) {
        self.transport = transport
        installFrameLogging()
    }

    // MARK: - Read Operations

    /// FC01: Read Coils
    func readCoils(unitID: UInt8, startAddress: UInt16, quantity: UInt16) async throws -> [Bool] {
        let data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x01, data: data)
        try checkException(response)
        return parseCoilResponse(response.data, quantity: Int(quantity))
    }

    /// FC02: Read Discrete Inputs
    func readDiscreteInputs(unitID: UInt8, startAddress: UInt16, quantity: UInt16) async throws -> [Bool] {
        let data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x02, data: data)
        try checkException(response)
        return parseCoilResponse(response.data, quantity: Int(quantity))
    }

    /// FC03: Read Holding Registers
    func readHoldingRegisters(unitID: UInt8, startAddress: UInt16, quantity: UInt16) async throws -> [RegisterValue] {
        let data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x03, data: data)
        try checkException(response)
        return parseRegisterResponse(response.data, startAddress: startAddress)
    }

    /// FC04: Read Input Registers
    func readInputRegisters(unitID: UInt8, startAddress: UInt16, quantity: UInt16) async throws -> [RegisterValue] {
        let data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x04, data: data)
        try checkException(response)
        return parseRegisterResponse(response.data, startAddress: startAddress)
    }

    /// FC07: Read Exception Status
    func readExceptionStatus(unitID: UInt8) async throws -> UInt8 {
        let response = try await sendWithRetry(unitID: unitID, fc: 0x07, data: [])
        try checkException(response)
        guard !response.data.isEmpty else {
            throw ModbusTransportError.invalidResponse
        }
        return response.data[0]
    }

    // MARK: - Write Operations

    /// FC05: Write Single Coil
    func writeSingleCoil(unitID: UInt8, address: UInt16, value: Bool) async throws {
        let coilValue: UInt16 = value ? 0xFF00 : 0x0000
        let data: [UInt8] = [
            UInt8((address >> 8) & 0xFF), UInt8(address & 0xFF),
            UInt8((coilValue >> 8) & 0xFF), UInt8(coilValue & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x05, data: data)
        try checkException(response)
    }

    /// FC06: Write Single Register
    func writeSingleRegister(unitID: UInt8, address: UInt16, value: UInt16) async throws {
        let data: [UInt8] = [
            UInt8((address >> 8) & 0xFF), UInt8(address & 0xFF),
            UInt8((value >> 8) & 0xFF), UInt8(value & 0xFF)
        ]
        let response = try await sendWithRetry(unitID: unitID, fc: 0x06, data: data)
        try checkException(response)
    }

    /// FC0F: Write Multiple Coils
    func writeMultipleCoils(unitID: UInt8, startAddress: UInt16, values: [Bool]) async throws {
        let quantity = UInt16(values.count)
        let byteCount = UInt8((values.count + 7) / 8)
        var coilBytes = [UInt8](repeating: 0, count: Int(byteCount))
        for (i, val) in values.enumerated() {
            if val {
                coilBytes[i / 8] |= UInt8(1 << (i % 8))
            }
        }
        var data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF),
            byteCount
        ]
        data.append(contentsOf: coilBytes)
        let response = try await sendWithRetry(unitID: unitID, fc: 0x0F, data: data)
        try checkException(response)
    }

    /// FC10: Write Multiple Registers
    func writeMultipleRegisters(unitID: UInt8, startAddress: UInt16, values: [UInt16]) async throws {
        let quantity = UInt16(values.count)
        let byteCount = UInt8(values.count * 2)
        var data: [UInt8] = [
            UInt8((startAddress >> 8) & 0xFF), UInt8(startAddress & 0xFF),
            UInt8((quantity >> 8) & 0xFF), UInt8(quantity & 0xFF),
            byteCount
        ]
        for value in values {
            data.append(UInt8((value >> 8) & 0xFF))
            data.append(UInt8(value & 0xFF))
        }
        let response = try await sendWithRetry(unitID: unitID, fc: 0x10, data: data)
        try checkException(response)
    }

    // MARK: - Frame Log

    func clearLog() {
        frameLog = []
    }

    // MARK: - Private

    private func sendWithRetry(unitID: UInt8, fc: UInt8, data: [UInt8]) async throws -> ModbusResponse {
        var lastError: Error?
        for attempt in 0...(retries) {
            do {
                return try await transport.sendRequest(unitID: unitID, functionCode: fc, data: data, timeout: timeout)
            } catch {
                lastError = error
                if attempt < retries {
                    // Brief delay before retry
                    try await Task.sleep(nanoseconds: 100_000_000)
                }
            }
        }
        throw lastError!
    }

    private func checkException(_ response: ModbusResponse) throws {
        if response.functionCode & 0x80 != 0 {
            let exCode = response.data.first ?? 0
            throw ModbusException(functionCode: response.functionCode, exceptionCode: exCode)
        }
    }

    private func parseCoilResponse(_ data: [UInt8], quantity: Int) -> [Bool] {
        guard !data.isEmpty else { return [] }
        let byteCount = Int(data[0])
        var coils: [Bool] = []
        for i in 0..<min(byteCount, data.count - 1) {
            let byte = data[i + 1]
            for bit in 0..<8 {
                if coils.count >= quantity { break }
                coils.append(byte & UInt8(1 << bit) != 0)
            }
        }
        return coils
    }

    private func parseRegisterResponse(_ data: [UInt8], startAddress: UInt16) -> [RegisterValue] {
        guard !data.isEmpty else { return [] }
        let byteCount = Int(data[0])
        var registers: [RegisterValue] = []
        var offset = 1
        var regIndex: UInt16 = 0
        while offset + 1 < min(byteCount + 1, data.count) {
            let value = (UInt16(data[offset]) << 8) | UInt16(data[offset + 1])
            registers.append(RegisterValue(
                address: startAddress + regIndex,
                rawValue: value,
                timestamp: Date()
            ))
            regIndex += 1
            offset += 2
        }
        return registers
    }

    private func installFrameLogging() {
        if let rtu = transport as? ModbusSerialRTUTransport {
            rtu.onFrameSent = { [weak self] bytes in
                self?.logFrame(bytes, direction: .tx, isRTU: true)
            }
            rtu.onFrameReceived = { [weak self] bytes in
                self?.logFrame(bytes, direction: .rx, isRTU: true)
            }
        } else if let ascii = transport as? ModbusSerialASCIITransport {
            ascii.onFrameSent = { [weak self] bytes in
                self?.logFrame(bytes, direction: .tx, isRTU: false)
            }
            ascii.onFrameReceived = { [weak self] bytes in
                self?.logFrame(bytes, direction: .rx, isRTU: false)
            }
        }
        #if os(macOS)
        if let tcp = transport as? ModbusTCPTransport {
            tcp.onFrameSent = { [weak self] bytes in
                self?.logTCPFrame(bytes, direction: .tx)
            }
            tcp.onFrameReceived = { [weak self] bytes in
                self?.logTCPFrame(bytes, direction: .rx)
            }
        }
        #endif
    }

    private func logFrame(_ bytes: [UInt8], direction: DataDirection, isRTU: Bool) {
        guard bytes.count >= 4 else { return }

        let unitID = bytes[isRTU ? 0 : 1] // ASCII: skip ':' if raw bytes include it
        let fc: UInt8
        let pduData: [UInt8]

        if isRTU {
            fc = bytes[1]
            pduData = Array(bytes[2..<(bytes.count - 2)])
        } else {
            // ASCII frame as text bytes — parse from hex
            if let text = String(data: Data(bytes), encoding: .utf8),
               text.hasPrefix(":") {
                let hexStr = String(text.dropFirst().trimmingCharacters(in: .whitespacesAndNewlines))
                guard let decoded = hexDecodeForLog(hexStr), decoded.count >= 2 else { return }
                let s = decoded[0]
                let f = decoded[1]
                let pd = decoded.count > 2 ? Array(decoded[2..<(decoded.count - 1)]) : []
                let isResp = ModbusPDU.isLikelyResponse(functionCode: f, pduData: pd)
                let fields = ModbusPDU.parsePDUFields(unitID: s, functionCode: f, pduData: pd, isResponse: isResp)
                let color: ANSIHighlight = f & 0x80 != 0 ? .yellow : (isResp ? .green : .cyan)
                let summary = "[\(s)] \(ModbusPDU.functionCodeName(f)) \(isResp ? "Response" : "Request")"
                appendLogEntry(ModbusFrameLogEntry(timestamp: Date(), direction: direction, rawBytes: bytes, summary: summary, fields: fields, color: color))
                return
            }
            return
        }

        let isResponse = ModbusPDU.isLikelyResponse(functionCode: fc, pduData: pduData)
        let fields = ModbusPDU.parsePDUFields(unitID: unitID, functionCode: fc, pduData: pduData, isResponse: isResponse)
        let color: ANSIHighlight
        if fc & 0x80 != 0 {
            color = .yellow
        } else if isResponse {
            color = .green
        } else {
            color = .cyan
        }
        let summary = "[\(unitID)] \(ModbusPDU.functionCodeName(fc)) \(isResponse ? "Response" : "Request")"
        appendLogEntry(ModbusFrameLogEntry(timestamp: Date(), direction: direction, rawBytes: bytes, summary: summary, fields: fields, color: color))
    }

    private func logTCPFrame(_ bytes: [UInt8], direction: DataDirection) {
        guard bytes.count >= 8 else { return }

        let transactionID = (UInt16(bytes[0]) << 8) | UInt16(bytes[1])
        let unitID = bytes[6]
        let fc = bytes[7]
        let pduData = bytes.count > 8 ? Array(bytes[8...]) : []
        let isResponse = ModbusPDU.isLikelyResponse(functionCode: fc, pduData: pduData)

        var fields = [DecodedField(name: "Transaction ID", value: String(format: "0x%04X", transactionID), color: .gray)]
        fields.append(contentsOf: ModbusPDU.parsePDUFields(unitID: unitID, functionCode: fc, pduData: pduData, isResponse: isResponse))

        let color: ANSIHighlight = fc & 0x80 != 0 ? .yellow : (isResponse ? .green : .cyan)
        let summary = "[\(unitID)] \(ModbusPDU.functionCodeName(fc)) \(isResponse ? "Response" : "Request")"
        appendLogEntry(ModbusFrameLogEntry(timestamp: Date(), direction: direction, rawBytes: bytes, summary: summary, fields: fields, color: color))
    }

    private func appendLogEntry(_ entry: ModbusFrameLogEntry) {
        frameLog.append(entry)
        if frameLog.count > maxLogEntries {
            frameLog.removeFirst(frameLog.count - maxLogEntries)
        }
    }

    private func hexDecodeForLog(_ hex: String) -> [UInt8]? {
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
}
