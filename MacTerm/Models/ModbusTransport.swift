import Foundation

// MARK: - Transport Protocol

/// Response from a Modbus transport layer.
struct ModbusResponse {
    let slaveAddress: UInt8
    let functionCode: UInt8
    let data: [UInt8]
}

/// Errors that can occur during Modbus transport.
enum ModbusTransportError: LocalizedError {
    case timeout
    case crcError(expected: UInt16, received: UInt16)
    case lrcError(expected: UInt8, received: UInt8)
    case frameTooShort(count: Int)
    case notConnected
    case sendFailed(Error)
    case invalidResponse
    case connectionLost

    var errorDescription: String? {
        switch self {
        case .timeout:
            return "Response timeout"
        case .crcError(let expected, let received):
            return String(format: "CRC error: expected 0x%04X, received 0x%04X", expected, received)
        case .lrcError(let expected, let received):
            return String(format: "LRC error: expected 0x%02X, received 0x%02X", expected, received)
        case .frameTooShort(let count):
            return "Frame too short: \(count) bytes"
        case .notConnected:
            return "Transport not connected"
        case .sendFailed(let error):
            return "Send failed: \(error.localizedDescription)"
        case .invalidResponse:
            return "Invalid response frame"
        case .connectionLost:
            return "Connection lost"
        }
    }
}

/// Modbus exception returned by a slave device.
struct ModbusException: LocalizedError {
    let functionCode: UInt8
    let exceptionCode: UInt8

    var errorDescription: String? {
        let fcName = ModbusPDU.functionCodeName(functionCode & 0x7F)
        let exName = ModbusPDU.exceptionCodeName(exceptionCode)
        return "\(fcName): \(exName) (0x\(String(format: "%02X", exceptionCode)))"
    }
}

/// Abstract transport for sending Modbus requests and receiving responses.
protocol ModbusTransport: AnyObject {
    /// Send a Modbus PDU and wait for a response.
    /// - Parameters:
    ///   - slaveAddress: Target slave address (1-247, or 0 for broadcast).
    ///   - functionCode: Modbus function code.
    ///   - data: PDU data (after function code, before checksum).
    ///   - timeout: Response timeout in seconds.
    /// - Returns: The parsed response.
    func sendRequest(slaveAddress: UInt8, functionCode: UInt8, data: [UInt8], timeout: TimeInterval) async throws -> ModbusResponse

    /// Whether the transport is currently connected.
    var isConnected: Bool { get }
}

// MARK: - Serial RTU Transport

/// Modbus RTU transport over a serial connection.
///
/// Frames: [Slave(1)] [FC(1)] [Data(N)] [CRC16(2)]
/// Uses timer-based framing (3.5 character silence = frame boundary).
class ModbusSerialRTUTransport: ModbusTransport {
    private let connection: SerialConnection
    private var responseBuffer = Data()
    private var responseContinuation: CheckedContinuation<ModbusResponse, Error>?
    private var responseTimer: DispatchWorkItem?
    private var timeoutTimer: DispatchWorkItem?
    private let framingDelay: TimeInterval
    private var observerInstalled = false

    /// Callback for logging raw frames (request and response).
    var onFrameSent: (([UInt8]) -> Void)?
    var onFrameReceived: (([UInt8]) -> Void)?

    var isConnected: Bool { connection.isConnected }

    init(connection: SerialConnection, framingDelay: TimeInterval = 0.005) {
        self.connection = connection
        self.framingDelay = framingDelay
    }

