import Foundation

/// Shared Modbus utilities used by both RTU and ASCII decoders.
struct ModbusPDU {

    // MARK: - CRC16

    /// Modbus CRC16: polynomial 0xA001, init 0xFFFF, reflected, little-endian result.
    static func crc16(_ data: [UInt8]) -> UInt16 {
        var crc: UInt16 = 0xFFFF
        for byte in data {
            crc ^= UInt16(byte)
            for _ in 0..<8 {
                if crc & 0x0001 != 0 {
                    crc = (crc >> 1) ^ 0xA001
                } else {
                    crc >>= 1
                }
            }
        }
        return crc
    }

    // MARK: - LRC

    /// Modbus ASCII LRC: two's complement of sum of bytes.
    static func lrc(_ data: [UInt8]) -> UInt8 {
        var sum: UInt8 = 0
        for byte in data {
            sum &+= byte
        }
        return (~sum) &+ 1
    }

    // MARK: - Function Code Names

    private static let functionCodeNames: [UInt8: String] = [
        0x01: "Read Coils",
        0x02: "Read Discrete Inputs",
        0x03: "Read Holding Registers",
        0x04: "Read Input Registers",
        0x05: "Write Single Coil",
        0x06: "Write Single Register",
        0x07: "Read Exception Status",
        0x0F: "Write Multiple Coils",
        0x10: "Write Multiple Registers",
    ]

    static func functionCodeName(_ fc: UInt8) -> String {
        // Strip exception bit for lookup
        let baseFc = fc & 0x7F
        if let name = functionCodeNames[baseFc] {
            return fc & 0x80 != 0 ? "\(name) (Exception)" : name
        }
        return String(format: "Unknown (0x%02X)", fc)
    }

    // MARK: - Exception Code Names

    private static let exceptionCodeNames: [UInt8: String] = [
        0x01: "Illegal Function",
        0x02: "Illegal Data Address",
        0x03: "Illegal Data Value",
        0x04: "Slave Device Failure",
        0x05: "Acknowledge",
        0x06: "Slave Device Busy",
        0x08: "Memory Parity Error",
        0x0A: "Gateway Path Unavailable",
        0x0B: "Gateway Target Device Failed to Respond",
    ]

    static func exceptionCodeName(_ code: UInt8) -> String {
        return exceptionCodeNames[code] ?? String(format: "Unknown (0x%02X)", code)
    }

    // MARK: - PDU Field Parsing

    /// Parse PDU fields into DecodedField array.
    /// `pduData` is everything after slave address and function code.
    static func parsePDUFields(slave: UInt8, functionCode: UInt8, pduData: [UInt8], isResponse: Bool) -> [DecodedField] {
        var fields: [DecodedField] = []

        fields.append(DecodedField(name: "Slave Address", value: String(format: "%d (0x%02X)", slave, slave), color: .magenta))
        fields.append(DecodedField(name: "Function Code", value: "\(functionCodeName(functionCode)) (0x\(String(format: "%02X", functionCode)))", color: .cyan))

        // Exception response
        if functionCode & 0x80 != 0 {
            if let exCode = pduData.first {
                fields.append(DecodedField(name: "Exception Code", value: "\(exceptionCodeName(exCode)) (0x\(String(format: "%02X", exCode)))", color: .red))
            }
            return fields
        }

        let baseFc = functionCode & 0x7F

        switch baseFc {
        case 0x01, 0x02:
            parseReadCoilsFields(pduData: pduData, isResponse: isResponse, fields: &fields)

        case 0x03, 0x04:
            parseReadRegistersFields(pduData: pduData, isResponse: isResponse, fields: &fields)

        case 0x05:
            parseWriteSingleCoilFields(pduData: pduData, fields: &fields)

        case 0x06:
            parseWriteSingleRegisterFields(pduData: pduData, fields: &fields)

        case 0x07:
            if isResponse && !pduData.isEmpty {
                let binary = String(pduData[0], radix: 2)
                let padded = String(repeating: "0", count: max(0, 8 - binary.count)) + binary
                fields.append(DecodedField(name: "Exception Status", value: "0b\(padded) (0x\(String(format: "%02X", pduData[0])))", color: nil))
            }

        case 0x0F:
            parseWriteMultipleCoilsFields(pduData: pduData, isResponse: isResponse, fields: &fields)

        case 0x10:
            parseWriteMultipleRegistersFields(pduData: pduData, isResponse: isResponse, fields: &fields)

        default:
            if !pduData.isEmpty {
                fields.append(DecodedField(name: "Data", value: pduData.map { String(format: "%02X", $0) }.joined(separator: " "), color: nil))
            }
        }

        return fields
    }

    // MARK: - Request/Response Heuristic

    /// Determine if a PDU is likely a response based on function code and data length.
    static func isLikelyResponse(functionCode: UInt8, pduData: [UInt8]) -> Bool {
        // Exception responses are always responses
        if functionCode & 0x80 != 0 { return true }

        let baseFc = functionCode & 0x7F
        switch baseFc {
        case 0x01, 0x02, 0x03, 0x04:
            // Request: 4 bytes (start addr + quantity)
            // Response: byte count + data (first byte is byte count)
            if pduData.count == 4 { return false }  // request
            if !pduData.isEmpty && pduData.count >= 2 {
                // Response has byte count as first byte; check if it matches remaining data
                let byteCount = Int(pduData[0])
                if byteCount == pduData.count - 1 { return true }
            }
            return pduData.count != 4

        case 0x05, 0x06:
            // Request and response are identical echoes — default to request
            return false

        case 0x07:
            // Response only (1 byte status)
            return true

        case 0x0F, 0x10:
            // Request: start addr (2) + quantity (2) + byte count (1) + data
            // Response: start addr (2) + quantity (2) — exactly 4 bytes
            return pduData.count == 4

        default:
            return false
        }
    }

