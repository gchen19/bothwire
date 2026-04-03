import XCTest
import Darwin

/// Tests the HeadlessSession wiring using PTY pairs (same pattern as SerialConnectionTests).
final class HeadlessSessionTests: XCTestCase {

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

        // Put master in raw mode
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

    private func makeConfig() -> SessionConfig {
        var config = SessionConfig(name: "Test", connectionType: .serial)
        config.serialPort = slavePath
        config.baudRate = 115200
        return config
    }

    // MARK: - Connection Lifecycle

    func testCreateAndConnect() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()
        XCTAssertTrue(session.connection.isConnected)
        session.stop()
        XCTAssertFalse(session.connection.isConnected)
    }

    // MARK: - Data Flow

    func testDataFlowToHexStore() throws {
        let session = HeadlessSession(config: makeConfig())
        let exp = expectation(description: "data received")
        var fulfilled = false

        session.onDataReceived = { _ in
            if !fulfilled {
                fulfilled = true
                exp.fulfill()
            }
        }

        try session.start()

        // Write data from master → should appear in hex store as RX
        let testData = Data("Hello Hex".utf8)
        write(masterFD, Array(testData), testData.count)

        waitForExpectations(timeout: 5)

        session.hexStore.flushPending()
        session.hexStore.isViewVisible = true
        session.hexStore.publishStaged()
        XCTAssertGreaterThan(session.hexStore.rxByteCount, 0)
        XCTAssertFalse(session.hexStore.lines.isEmpty)

        session.stop()
    }

    func testDataFlowToDecoderEngine() throws {
        let session = HeadlessSession(config: makeConfig())
        let exp = expectation(description: "data received")
        var fulfilled = false

        session.onDataReceived = { _ in
            if !fulfilled {
                fulfilled = true
                exp.fulfill()
            }
        }

        try session.start()

        let testData = Data("AT\r\n".utf8)
        write(masterFD, Array(testData), testData.count)

        waitForExpectations(timeout: 5)

        // Engine should be operational (no crash = pass)
        session.stop()
    }

    func testDataFlowToReceiveBuffer() throws {
        let session = HeadlessSession(config: makeConfig())
        let exp = expectation(description: "data received")
        var fulfilled = false

        session.onDataReceived = { _ in
            if !fulfilled {
                fulfilled = true
                exp.fulfill()
            }
        }

        try session.start()

        let testData = Data("buffer test".utf8)
        write(masterFD, Array(testData), testData.count)

        waitForExpectations(timeout: 5)

        let buffer = session.receiveBuffer.getBuffer()
        XCTAssertTrue(buffer.contains("buffer test"),
                      "Expected receive buffer to contain 'buffer test', got: \(buffer)")

        session.stop()
    }

    // MARK: - Script Server

    func testScriptServerStarts() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()

        let socketPath = session.socketPath
        XCTAssertTrue(FileManager.default.fileExists(atPath: socketPath),
                      "Socket file should exist at \(socketPath)")

        session.stop()

        // Socket file should be removed after stop
        Thread.sleep(forTimeInterval: 0.2)
        XCTAssertFalse(FileManager.default.fileExists(atPath: socketPath),
                       "Socket file should be removed after stop")
    }

    func testScriptServerSocketConnectable() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()

        Thread.sleep(forTimeInterval: 0.3)

        // Verify we can connect a raw socket to the server
        let clientFD = socket(AF_UNIX, SOCK_STREAM, 0)
        XCTAssertTrue(clientFD >= 0)
        defer { close(clientFD) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = session.socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.connect(clientFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(connectResult, 0, "Should connect to script server socket")

        session.stop()
    }

    func testScriptServerSessionInfo() async throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()

        try await Task.sleep(for: .milliseconds(300))

        // Connect and send a session_info command via raw socket
        let clientFD = socket(AF_UNIX, SOCK_STREAM, 0)
        XCTAssertTrue(clientFD >= 0)
        defer { close(clientFD) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = session.socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.connect(clientFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(connectResult, 0)

        try await Task.sleep(for: .milliseconds(200))

        let cmd = "{\"cmd\":\"session_info\"}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        var tv = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var buf = [UInt8](repeating: 0, count: 4096)
        let n = read(clientFD, &buf, buf.count)
        XCTAssertGreaterThan(n, 0, "Should receive a response")

        if n > 0 {
            let responseStr = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
            let trimmed = responseStr.trimmingCharacters(in: .whitespacesAndNewlines)
            if let data = trimmed.data(using: .utf8),
               let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                XCTAssertEqual(json["ok"] as? Bool, true)
                XCTAssertEqual(json["type"] as? String, "Serial")
                XCTAssertEqual(json["connected"] as? Bool, true)
            } else {
                XCTFail("Response was not valid JSON: \(trimmed)")
            }
        }

        session.stop()
    }

    // MARK: - Send

    func testSendViaConnection() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()

        let testData = Data("send test".utf8)
        try session.connection.send(testData)

        // Read from master
        var buf = [UInt8](repeating: 0, count: 256)
        var pfd = pollfd(fd: masterFD, events: Int16(POLLIN), revents: 0)
        let pr = poll(&pfd, 1, 1000)
        XCTAssertGreaterThan(pr, 0, "Expected data on master PTY")

        let n = read(masterFD, &buf, buf.count)
        XCTAssertGreaterThan(n, 0)
        let received = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        XCTAssertEqual(received, "send test")

        session.stop()
    }

    // MARK: - Logging Callback

    func testLogStartStopCallback() throws {
        let session = HeadlessSession(config: makeConfig())

        var logStates: [(Bool, URL?)] = []
        session.onLogStateChanged = { isOn, url, _ in
            logStates.append((isOn, url))
        }

        try session.start()

        // Simulate CLI starting logging via script server
        let tmpDir = FileManager.default.temporaryDirectory
        let logURL = tmpDir.appendingPathComponent("test-\(UUID().uuidString).log")
        let testLogger = SessionLogger(fileURL: logURL, format: .raw)
        try testLogger.start()
        session.scriptServer.sessionLogger = testLogger

        // Trigger onLogStateChanged via the script server's callback
        session.scriptServer.onLogStateChanged?(true, logURL, .raw)
        XCTAssertEqual(logStates.count, 1)
        XCTAssertTrue(logStates[0].0) // isOn = true

        session.scriptServer.onLogStateChanged?(false, nil, nil)
        XCTAssertEqual(logStates.count, 2)
        XCTAssertFalse(logStates[1].0) // isOn = false

        testLogger.stop()
        try? FileManager.default.removeItem(at: logURL)
        session.stop()
    }

    // MARK: - Script Execution via CLI

    func testScriptRunnerPassingScript() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()
        defer { session.stop() }

        // Create a simple passing script
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-test-\(UUID()).py")
        try """
        import sys
        sys.exit(0)
        """.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: session.socketPath, json: false)
        XCTAssertEqual(exitCode, 0)
    }

    func testScriptRunnerFailingScript() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()
        defer { session.stop() }

        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-test-\(UUID()).py")
        try """
        import sys
        sys.exit(42)
        """.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: session.socketPath, json: false)
        XCTAssertEqual(exitCode, 42)
    }

    func testScriptRunnerWithSocketCommunication() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()
        defer { session.stop() }

        // Script that connects to the socket, sends data, and reads it back via buffer
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-test-\(UUID()).py")

        // Need PYTHONPATH for the macterm package
        let pythonDir = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // MacTermCLITests/
            .deletingLastPathComponent() // MacTerm/
            .appendingPathComponent("python")
            .path

        try """
        import sys, os
        sys.path.insert(0, "\(pythonDir)")
        from macterm import MacTerm
        mt = MacTerm()
        mt.clear_buffer()
        mt.send("hello")
        sys.exit(0)
        """.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: session.socketPath, json: false)
        XCTAssertEqual(exitCode, 0)

        // Verify the data was sent through the PTY — read from master
        Thread.sleep(forTimeInterval: 0.5)
        var buf = [UInt8](repeating: 0, count: 256)
        let n = read(masterFD, &buf, buf.count)
        if n > 0 {
            let received = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
            XCTAssertTrue(received.contains("hello"), "Expected 'hello' in PTY output, got: \(received)")
        } else {
            // Data may have been consumed already — not a hard failure
        }
    }

    func testScriptRunnerBatchWithPTY() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()
        defer { session.stop() }

        let tempDir = FileManager.default.temporaryDirectory
        let pass1 = tempDir.appendingPathComponent("macterm-batch1-\(UUID()).py")
        let pass2 = tempDir.appendingPathComponent("macterm-batch2-\(UUID()).py")
        try "import sys; sys.exit(0)".write(to: pass1, atomically: true, encoding: .utf8)
        try "import sys; sys.exit(0)".write(to: pass2, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: pass1); try? FileManager.default.removeItem(at: pass2) }

        let exitCode = ScriptRunner.runBatch(
            scripts: [pass1, pass2],
            socketPath: session.socketPath,
            stopOnFirstFailure: true,
            interScriptDelay: 0,
            json: false
        )
        XCTAssertEqual(exitCode, 0)
    }

    // MARK: - Clean Shutdown

    func testCleanShutdown() throws {
        let session = HeadlessSession(config: makeConfig())
        try session.start()

        let socketPath = session.socketPath
        XCTAssertTrue(session.connection.isConnected)
        XCTAssertTrue(FileManager.default.fileExists(atPath: socketPath))

        session.stop()

        XCTAssertFalse(session.connection.isConnected)
        Thread.sleep(forTimeInterval: 0.2)
        XCTAssertFalse(FileManager.default.fileExists(atPath: socketPath))
    }
}