    func sendRequest(slaveAddress: UInt8, functionCode: UInt8, data: [UInt8], timeout: TimeInterval) async throws -> ModbusResponse {
        guard connection.isConnected else {
            throw ModbusTransportError.notConnected
        }

        // Build RTU frame: slave + FC + data + CRC16
        var frame: [UInt8] = [slaveAddress, functionCode] + data
        let crc = ModbusPDU.crc16(frame)
        frame.append(UInt8(crc & 0xFF))         // CRC low byte
        frame.append(UInt8((crc >> 8) & 0xFF))  // CRC high byte

        return try await withCheckedThrowingContinuation { continuation in
            self.responseContinuation = continuation
            self.responseBuffer = Data()

            // Install data observer if not already
            installObserver()

            // Send the frame
            do {
                try connection.send(Data(frame))
                onFrameSent?(frame)
            } catch {
                self.responseContinuation = nil
                continuation.resume(throwing: ModbusTransportError.sendFailed(error))
                return
            }

            // Start timeout timer
            let timeoutWork = DispatchWorkItem { [weak self] in
                guard let self = self, self.responseContinuation != nil else { return }
                self.responseTimer?.cancel()
                let cont = self.responseContinuation
                self.responseContinuation = nil
                cont?.resume(throwing: ModbusTransportError.timeout)
            }
            self.timeoutTimer = timeoutWork
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout, execute: timeoutWork)
        }
    }

    // MARK: - Private

    private func installObserver() {
        guard !observerInstalled else { return }
        observerInstalled = true

        connection.dataObservers.append { [weak self] data in
            self?.handleReceivedData(data)
        }
    }

    private func handleReceivedData(_ data: Data) {
        guard responseContinuation != nil else { return }

        responseBuffer.append(data)

        // Reset framing timer — frame complete after silence gap
        responseTimer?.cancel()
        let work = DispatchWorkItem { [weak self] in
            self?.processResponseFrame()
        }
        responseTimer = work
        DispatchQueue.main.asyncAfter(deadline: .now() + framingDelay, execute: work)
    }

    private func processResponseFrame() {
        guard let continuation = responseContinuation else { return }
        responseContinuation = nil
        timeoutTimer?.cancel()

        let bytes = Array(responseBuffer)
        responseBuffer = Data()

        onFrameReceived?(bytes)

        // Minimum RTU frame: slave(1) + FC(1) + CRC(2) = 4 bytes
        guard bytes.count >= 4 else {
            continuation.resume(throwing: ModbusTransportError.frameTooShort(count: bytes.count))
            return
        }

        // Validate CRC
        let payloadBytes = Array(bytes[0..<(bytes.count - 2)])
        let receivedCRC = UInt16(bytes[bytes.count - 2]) | (UInt16(bytes[bytes.count - 1]) << 8)
        let computedCRC = ModbusPDU.crc16(payloadBytes)

        guard receivedCRC == computedCRC else {
            continuation.resume(throwing: ModbusTransportError.crcError(expected: computedCRC, received: receivedCRC))
            return
        }

        let slave = bytes[0]
        let fc = bytes[1]
        let pduData = Array(bytes[2..<(bytes.count - 2)])

        continuation.resume(returning: ModbusResponse(slaveAddress: slave, functionCode: fc, data: pduData))
    }
}

// MARK: - Serial ASCII Transport

/// Modbus ASCII transport over a serial connection.
///
/// Frames: ':' [Hex-encoded: Slave(1) FC(1) Data(N) LRC(1)] CR LF
class ModbusSerialASCIITransport: ModbusTransport {
    private let connection: SerialConnection
    private var responseBuffer = Data()
    private var responseContinuation: CheckedContinuation<ModbusResponse, Error>?
    private var timeoutTimer: DispatchWorkItem?
    private var observerInstalled = false

    var onFrameSent: (([UInt8]) -> Void)?
    var onFrameReceived: (([UInt8]) -> Void)?

    var isConnected: Bool { connection.isConnected }

    init(connection: SerialConnection) {
        self.connection = connection
    }

    func sendRequest(slaveAddress: UInt8, functionCode: UInt8, data: [UInt8], timeout: TimeInterval) async throws -> ModbusResponse {
        guard connection.isConnected else {
            throw ModbusTransportError.notConnected
        }

        // Build ASCII frame: ':' + hex(slave + FC + data + LRC) + CRLF
        var payload: [UInt8] = [slaveAddress, functionCode] + data
        let lrc = ModbusPDU.lrc(payload)
        payload.append(lrc)

        let hexString = payload.map { String(format: "%02X", $0) }.joined()
        let frameString = ":\(hexString)\r\n"

        return try await withCheckedThrowingContinuation { continuation in
            self.responseContinuation = continuation
            self.responseBuffer = Data()

            installObserver()

            do {
                try connection.send(frameString)
                if let frameData = frameString.data(using: .utf8) {
                    onFrameSent?(Array(frameData))
                }
            } catch {
                self.responseContinuation = nil
                continuation.resume(throwing: ModbusTransportError.sendFailed(error))
                return
            }

            let timeoutWork = DispatchWorkItem { [weak self] in
                guard let self = self, self.responseContinuation != nil else { return }
                let cont = self.responseContinuation
                self.responseContinuation = nil
                cont?.resume(throwing: ModbusTransportError.timeout)
            }
            self.timeoutTimer = timeoutWork
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout, execute: timeoutWork)
        }
    }

    // MARK: - Private

    private func installObserver() {
        guard !observerInstalled else { return }
        observerInstalled = true

        connection.dataObservers.append { [weak self] data in
            self?.handleReceivedData(data)
        }
    }

    private func handleReceivedData(_ data: Data) {
        guard responseContinuation != nil else { return }

        responseBuffer.append(data)

        // Check if we have a complete ASCII frame (ends with \r\n or \n)
        guard let text = String(data: responseBuffer, encoding: .utf8) else { return }
        guard text.contains("\n") else { return }

        // Find the first complete line starting with ':'
        let lines = text.components(separatedBy: "\n")
        for line in lines {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.hasPrefix(":") && trimmed.count >= 5 {
                processASCIIFrame(trimmed)
                return
            }
        }
    }

    private func processASCIIFrame(_ line: String) {
        guard let continuation = responseContinuation else { return }
        responseContinuation = nil
        timeoutTimer?.cancel()

        if let frameData = line.data(using: .utf8) {
            onFrameReceived?(Array(frameData))
        }

        let hexString = String(line.dropFirst()) // Remove ':'
        guard let bytes = hexDecode(hexString), bytes.count >= 3 else {
            continuation.resume(throwing: ModbusTransportError.invalidResponse)
            return
        }

        // Validate LRC
        let dataBytes = Array(bytes[0..<(bytes.count - 1)])
        let receivedLRC = bytes.last!
        let computedLRC = ModbusPDU.lrc(dataBytes)

        guard receivedLRC == computedLRC else {
            continuation.resume(throwing: ModbusTransportError.lrcError(expected: computedLRC, received: receivedLRC))
            return
        }

        let slave = bytes[0]
        let fc = bytes[1]
        let pduData = bytes.count > 2 ? Array(bytes[2..<(bytes.count - 1)]) : []

        continuation.resume(returning: ModbusResponse(slaveAddress: slave, functionCode: fc, data: pduData))
    }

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
}

