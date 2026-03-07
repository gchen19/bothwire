import XCTest
@testable import MacTerm

final class ModbusDecoderTests: XCTestCase {

    // MARK: - CRC16 Tests

    func testCRC16KnownVector() {
        // Modbus spec example: unit=0x11, FC=03, start=0x006B, qty=3
        // CRC16 value: 0x8776, wire order (little-endian): 0x76, 0x87
        let data: [UInt8] = [0x11, 0x03, 0x00, 0x6B, 0x00, 0x03]
        let crc = ModbusPDU.crc16(data)
        XCTAssertEqual(crc, 0x8776, "CRC16 should match Modbus spec example")
        // Verify wire order bytes (little-endian)
        let lo = UInt8(crc & 0xFF)
        let hi = UInt8((crc >> 8) & 0xFF)
        XCTAssertEqual(lo, 0x76)
        XCTAssertEqual(hi, 0x87)
    }

    func testCRC16EmptyData() {
        let crc = ModbusPDU.crc16([])
        XCTAssertEqual(crc, 0xFFFF, "CRC of empty data should be initial value 0xFFFF")
    }

    func testCRC16SingleByte() {
        let crc = ModbusPDU.crc16([0x01])
        XCTAssertNotEqual(crc, 0xFFFF, "CRC of single byte should differ from initial")
    }

    func testCRC16SimpleRequest() {
        // unit=1, FC=01 (Read Coils), start=0x0000, qty=0x000A
        let data: [UInt8] = [0x01, 0x01, 0x00, 0x00, 0x00, 0x0A]
        let crc = ModbusPDU.crc16(data)
        // Verify CRC appended to frame validates
        var frame = data
        frame.append(UInt8(crc & 0xFF))
        frame.append(UInt8((crc >> 8) & 0xFF))
        let checkCRC = ModbusPDU.crc16(Array(frame[0..<6]))
        let receivedCRC = UInt16(frame[6]) | (UInt16(frame[7]) << 8)
        XCTAssertEqual(checkCRC, receivedCRC)
    }

    // MARK: - LRC Tests

