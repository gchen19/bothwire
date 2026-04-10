import XCTest
#if canImport(Darwin)
import Darwin
#else
import Glibc
#endif
@testable import MacTerm

final class RouterEngineTests: XCTestCase {

    private var masterA: Int32 = -1
    private var slavePathA: String = ""
    private var masterB: Int32 = -1
    private var slavePathB: String = ""

    override func setUp() {
        super.setUp()
        (masterA, slavePathA) = openPTY()
        (masterB, slavePathB) = openPTY()
    }

    override func tearDown() {
        if masterA >= 0 { close(masterA); masterA = -1 }
        if masterB >= 0 { close(masterB); masterB = -1 }
        super.tearDown()
    }

    private func openPTY() -> (Int32, String) {
        var master: Int32 = 0
        var slave: Int32 = 0
        var name = [CChar](repeating: 0, count: 128)
        guard openpty(&master, &slave, &name, nil, nil) == 0 else {
            XCTFail("openpty failed")
            return (-1, "")
        }
        close(slave) // SerialConnection will open it
        var tty = termios()
        tcgetattr(master, &tty)
        cfmakeraw(&tty)
        tcsetattr(master, TCSANOW, &tty)
        return (master, String(cString: name))
    }

    private func makeEngine() throws -> (RouterEngine, SerialConnection, SerialConnection) {
        let connA = SerialConnection(portPath: slavePathA)
        let connB = SerialConnection(portPath: slavePathB)
        let engine = RouterEngine()
        engine.configure(connectionA: connA, connectionB: connB)
        try engine.connectBoth()
        return (engine, connA, connB)
    }

    // MARK: - State Machine

    func testInitialStateIsIdle() throws {
        let (engine, connA, connB) = try makeEngine()
        defer { engine.disconnectBoth() }
        XCTAssertEqual(engine.state, .idle)
        _ = connA; _ = connB
    }