// MARK: - Modbus TCP Transport

/// Modbus TCP transport over a network socket.
///
/// MBAP Header: [Transaction ID(2)] [Protocol ID(2, always 0)] [Length(2)] [Unit ID(1)]
/// Followed by PDU: [FC(1)] [Data(N)]
class ModbusTCPTransport: ModbusTransport {
    private var connection: NWConnectionWrapper?
    private var pendingRequests: [UInt16: CheckedContinuation<ModbusResponse, Error>] = [:]
    private var nextTransactionID: UInt16 = 0
    private var receiveBuffer = Data()

    let host: String
    let port: UInt16

    var onFrameSent: (([UInt8]) -> Void)?
    var onFrameReceived: (([UInt8]) -> Void)?

    var isConnected: Bool { connection?.isConnected ?? false }

    init(host: String, port: UInt16 = 502) {
        self.host = host
        self.port = port
    }

    /// Connect to the Modbus TCP server.
    func connect() async throws {
        let wrapper = NWConnectionWrapper(host: host, port: port)
        wrapper.onDataReceived = { [weak self] data in
            self?.handleReceivedData(data)
        }
        wrapper.onDisconnected = { [weak self] in
            self?.handleDisconnect()
        }
        try await wrapper.connect()
        self.connection = wrapper
    }

    /// Disconnect from the server.
    func disconnect() {
        connection?.disconnect()
        connection = nil
        // Cancel all pending requests
        let pending = pendingRequests
        pendingRequests.removeAll()
        for (_, continuation) in pending {
            continuation.resume(throwing: ModbusTransportError.connectionLost)
        }
    }