    func testLRCKnownVector() {
        // unit=1, FC=03, start=0x006B, qty=3
        let data: [UInt8] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]
        let lrc = ModbusPDU.lrc(data)
        XCTAssertEqual(lrc, 0x8E, "LRC should match known value 0x8E")
    }

    func testLRCZeroData() {
        let lrc = ModbusPDU.lrc([0x00])
        XCTAssertEqual(lrc, 0x00, "LRC of single zero byte should be 0")
    }

    func testLRCValidation() {
        // Data + LRC should sum to 0 (mod 256)
        let data: [UInt8] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]
        let lrc = ModbusPDU.lrc(data)
        var sum: UInt8 = 0
        for b in data { sum &+= b }
        sum &+= lrc
        XCTAssertEqual(sum, 0, "Data + LRC should sum to zero")
    }

    // MARK: - Function Code Name Tests

    func testFunctionCodeNames() {
        XCTAssertEqual(ModbusPDU.functionCodeName(0x01), "Read Coils")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x02), "Read Discrete Inputs")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x03), "Read Holding Registers")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x04), "Read Input Registers")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x05), "Write Single Coil")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x06), "Write Single Register")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x07), "Read Exception Status")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x0F), "Write Multiple Coils")
        XCTAssertEqual(ModbusPDU.functionCodeName(0x10), "Write Multiple Registers")
    }

    func testFunctionCodeNameUnknown() {
        let name = ModbusPDU.functionCodeName(0x2B)
        XCTAssertTrue(name.contains("Unknown"), "Unknown FC should say Unknown")
        XCTAssertTrue(name.contains("0x2B"))
    }

    func testExceptionFunctionCodeName() {
        let name = ModbusPDU.functionCodeName(0x83)
        XCTAssertTrue(name.contains("Read Holding Registers"))
        XCTAssertTrue(name.contains("Exception"))
    }

    // MARK: - Exception Code Name Tests

    func testExceptionCodeNames() {
        XCTAssertEqual(ModbusPDU.exceptionCodeName(0x01), "Illegal Function")
        XCTAssertEqual(ModbusPDU.exceptionCodeName(0x02), "Illegal Data Address")
        XCTAssertEqual(ModbusPDU.exceptionCodeName(0x03), "Illegal Data Value")
        XCTAssertEqual(ModbusPDU.exceptionCodeName(0x04), "Server Device Failure")
    }

    func testExceptionCodeNameUnknown() {
        let name = ModbusPDU.exceptionCodeName(0xFF)
        XCTAssertTrue(name.contains("Unknown"))
    }

    // MARK: - RTU Decoder Tests

    func testRTUValidFC03Request() {
        let decoder = ModbusRTUDecoder()
        // unit=1, FC=03, start=0x006B, qty=3
        var frame: [UInt8] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]
        let crc = ModbusPDU.crc16(frame)
        frame.append(UInt8(crc & 0xFF))
        frame.append(UInt8((crc >> 8) & 0xFF))

        let messages = decoder.decodeImmediate(Data(frame), direction: .tx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .cyan, "Request should be cyan")
        XCTAssertTrue(messages[0].summary.contains("Read Holding Registers"))
        XCTAssertTrue(messages[0].summary.contains("Request"))
        XCTAssertFalse(messages[0].summary.contains("CRC ERROR"))
    }

    func testRTUValidFC03Response() {
        let decoder = ModbusRTUDecoder()
        // unit=1, FC=03, byte_count=6, reg0=0x0064, reg1=0x0065, reg2=0x0066
        var frame: [UInt8] = [0x01, 0x03, 0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]
        let crc = ModbusPDU.crc16(frame)
        frame.append(UInt8(crc & 0xFF))
        frame.append(UInt8((crc >> 8) & 0xFF))

        let messages = decoder.decodeImmediate(Data(frame), direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .green, "Response should be green")
        XCTAssertTrue(messages[0].summary.contains("Response"))

        // Check register values are parsed
        let regFields = messages[0].fields.filter { $0.name.hasPrefix("Register") }
        XCTAssertEqual(regFields.count, 3)
    }

    func testRTUExceptionResponse() {
        let decoder = ModbusRTUDecoder()
        // unit=1, FC=0x83 (exception for FC03), exception code=0x02 (Illegal Data Address)
        var frame: [UInt8] = [0x01, 0x83, 0x02]
        let crc = ModbusPDU.crc16(frame)
        frame.append(UInt8(crc & 0xFF))
        frame.append(UInt8((crc >> 8) & 0xFF))

        let messages = decoder.decodeImmediate(Data(frame), direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .yellow, "Exception should be yellow")
        XCTAssertTrue(messages[0].summary.contains("Exception"))

        let excField = messages[0].fields.first { $0.name == "Exception Code" }
        XCTAssertNotNil(excField)
        XCTAssertTrue(excField!.value.contains("Illegal Data Address"))
    }

    func testRTUCRCError() {
        let decoder = ModbusRTUDecoder()
        // Valid structure but bad CRC
        let frame: [UInt8] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03, 0xFF, 0xFF]

        let messages = decoder.decodeImmediate(Data(frame), direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red, "CRC error should be red")
        XCTAssertTrue(messages[0].summary.contains("CRC ERROR"))
    }

    func testRTUIncompleteFrame() {
        let decoder = ModbusRTUDecoder()
        // Only 3 bytes — less than minimum 4
        let data = Data([0x01, 0x03, 0x00])

        let messages = decoder.decodeImmediate(data, direction: .rx)
        XCTAssertEqual(messages.count, 0, "Incomplete frame should produce no messages")
    }

    func testRTUTwoFramesInSequence() {
        let decoder = ModbusRTUDecoder()

        // Frame 1: FC01 Read Coils request
        var frame1: [UInt8] = [0x01, 0x01, 0x00, 0x00, 0x00, 0x0A]
        let crc1 = ModbusPDU.crc16(frame1)
        frame1.append(UInt8(crc1 & 0xFF))
        frame1.append(UInt8((crc1 >> 8) & 0xFF))

        // Frame 2: FC05 Write Single Coil
        var frame2: [UInt8] = [0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]
        let crc2 = ModbusPDU.crc16(frame2)
        frame2.append(UInt8(crc2 & 0xFF))
        frame2.append(UInt8((crc2 >> 8) & 0xFF))

        let messages1 = decoder.decodeImmediate(Data(frame1), direction: .tx)
        let messages2 = decoder.decodeImmediate(Data(frame2), direction: .tx)

        XCTAssertEqual(messages1.count + messages2.count, 2)
    }

    func testRTUReset() {
        let decoder = ModbusRTUDecoder()
        // Partially fill buffer via decode (won't fire timer in test)
        _ = decoder.decode(Data([0x01, 0x03]), direction: .rx)
        decoder.reset()
        // After reset, decoding a valid frame should work
        var frame: [UInt8] = [0x01, 0x01, 0x00, 0x00, 0x00, 0x0A]
        let crc = ModbusPDU.crc16(frame)
        frame.append(UInt8(crc & 0xFF))
        frame.append(UInt8((crc >> 8) & 0xFF))
        let messages = decoder.decodeImmediate(Data(frame), direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    // MARK: - ASCII Decoder Tests

    func testASCIIValidFrame() {
        let decoder = ModbusASCIIDecoder()
        // :0103006B00038E\r\n
        // unit=1, FC=03, start=0x006B, qty=3, LRC=0x8E
        let frame = ":0103006B00038E\r\n"
        let data = frame.data(using: .utf8)!

        let messages = decoder.decode(data, direction: .tx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertTrue(messages[0].summary.contains("Read Holding Registers"))
        XCTAssertTrue(messages[0].summary.contains("Request"))
        XCTAssertFalse(messages[0].summary.contains("LRC ERROR"))
        XCTAssertEqual(messages[0].color, .cyan, "Request should be cyan")
    }

    func testASCIILRCError() {
        let decoder = ModbusASCIIDecoder()
        // Valid frame with bad LRC (FF instead of correct)
        let frame = ":0103006B0003FF\r\n"
        let data = frame.data(using: .utf8)!

        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .red, "LRC error should be red")
        XCTAssertTrue(messages[0].summary.contains("LRC ERROR"))
    }

    func testASCIIIncompleteFrame() {
        let decoder = ModbusASCIIDecoder()
        // No CRLF — should stay buffered
        let data = ":0103006B00038E".data(using: .utf8)!

        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 0, "Incomplete frame should produce no messages")
    }

    func testASCIIMultipleFrames() {
        let decoder = ModbusASCIIDecoder()
        // Two frames in one chunk
        // Frame 1: FC03 request
        // Frame 2: FC05 Write Single Coil, addr=0x000A, value=0xFF00
        let lrc2 = ModbusPDU.lrc([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00])
        let frame = ":0103006B00038E\r\n:\(formatHex([0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00, lrc2]))\r\n"
        let data = frame.data(using: .utf8)!

        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 2)
    }

    func testASCIINonModbusLinesIgnored() {
        let decoder = ModbusASCIIDecoder()
        // Lines without : prefix should be ignored
        let data = "Hello World\r\nNot a Modbus frame\r\n".data(using: .utf8)!

        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 0, "Non-Modbus lines should be ignored")
    }

    func testASCIIColorize() {
        let decoder = ModbusASCIIDecoder()
        let frame = ":0103006B00038E\r\n"
        let data = frame.data(using: .utf8)!

        let colorized = decoder.colorize(data, direction: .tx)
        XCTAssertNotNil(colorized)
        let text = String(data: colorized!, encoding: .utf8)!
        XCTAssertTrue(text.contains("\u{1B}["), "Should contain ANSI escape codes")
    }

    func testASCIIReset() {
        let decoder = ModbusASCIIDecoder()
        // Buffer partial data
        _ = decoder.decode(":0103006B00038E".data(using: .utf8)!, direction: .rx)
        decoder.reset()
        // After reset, a new complete frame should work
        let messages = decoder.decode(":0103006B00038E\r\n".data(using: .utf8)!, direction: .rx)
        XCTAssertEqual(messages.count, 1)
    }

    func testASCIIExceptionResponse() {
        let decoder = ModbusASCIIDecoder()
        // unit=1, FC=0x83 (exception), code=0x02
        let bytes: [UInt8] = [0x01, 0x83, 0x02]
        let lrc = ModbusPDU.lrc(bytes)
        let frame = ":\(formatHex(bytes + [lrc]))\r\n"
        let data = frame.data(using: .utf8)!

        let messages = decoder.decode(data, direction: .rx)
        XCTAssertEqual(messages.count, 1)
        XCTAssertEqual(messages[0].color, .yellow, "Exception should be yellow")
        XCTAssertTrue(messages[0].summary.contains("Exception"))
    }

    // MARK: - PDU Parsing Tests

    func testFC01RequestParsing() {
        let pduData: [UInt8] = [0x00, 0x13, 0x00, 0x25]  // start=19, qty=37
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x01, pduData: pduData, isResponse: false)

        let startField = fields.first { $0.name == "Start Address" }
        XCTAssertNotNil(startField)
        XCTAssertTrue(startField!.value.contains("19"))

        let qtyField = fields.first { $0.name == "Quantity" }
        XCTAssertNotNil(qtyField)
        XCTAssertTrue(qtyField!.value.contains("37"))
    }

    func testFC01ResponseParsing() {
        let pduData: [UInt8] = [0x05, 0xCD, 0x6B, 0xB2, 0x0E, 0x1B]  // byte_count=5, 5 status bytes
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x01, pduData: pduData, isResponse: true)

        let byteCountField = fields.first { $0.name == "Byte Count" }
        XCTAssertNotNil(byteCountField)
        XCTAssertTrue(byteCountField!.value.contains("5"))

        let statusField = fields.first { $0.name == "Status Bytes" }
        XCTAssertNotNil(statusField)
    }

    func testFC03RequestParsing() {
        let pduData: [UInt8] = [0x00, 0x6B, 0x00, 0x03]  // start=107, qty=3
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x03, pduData: pduData, isResponse: false)

        let startField = fields.first { $0.name == "Start Address" }
        XCTAssertNotNil(startField)
        XCTAssertTrue(startField!.value.contains("107"))

        let qtyField = fields.first { $0.name == "Quantity" }
        XCTAssertNotNil(qtyField)
        XCTAssertTrue(qtyField!.value.contains("3"))
    }

    func testFC03ResponseParsing() {
        let pduData: [UInt8] = [0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]  // byte_count=6, 3 registers
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x03, pduData: pduData, isResponse: true)

        let byteCountField = fields.first { $0.name == "Byte Count" }
        XCTAssertNotNil(byteCountField)
        XCTAssertTrue(byteCountField!.value.contains("6"))

        let regFields = fields.filter { $0.name.hasPrefix("Register") }
        XCTAssertEqual(regFields.count, 3)
        XCTAssertTrue(regFields[0].value.contains("100"))  // 0x0064 = 100
        XCTAssertTrue(regFields[1].value.contains("101"))  // 0x0065 = 101
        XCTAssertTrue(regFields[2].value.contains("102"))  // 0x0066 = 102
    }

    func testFC05WriteSingleCoilParsing() {
        // ON
        let pduDataOn: [UInt8] = [0x00, 0x0A, 0xFF, 0x00]  // addr=10, value=ON
        let fieldsOn = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x05, pduData: pduDataOn, isResponse: false)

        let addrField = fieldsOn.first { $0.name == "Coil Address" }
        XCTAssertNotNil(addrField)
        XCTAssertTrue(addrField!.value.contains("10"))

        let valueField = fieldsOn.first { $0.name == "Value" }
        XCTAssertNotNil(valueField)
        XCTAssertTrue(valueField!.value.contains("ON"))

        // OFF
        let pduDataOff: [UInt8] = [0x00, 0x0A, 0x00, 0x00]
        let fieldsOff = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x05, pduData: pduDataOff, isResponse: false)
        let valueFieldOff = fieldsOff.first { $0.name == "Value" }
        XCTAssertTrue(valueFieldOff!.value.contains("OFF"))
    }

    func testFC06WriteSingleRegisterParsing() {
        let pduData: [UInt8] = [0x00, 0x01, 0x00, 0x03]  // addr=1, value=3
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x06, pduData: pduData, isResponse: false)

        let addrField = fields.first { $0.name == "Register Address" }
        XCTAssertNotNil(addrField)
        XCTAssertTrue(addrField!.value.contains("1"))

        let valueField = fields.first { $0.name == "Value" }
        XCTAssertNotNil(valueField)
        XCTAssertTrue(valueField!.value.contains("3"))
    }

    func testFC10WriteMultipleRegistersParsing() {
        // Request: start=0x0001, qty=2, byte_count=4, reg0=0x000A, reg1=0x0102
        let pduData: [UInt8] = [0x00, 0x01, 0x00, 0x02, 0x04, 0x00, 0x0A, 0x01, 0x02]
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x10, pduData: pduData, isResponse: false)

        let startField = fields.first { $0.name == "Start Address" }
        XCTAssertNotNil(startField)
        XCTAssertTrue(startField!.value.contains("1"))

        let qtyField = fields.first { $0.name == "Quantity" }
        XCTAssertNotNil(qtyField)
        XCTAssertTrue(qtyField!.value.contains("2"))

        let byteCountField = fields.first { $0.name == "Byte Count" }
        XCTAssertNotNil(byteCountField)

        let regFields = fields.filter { $0.name.hasPrefix("Register") }
        XCTAssertEqual(regFields.count, 2)
        XCTAssertTrue(regFields[0].value.contains("10"))   // 0x000A = 10
        XCTAssertTrue(regFields[1].value.contains("258"))  // 0x0102 = 258
    }

    func testFC10WriteMultipleRegistersResponseParsing() {
        // Response: start=0x0001, qty=2 (4 bytes, no byte count/data)
        let pduData: [UInt8] = [0x00, 0x01, 0x00, 0x02]
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x10, pduData: pduData, isResponse: true)

        let startField = fields.first { $0.name == "Start Address" }
        XCTAssertNotNil(startField)

        let qtyField = fields.first { $0.name == "Quantity" }
        XCTAssertNotNil(qtyField)

        // Should NOT have byte count or register data
        let byteCountField = fields.first { $0.name == "Byte Count" }
        XCTAssertNil(byteCountField)
    }

    func testExceptionResponseParsing() {
        let pduData: [UInt8] = [0x02]  // Illegal Data Address
        let fields = ModbusPDU.parsePDUFields(unitID: 1, functionCode: 0x83, pduData: pduData, isResponse: true)

        let excField = fields.first { $0.name == "Exception Code" }
        XCTAssertNotNil(excField)
        XCTAssertTrue(excField!.value.contains("Illegal Data Address"))
    }

    // MARK: - Request/Response Heuristic Tests

    func testIsLikelyResponseFC03Request() {
        let pduData: [UInt8] = [0x00, 0x6B, 0x00, 0x03]  // 4 bytes = request
        XCTAssertFalse(ModbusPDU.isLikelyResponse(functionCode: 0x03, pduData: pduData))
    }

    func testIsLikelyResponseFC03Response() {
        let pduData: [UInt8] = [0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]  // byte_count + data
        XCTAssertTrue(ModbusPDU.isLikelyResponse(functionCode: 0x03, pduData: pduData))
    }

    func testIsLikelyResponseException() {
        XCTAssertTrue(ModbusPDU.isLikelyResponse(functionCode: 0x83, pduData: [0x02]))
    }

    func testIsLikelyResponseFC10Request() {
        // Request has byte count + data (more than 4 bytes)
        let pduData: [UInt8] = [0x00, 0x01, 0x00, 0x02, 0x04, 0x00, 0x0A, 0x01, 0x02]
        XCTAssertFalse(ModbusPDU.isLikelyResponse(functionCode: 0x10, pduData: pduData))
    }

    func testIsLikelyResponseFC10Response() {
        // Response is exactly 4 bytes (start addr + qty)
        let pduData: [UInt8] = [0x00, 0x01, 0x00, 0x02]
        XCTAssertTrue(ModbusPDU.isLikelyResponse(functionCode: 0x10, pduData: pduData))
    }

    // MARK: - Helpers

    private func formatHex(_ bytes: [UInt8]) -> String {
        return bytes.map { String(format: "%02X", $0) }.joined()
    }
}