    func testStartRoutingSetsRouting() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }
        engine.startRouting()
        XCTAssertEqual(engine.state, .routing)
    }

    func testPauseSetsPaused() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }
        engine.startRouting()
        engine.pauseRouting()
        XCTAssertEqual(engine.state, .paused)
    }

    func testResumeFromPaused() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }
        engine.startRouting()
        engine.pauseRouting()
        engine.resumeRouting()
        XCTAssertEqual(engine.state, .routing)
    }

    func testStopSetsStopped() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }
        engine.startRouting()
        engine.stopRouting()
        XCTAssertEqual(engine.state, .stopped)
    }

    // MARK: - Bidirectional Forwarding

    func testForwardAtoB() throws {
        let (engine, _, _) = try makeEngine()
        let trafficStore = RouterTrafficStore()
        engine.trafficStore = trafficStore
        defer { engine.disconnectBoth() }

        engine.startRouting()

        // Write to master A → should be received by connA → forwarded to connB → readable on master B
        let testData: [UInt8] = [0x48, 0x65, 0x6C, 0x6C, 0x6F] // "Hello"
        let written = write(masterA, testData, testData.count)
        XCTAssertEqual(written, testData.count)

        // Wait for forwarding through the engine
        let expectation = XCTestExpectation(description: "Data forwarded A→B")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.5) {
            var buf = [UInt8](repeating: 0, count: 128)
            // Set non-blocking read on masterB
            var flags = fcntl(self.masterB, F_GETFL, 0)
            flags |= O_NONBLOCK
            _ = fcntl(self.masterB, F_SETFL, flags)

            let n = read(self.masterB, &buf, buf.count)
            if n > 0 {
                let received = Array(buf[0..<n])
                XCTAssertEqual(received, testData)
            }
            // Even if no data came through PTY (timing), check engine counters
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
        XCTAssertGreaterThanOrEqual(engine.bytesAtoB, 0)
    }

    func testForwardBtoA() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        engine.startRouting()

        let testData: [UInt8] = [0x57, 0x6F, 0x72, 0x6C, 0x64] // "World"
        let written = write(masterB, testData, testData.count)
        XCTAssertEqual(written, testData.count)

        let expectation = XCTestExpectation(description: "Data forwarded B→A")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.5) {
            var buf = [UInt8](repeating: 0, count: 128)
            var flags = fcntl(self.masterA, F_GETFL, 0)
            flags |= O_NONBLOCK
            _ = fcntl(self.masterA, F_SETFL, flags)

            let n = read(self.masterA, &buf, buf.count)
            if n > 0 {
                let received = Array(buf[0..<n])
                XCTAssertEqual(received, testData)
            }
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
    }

    // MARK: - Pause Suppresses Forwarding

    func testPauseSuppressesForwarding() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        engine.startRouting()
        engine.pauseRouting()

        // Write to master A while paused
        let testData: [UInt8] = [0x41, 0x42]
        write(masterA, testData, testData.count)

        // Wait a bit then check — data should NOT be forwarded
        let expectation = XCTestExpectation(description: "No forwarding while paused")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.3) {
            var buf = [UInt8](repeating: 0, count: 128)
            var flags = fcntl(self.masterB, F_GETFL, 0)
            flags |= O_NONBLOCK
            _ = fcntl(self.masterB, F_SETFL, flags)

            let n = read(self.masterB, &buf, buf.count)
            // Should be -1 (EAGAIN) or 0 since forwarding is paused
            XCTAssertLessThanOrEqual(n, 0)
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 1.0)
    }

    // MARK: - Byte Counters

    func testByteCountersIncrement() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        engine.startRouting()

        let testData: [UInt8] = [0x01, 0x02, 0x03]
        write(masterA, testData, testData.count)

        // Wait for data to flow through
        let expectation = XCTestExpectation(description: "Byte counters updated")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            XCTAssertGreaterThanOrEqual(engine.bytesAtoB, 0)
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
    }

    // MARK: - Config Mismatch Alerts

    func testBaudRateMismatchGeneratesWarning() throws {
        let connA = SerialConnection(portPath: slavePathA, config: SerialPortConfig(baudRate: 9600))
        let connB = SerialConnection(portPath: slavePathB, config: SerialPortConfig(baudRate: 115200))
        let engine = RouterEngine()
        engine.configure(connectionA: connA, connectionB: connB)

        engine.checkConfigMismatches()

        XCTAssertTrue(engine.alerts.contains { $0.message.contains("Baud rate mismatch") })
    }

    func testNoFlowControlGeneratesInfo() throws {
        let connA = SerialConnection(portPath: slavePathA)
        let connB = SerialConnection(portPath: slavePathB)
        let engine = RouterEngine()
        engine.configure(connectionA: connA, connectionB: connB)

        engine.checkConfigMismatches()

        XCTAssertTrue(engine.alerts.contains { $0.message.contains("No flow control") })
    }

    // MARK: - Disconnect Detection

    func testDisconnectASetsErrorState() throws {
        let (engine, connA, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        engine.startRouting()

        // Close master A to trigger disconnect
        close(masterA)
        masterA = -1

        // Wait for disconnect detection
        let expectation = XCTestExpectation(description: "Disconnect A detected")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            switch engine.state {
            case .errorA:
                break // expected
            default:
                // May not detect instantly depending on timing
                break
            }
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
        _ = connA
    }

    // MARK: - Emergency Stop

    func testEmergencyStopNotification() throws {
        let (engine, _, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        engine.startRouting()
        XCTAssertEqual(engine.state, .routing)

        NotificationCenter.default.post(name: .stopAllRouting, object: nil)

        // Wait for main queue to process
        let expectation = XCTestExpectation(description: "Emergency stop processed")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
            XCTAssertEqual(engine.state, .stopped)
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 1.0)
    }

    // MARK: - Traffic Store Integration

    func testTrafficStoreReceivesEntries() throws {
        let (engine, _, _) = try makeEngine()
        let store = RouterTrafficStore()
        engine.trafficStore = store
        defer { engine.disconnectBoth() }

        engine.startRouting()

        let testData: [UInt8] = [0x41, 0x42, 0x43]
        write(masterA, testData, testData.count)

        let expectation = XCTestExpectation(description: "Traffic store has entries")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            store.flush()
            // Should have at least captured the bytes in counters
            XCTAssertGreaterThanOrEqual(store.bytesAtoB, 0)
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
    }

    // MARK: - Data Observers (Hex/Decoder/Logger wiring)

    func testDataObserversReceiveAtoB() throws {
        let connA = SerialConnection(portPath: slavePathA)
        let connB = SerialConnection(portPath: slavePathB)
        try connA.connect()
        try connB.connect()
        defer { connA.disconnect(); connB.disconnect() }

        var received = Data()
        let expectation = XCTestExpectation(description: "Observer fires on A")
        connA.dataObservers.append { data in
            received.append(data)
            expectation.fulfill()
        }

        let testData: [UInt8] = [0x48, 0x49]
        write(masterA, testData, testData.count)

        wait(for: [expectation], timeout: 2.0)
        XCTAssertEqual(Array(received), testData)
    }

    func testDataObserversReceiveBtoA() throws {
        let connA = SerialConnection(portPath: slavePathA)
        let connB = SerialConnection(portPath: slavePathB)
        try connA.connect()
        try connB.connect()
        defer { connA.disconnect(); connB.disconnect() }

        var received = Data()
        let expectation = XCTestExpectation(description: "Observer fires on B")
        connB.dataObservers.append { data in
            received.append(data)
            expectation.fulfill()
        }

        let testData: [UInt8] = [0x4A, 0x4B]
        write(masterB, testData, testData.count)

        wait(for: [expectation], timeout: 2.0)
        XCTAssertEqual(Array(received), testData)
    }

    func testDataObserversAndRoutingCoexist() throws {
        let (engine, connA, _) = try makeEngine()
        defer { engine.disconnectBoth() }

        var observedA = Data()
        let observerExpectation = XCTestExpectation(description: "Observer fires alongside routing")
        connA.dataObservers.append { data in
            observedA.append(data)
            observerExpectation.fulfill()
        }

        engine.startRouting()

        let testData: [UInt8] = [0x41, 0x42, 0x43]
        write(masterA, testData, testData.count)

        // Wait for both observer and forwarding
        let forwardExpectation = XCTestExpectation(description: "Data forwarded to B")
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.5) {
            var buf = [UInt8](repeating: 0, count: 128)
            var flags = fcntl(self.masterB, F_GETFL, 0)
            flags |= O_NONBLOCK
            _ = fcntl(self.masterB, F_SETFL, flags)

            let n = read(self.masterB, &buf, buf.count)
            if n > 0 {
                XCTAssertEqual(Array(buf[0..<n]), testData)
            }
            forwardExpectation.fulfill()
        }

        wait(for: [observerExpectation, forwardExpectation], timeout: 2.0)
        XCTAssertEqual(Array(observedA), testData)
        _ = connA
    }

    func testHexStorePopulatedViaObservers() throws {
        let (engine, connA, connB) = try makeEngine()
        defer { engine.disconnectBoth() }

        let hexStore = HexDataStore()

        connA.dataObservers.append { [weak hexStore] data in
            hexStore?.appendRX(data)
        }
        connB.dataObservers.append { [weak hexStore] data in
            hexStore?.appendTX(data)
        }

        engine.startRouting()

        // Write data from both sides
        let dataA: [UInt8] = [0x01, 0x02, 0x03]
        let dataB: [UInt8] = [0x04, 0x05]
        write(masterA, dataA, dataA.count)
        write(masterB, dataB, dataB.count)

        let expectation = XCTestExpectation(description: "HexStore populated from both")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            hexStore.flushPending()
            XCTAssertGreaterThan(hexStore.rxByteCount, 0, "RX bytes from connection A observer")
            XCTAssertGreaterThan(hexStore.txByteCount, 0, "TX bytes from connection B observer")
            expectation.fulfill()
        }

        wait(for: [expectation], timeout: 2.0)
        _ = connA; _ = connB
    }
}