    // MARK: - Private Parsing Helpers

    private static func parseReadCoilsFields(pduData: [UInt8], isResponse: Bool, fields: inout [DecodedField]) {
        if !isResponse && pduData.count >= 4 {
            // Request: start address (2 bytes) + quantity (2 bytes)
            let startAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
            let quantity = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
            fields.append(DecodedField(name: "Start Address", value: String(format: "%d (0x%04X)", startAddr, startAddr), color: nil))
            fields.append(DecodedField(name: "Quantity", value: "\(quantity)", color: nil))
        } else if isResponse && !pduData.isEmpty {
            // Response: byte count (1 byte) + coil status bytes
            let byteCount = pduData[0]
            fields.append(DecodedField(name: "Byte Count", value: "\(byteCount)", color: nil))
            if pduData.count > 1 {
                let statusBytes = Array(pduData[1...])
                let hexStr = statusBytes.map { String(format: "%02X", $0) }.joined(separator: " ")
                fields.append(DecodedField(name: "Status Bytes", value: hexStr, color: nil))
            }
        }
    }

    private static func parseReadRegistersFields(pduData: [UInt8], isResponse: Bool, fields: inout [DecodedField]) {
        if !isResponse && pduData.count >= 4 {
            // Request: start address (2 bytes) + quantity (2 bytes)
            let startAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
            let quantity = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
            fields.append(DecodedField(name: "Start Address", value: String(format: "%d (0x%04X)", startAddr, startAddr), color: nil))
            fields.append(DecodedField(name: "Quantity", value: "\(quantity)", color: nil))
        } else if isResponse && !pduData.isEmpty {
            // Response: byte count (1 byte) + register values (2 bytes each)
            let byteCount = pduData[0]
            fields.append(DecodedField(name: "Byte Count", value: "\(byteCount)", color: nil))
            if pduData.count > 1 {
                let regData = Array(pduData[1...])
                var regIndex = 0
                var offset = 0
                while offset + 1 < regData.count {
                    let value = (UInt16(regData[offset]) << 8) | UInt16(regData[offset + 1])
                    fields.append(DecodedField(
                        name: "Register \(regIndex)",
                        value: String(format: "0x%04X (%d)", value, value),
                        color: nil
                    ))
                    regIndex += 1
                    offset += 2
                }
            }
        }
    }

    private static func parseWriteSingleCoilFields(pduData: [UInt8], fields: inout [DecodedField]) {
        guard pduData.count >= 4 else { return }
        let coilAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
        let value = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
        fields.append(DecodedField(name: "Coil Address", value: String(format: "%d (0x%04X)", coilAddr, coilAddr), color: nil))
        fields.append(DecodedField(name: "Value", value: value == 0xFF00 ? "ON (0xFF00)" : "OFF (0x0000)", color: nil))
    }

    private static func parseWriteSingleRegisterFields(pduData: [UInt8], fields: inout [DecodedField]) {
        guard pduData.count >= 4 else { return }
        let regAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
        let value = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
        fields.append(DecodedField(name: "Register Address", value: String(format: "%d (0x%04X)", regAddr, regAddr), color: nil))
        fields.append(DecodedField(name: "Value", value: String(format: "0x%04X (%d)", value, value), color: nil))
    }

    private static func parseWriteMultipleCoilsFields(pduData: [UInt8], isResponse: Bool, fields: inout [DecodedField]) {
        guard pduData.count >= 4 else { return }
        let startAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
        let quantity = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
        fields.append(DecodedField(name: "Start Address", value: String(format: "%d (0x%04X)", startAddr, startAddr), color: nil))
        fields.append(DecodedField(name: "Quantity", value: "\(quantity)", color: nil))

        if !isResponse && pduData.count > 4 {
            let byteCount = pduData[4]
            fields.append(DecodedField(name: "Byte Count", value: "\(byteCount)", color: nil))
            if pduData.count > 5 {
                let coilData = Array(pduData[5...])
                fields.append(DecodedField(name: "Coil Values", value: coilData.map { String(format: "%02X", $0) }.joined(separator: " "), color: nil))
            }
        }
    }

    private static func parseWriteMultipleRegistersFields(pduData: [UInt8], isResponse: Bool, fields: inout [DecodedField]) {
        guard pduData.count >= 4 else { return }
        let startAddr = (UInt16(pduData[0]) << 8) | UInt16(pduData[1])
        let quantity = (UInt16(pduData[2]) << 8) | UInt16(pduData[3])
        fields.append(DecodedField(name: "Start Address", value: String(format: "%d (0x%04X)", startAddr, startAddr), color: nil))
        fields.append(DecodedField(name: "Quantity", value: "\(quantity)", color: nil))

        if !isResponse && pduData.count > 4 {
            let byteCount = pduData[4]
            fields.append(DecodedField(name: "Byte Count", value: "\(byteCount)", color: nil))
            if pduData.count > 5 {
                let regData = Array(pduData[5...])
                var regIndex = 0
                var offset = 0
                while offset + 1 < regData.count {
                    let value = (UInt16(regData[offset]) << 8) | UInt16(regData[offset + 1])
                    fields.append(DecodedField(
                        name: "Register \(regIndex)",
                        value: String(format: "0x%04X (%d)", value, value),
                        color: nil
                    ))
                    regIndex += 1
                    offset += 2
                }
            }
        }
    }
}
