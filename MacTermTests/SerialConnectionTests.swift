import XCTest
#if canImport(Darwin)
import Darwin
#else
import Glibc
#endif
@testable import MacTerm

final class SerialConnectionTests: XCTestCase {

    private var masterFD: Int32 = -1
    private var slavePath: String = ""

    override func setUp() {
        super.setUp()
        var master: Int32 = 0
        var slave: Int32 = 0
        var name = [CChar](repeating: 0, count: 128)
        guard openpty(&master, &slave, &name, nil, nil) == 0 else {
            XCTFail("openpty failed")
            return
        }
        masterFD = master
        slavePath = String(cString: name)

        // Close slave — SerialConnection will open it itself
        close(slave)

        // Put master in raw mode so it doesn't mangle bytes
        var tty = termios()
        tcgetattr(masterFD, &tty)
        cfmakeraw(&tty)
        tcsetattr(masterFD, TCSANOW, &tty)
    }

    override func tearDown() {
        if masterFD >= 0 {
            close(masterFD)
            masterFD = -1
        }
        super.tearDown()
    }

    // MARK: - Connection Lifecycle

    func testConnectSetsIsConnected() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        XCTAssertTrue(conn.isConnected)
        conn.disconnect()
    }

    func testDisconnectClearsIsConnected() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        conn.disconnect()
        XCTAssertFalse(conn.isConnected)
    }

    func testDoubleDisconnectDoesNotCrash() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        conn.disconnect()
        conn.disconnect()
        XCTAssertFalse(conn.isConnected)
    }

    func testConnectToInvalidPathThrows() {
        let conn = SerialConnection(portPath: "/dev/nonexistent_serial_999")
        XCTAssertThrowsError(try conn.connect()) { error in
            guard let serialError = error as? SerialError else {
                XCTFail("Expected SerialError, got \(error)")
                return
            }
            if case .cannotOpen(let path, _) = serialError {
                XCTAssertEqual(path, "/dev/nonexistent_serial_999")
            } else {
                XCTFail("Expected cannotOpen, got \(serialError)")
            }
        }
    }

    func testSendWhenDisconnectedThrows() {
        let conn = SerialConnection(portPath: slavePath)
        XCTAssertThrowsError(try conn.send(Data([0x41]))) { error in
            guard let serialError = error as? SerialError else {
                XCTFail("Expected SerialError, got \(error)")
                return
            }
            if case .notConnected = serialError {
                // expected
            } else {
                XCTFail("Expected notConnected, got \(serialError)")
            }
        }
    }

    // MARK: - Data Transfer

    func testSendDataWritesToMaster() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        let testData = Data([0x48, 0x65, 0x6C, 0x6C, 0x6F]) // "Hello"
        try conn.send(testData)

        let received = readFromMaster(expectedBytes: testData.count)
        XCTAssertEqual(received, testData)
    }

    func testSendStringWritesToMaster() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        try conn.send("Hi")

        let received = readFromMaster(expectedBytes: 2)
        XCTAssertEqual(received, Data("Hi".utf8))
    }

    func testReceiveDataCallsOnDataReceived() throws {
        let conn = SerialConnection(portPath: slavePath)
        let exp = expectation(description: "onDataReceived")
        var receivedData = Data()
        var fulfilled = false

        conn.onDataReceived = { data in
            receivedData.append(data)
            if receivedData.count >= 5 && !fulfilled {
                fulfilled = true
                exp.fulfill()
            }
        }

        try conn.connect()
        defer { conn.disconnect() }

        let testData = Data([0x41, 0x42, 0x43, 0x44, 0x45])
        writeToMaster(testData)

        wait(for: [exp], timeout: 2.0)
        XCTAssertEqual(receivedData.prefix(5), testData)
    }

    func testDataInterceptorOverridesOnDataReceived() throws {
        let conn = SerialConnection(portPath: slavePath)
        let interceptorExp = expectation(description: "interceptor")
        var interceptedData = Data()
        var onDataReceivedCalled = false
        var fulfilled = false

        conn.onDataReceived = { _ in
            onDataReceivedCalled = true
        }
        conn.dataInterceptor = { data in
            interceptedData.append(data)
            if interceptedData.count >= 3 && !fulfilled {
                fulfilled = true
                interceptorExp.fulfill()
            }
        }

        try conn.connect()
        defer { conn.disconnect() }

        writeToMaster(Data([0x01, 0x02, 0x03]))

        wait(for: [interceptorExp], timeout: 2.0)
        XCTAssertEqual(interceptedData.prefix(3), Data([0x01, 0x02, 0x03]))
        XCTAssertFalse(onDataReceivedCalled,
                       "onDataReceived should not be called when interceptor is set")
    }

    func testByteCountersAccumulate() throws {
        let conn = SerialConnection(portPath: slavePath)
        let receiveExp = expectation(description: "received")
        var totalReceived = 0
        var fulfilled = false

        conn.onDataReceived = { data in
            totalReceived += data.count
            if totalReceived >= 2 && !fulfilled {
                fulfilled = true
                receiveExp.fulfill()
            }
        }

        try conn.connect()
        defer { conn.disconnect() }

        // Send data — bytesSent updates synchronously
        try conn.send(Data([0x41, 0x42, 0x43]))
        XCTAssertEqual(conn.bytesSent, 3)

        // Consume the sent data from master side
        _ = readFromMaster(expectedBytes: 3)

        // Write to master → SerialConnection receives it
        writeToMaster(Data([0x44, 0x45]))

        wait(for: [receiveExp], timeout: 2.0)
        XCTAssertEqual(conn.bytesReceived, 2)
    }

    // MARK: - Disconnect Detection

    func testMasterCloseTriggersOnDisconnected() throws {
        let conn = SerialConnection(portPath: slavePath)
        let exp = expectation(description: "onDisconnected")

        conn.onDisconnected = { _ in
            exp.fulfill()
        }

        try conn.connect()

        // Close master — read loop should detect disconnection
        close(masterFD)
        masterFD = -1

        wait(for: [exp], timeout: 2.0)
        XCTAssertFalse(conn.isConnected)
    }

    // MARK: - Configuration

    func testUpdateConfigWhileConnected() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        var newConfig = SerialPortConfig()
        newConfig.baudRate = 9600
        newConfig.dataBits = .seven
        newConfig.parity = .even

        XCTAssertNoThrow(try conn.updateConfig(newConfig))
        XCTAssertEqual(conn.config.baudRate, 9600)
        XCTAssertEqual(conn.config.dataBits, .seven)
        XCTAssertEqual(conn.config.parity, .even)
    }

    func testSendBreakDoesNotCrash() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        conn.sendBreak()
    }

    // MARK: - Modem Signals (best-effort on PTY)

    func testDTRAndRTSDoNotCrash() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        conn.setDTR(true)
        conn.setDTR(false)
        conn.setRTS(true)
        conn.setRTS(false)
    }

    func testModemStatusReturnsDefault() throws {
        let conn = SerialConnection(portPath: slavePath)
        try conn.connect()
        defer { conn.disconnect() }

        let status = conn.modemStatus()
        // PTY doesn't support real modem signals — all should be false
        XCTAssertFalse(status.cts)
        XCTAssertFalse(status.dsr)
        XCTAssertFalse(status.dcd)
        XCTAssertFalse(status.ri)
    }

    // MARK: - Helpers

    /// Write data to the master side of the PTY.
    private func writeToMaster(_ data: Data) {
        data.withUnsafeBytes { buffer in
            guard let ptr = buffer.baseAddress else { return }
            _ = write(masterFD, ptr, buffer.count)
        }
    }

    /// Read data from the master side of the PTY with a timeout.
    private func readFromMaster(expectedBytes: Int, timeout: TimeInterval = 2.0) -> Data {
        var result = Data()
        let deadline = Date().addingTimeInterval(timeout)
        var buffer = [UInt8](repeating: 0, count: 4096)

        while result.count < expectedBytes && Date() < deadline {
            var pfd = pollfd(fd: masterFD, events: Int16(POLLIN), revents: 0)
            let remaining = deadline.timeIntervalSinceNow
            let ms = Int32(max(remaining * 1000, 1))
            let pollResult = poll(&pfd, 1, min(ms, 100))
            if pollResult > 0 && pfd.revents & Int16(POLLIN) != 0 {
                let n = read(masterFD, &buffer, buffer.count)
                if n > 0 {
                    result.append(contentsOf: buffer[0..<n])
                }
            }
        }
        return result
    }
}