    func sendRequest(slaveAddress: UInt8, functionCode: UInt8, data: [UInt8], timeout: TimeInterval) async throws -> ModbusResponse {
        guard let connection = connection, connection.isConnected else {
            throw ModbusTransportError.notConnected
        }

        let transactionID = nextTransactionID
        nextTransactionID &+= 1

        // Build MBAP header + PDU
        let pdu: [UInt8] = [functionCode] + data
        let length = UInt16(pdu.count + 1) // PDU + Unit ID
        var frame: [UInt8] = []
        frame.append(UInt8((transactionID >> 8) & 0xFF))  // Transaction ID high
        frame.append(UInt8(transactionID & 0xFF))          // Transaction ID low
        frame.append(0x00)  // Protocol ID high
        frame.append(0x00)  // Protocol ID low
        frame.append(UInt8((length >> 8) & 0xFF))  // Length high
        frame.append(UInt8(length & 0xFF))          // Length low
        frame.append(slaveAddress)  // Unit ID
        frame.append(contentsOf: pdu)

        return try await withCheckedThrowingContinuation { continuation in
            self.pendingRequests[transactionID] = continuation

            do {
                try connection.send(Data(frame))
                onFrameSent?(frame)
            } catch {
                self.pendingRequests.removeValue(forKey: transactionID)
                continuation.resume(throwing: ModbusTransportError.sendFailed(error))
                return
            }

            // Timeout
            let timeoutWork = DispatchWorkItem { [weak self] in
                if let cont = self?.pendingRequests.removeValue(forKey: transactionID) {
                    cont.resume(throwing: ModbusTransportError.timeout)
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout, execute: timeoutWork)
        }
    }

    // MARK: - Private

    private func handleReceivedData(_ data: Data) {
        receiveBuffer.append(data)

        // Try to parse complete MBAP frames
        while receiveBuffer.count >= 7 {
            // Read MBAP header
            let bytes = Array(receiveBuffer)
            let transactionID = (UInt16(bytes[0]) << 8) | UInt16(bytes[1])
            // bytes[2..3] = protocol ID (ignored)
            let length = Int((UInt16(bytes[4]) << 8) | UInt16(bytes[5]))

            // Check if full frame is available
            let totalLength = 6 + length // MBAP header (6) + length
            guard receiveBuffer.count >= totalLength else { break }

            // Extract frame
            let frameBytes = Array(receiveBuffer[0..<totalLength])
            receiveBuffer = Data(receiveBuffer[totalLength...])

            onFrameReceived?(frameBytes)

            let unitID = bytes[6]
            guard length >= 2 else { continue } // Need at least Unit ID + FC

            let fc = bytes[7]
            let pduData = length > 2 ? Array(bytes[8..<totalLength]) : []

            if let continuation = pendingRequests.removeValue(forKey: transactionID) {
                continuation.resume(returning: ModbusResponse(slaveAddress: unitID, functionCode: fc, data: pduData))
            }
        }
    }

    private func handleDisconnect() {
        let pending = pendingRequests
        pendingRequests.removeAll()
        for (_, continuation) in pending {
            continuation.resume(throwing: ModbusTransportError.connectionLost)
        }
    }
}

// MARK: - NWConnection Wrapper

/// Minimal TCP socket wrapper using Network.framework.
class NWConnectionWrapper {
    private var inputStream: InputStream?
    private var outputStream: OutputStream?
    private var readSource: DispatchSourceRead?
    private(set) var isConnected = false

    let host: String
    let port: UInt16

    var onDataReceived: ((Data) -> Void)?
    var onDisconnected: (() -> Void)?

    init(host: String, port: UInt16) {
        self.host = host
        self.port = port
    }

    func connect() async throws {
        var readStream: Unmanaged<CFReadStream>?
        var writeStream: Unmanaged<CFWriteStream>?

        CFStreamCreatePairWithSocketToHost(nil, host as CFString, UInt32(port), &readStream, &writeStream)

        guard let input = readStream?.takeRetainedValue() as InputStream?,
              let output = writeStream?.takeRetainedValue() as OutputStream? else {
            throw ModbusTransportError.notConnected
        }

        self.inputStream = input
        self.outputStream = output

        input.open()
        output.open()

        // Wait briefly for connection
        try await Task.sleep(nanoseconds: 100_000_000) // 100ms

        guard output.streamStatus == .open || output.streamStatus == .writing else {
            throw ModbusTransportError.notConnected
        }

        isConnected = true
        startReading()
    }

    func disconnect() {
        isConnected = false
        readSource?.cancel()
        readSource = nil
        inputStream?.close()
        outputStream?.close()
        inputStream = nil
        outputStream = nil
    }

    func send(_ data: Data) throws {
        guard isConnected, let output = outputStream else {
            throw ModbusTransportError.notConnected
        }
        let result = data.withUnsafeBytes { buffer -> Int in
            guard let ptr = buffer.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return -1 }
            return output.write(ptr, maxLength: buffer.count)
        }
        if result < 0 {
            throw ModbusTransportError.sendFailed(output.streamError ?? ModbusTransportError.notConnected)
        }
    }

    private func startReading() {
        guard let input = inputStream else { return }

        // Poll for data on a background queue
        let queue = DispatchQueue(label: "ModbusTCP.read", qos: .userInitiated)
        queue.async { [weak self] in
            var buffer = [UInt8](repeating: 0, count: 4096)
            while self?.isConnected == true {
                guard input.hasBytesAvailable else {
                    Thread.sleep(forTimeInterval: 0.001)
                    continue
                }
                let bytesRead = input.read(&buffer, maxLength: buffer.count)
                if bytesRead > 0 {
                    let data = Data(buffer[0..<bytesRead])
                    DispatchQueue.main.async {
                        self?.onDataReceived?(data)
                    }
                } else if bytesRead < 0 {
                    DispatchQueue.main.async {
                        self?.isConnected = false
                        self?.onDisconnected?()
                    }
                    break
                } else {
                    // EOF
                    DispatchQueue.main.async {
                        self?.isConnected = false
                        self?.onDisconnected?()
                    }
                    break
                }
            }
        }
    }
}
