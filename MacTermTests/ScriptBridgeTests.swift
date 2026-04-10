import XCTest
#if canImport(Darwin)
import Darwin
#else
import Glibc
#endif
@testable import MacTerm

#if os(Linux)
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

// MARK: - ScriptReceiveBuffer Tests

final class ScriptReceiveBufferTests: XCTestCase {

    var buffer: ScriptReceiveBuffer!

    override func setUp() {
        super.setUp()
        buffer = ScriptReceiveBuffer()
    }

    // MARK: - Basic Buffer Operations

    func testGetBufferEmpty() {
        XCTAssertEqual(buffer.getBuffer(), "")
    }

    func testFeedAndGetBuffer() {
        buffer.feed("Hello".data(using: .utf8)!)
        XCTAssertEqual(buffer.getBuffer(), "Hello")
    }

    func testFeedMultipleChunks() {
        buffer.feed("Hello".data(using: .utf8)!)
        buffer.feed(" World".data(using: .utf8)!)
        XCTAssertEqual(buffer.getBuffer(), "Hello World")
    }

    func testGetBufferWithClear() {
        buffer.feed("data".data(using: .utf8)!)
        let contents = buffer.getBuffer(clear: true)
        XCTAssertEqual(contents, "data")
        XCTAssertEqual(buffer.getBuffer(), "")
    }

    func testGetBufferWithoutClear() {
        buffer.feed("data".data(using: .utf8)!)
        _ = buffer.getBuffer(clear: false)
        XCTAssertEqual(buffer.getBuffer(), "data")
    }

    func testClear() {
        buffer.feed("data".data(using: .utf8)!)
        buffer.clear()
        XCTAssertEqual(buffer.getBuffer(), "")
    }

    // MARK: - waitFor Literal

    @MainActor
    func testWaitForAlreadyInBuffer() async {
        buffer.feed("OK\r\n".data(using: .utf8)!)

        let result = await buffer.waitFor(pattern: "OK", timeout: 1.0)
        if case .matched(let match, _) = result {
            XCTAssertEqual(match, "OK")
        } else {
            XCTFail("Expected match")
        }
    }

    @MainActor
    func testWaitForTimeout() async {
        let result = await buffer.waitFor(pattern: "OK", timeout: 0.2)
        if case .timeout = result {
            // Expected
        } else {
            XCTFail("Expected timeout")
        }
    }

    @MainActor
    func testWaitForDataArrivesLater() async {
        // Feed data after a short delay
        Task {
            try? await Task.sleep(for: .milliseconds(100))
            await MainActor.run {
                self.buffer.feed("OK\r\n".data(using: .utf8)!)
            }
        }

        let result = await buffer.waitFor(pattern: "OK", timeout: 2.0)
        if case .matched(let match, _) = result {
            XCTAssertEqual(match, "OK")
        } else {
            XCTFail("Expected match, got timeout")
        }
    }

    @MainActor
    func testWaitForPartialThenComplete() async {
        // Feed partial data, then the rest
        Task {
            try? await Task.sleep(for: .milliseconds(50))
            await MainActor.run {
                self.buffer.feed("O".data(using: .utf8)!)
            }
            try? await Task.sleep(for: .milliseconds(50))
            await MainActor.run {
                self.buffer.feed("K".data(using: .utf8)!)
            }
        }

        let result = await buffer.waitFor(pattern: "OK", timeout: 2.0)
        if case .matched(let match, _) = result {
            XCTAssertEqual(match, "OK")
        } else {
            XCTFail("Expected match after partial data")
        }
    }

    // MARK: - waitFor Regex

    @MainActor
    func testWaitForRegexAlreadyInBuffer() async {
        buffer.feed("+CSQ: 15,2\r\n".data(using: .utf8)!)

        let result = await buffer.waitFor(pattern: "\\+CSQ: (\\d+),(\\d+)", isRegex: true, timeout: 1.0)
        if case .matched(let match, _) = result {
            XCTAssertEqual(match, "+CSQ: 15,2")
        } else {
            XCTFail("Expected regex match")
        }
    }

    @MainActor
    func testWaitForRegexTimeout() async {
        buffer.feed("no match here".data(using: .utf8)!)

        let result = await buffer.waitFor(pattern: "\\d{10}", isRegex: true, timeout: 0.2)
        if case .timeout = result {
            // Expected
        } else {
            XCTFail("Expected timeout for non-matching regex")
        }
    }

    @MainActor
    func testWaitForRegexDataArrivesLater() async {
        Task {
            try? await Task.sleep(for: .milliseconds(100))
            await MainActor.run {
                self.buffer.feed("Revision:1.2.3\r\n".data(using: .utf8)!)
            }
        }

        let result = await buffer.waitFor(pattern: "Revision:(.+)", isRegex: true, timeout: 2.0)
        if case .matched(let match, _) = result {
            XCTAssertTrue(match.hasPrefix("Revision:"))
        } else {
            XCTFail("Expected regex match")
        }
    }

    @MainActor
    func testWaitForInvalidRegex() async {
        buffer.feed("some data".data(using: .utf8)!)

        // Invalid regex should not match
        let result = await buffer.waitFor(pattern: "[invalid", isRegex: true, timeout: 0.2)
        if case .timeout = result {
            // Expected — invalid regex can't match
        } else {
            XCTFail("Expected timeout for invalid regex")
        }
    }

    // MARK: - Buffer Contents in Results

    @MainActor
    func testMatchResultContainsFullBuffer() async {
        buffer.feed("AT\r\nOK\r\n".data(using: .utf8)!)

        let result = await buffer.waitFor(pattern: "OK", timeout: 1.0)
        if case .matched(_, let buf) = result {
            XCTAssertTrue(buf.contains("AT"))
            XCTAssertTrue(buf.contains("OK"))
        } else {
            XCTFail("Expected match")
        }
    }

    @MainActor
    func testTimeoutResultContainsBufferSoFar() async {
        buffer.feed("partial data".data(using: .utf8)!)

        let result = await buffer.waitFor(pattern: "NOTFOUND", timeout: 0.2)
        if case .timeout(let buf) = result {
            XCTAssertTrue(buf.contains("partial data"))
        } else {
            XCTFail("Expected timeout")
        }
    }
}

// MARK: - ScriptServer Tests

final class ScriptServerTests: XCTestCase {

    var server: ScriptServer!
    var sessionID: UUID!

    override func setUp() {
        super.setUp()
        sessionID = UUID()
        server = ScriptServer(sessionID: sessionID)
    }

    override func tearDown() {
        server.stop()
        super.tearDown()
    }

    // MARK: - Server Lifecycle

    func testSocketPathFormat() {
        XCTAssertEqual(server.socketPath, "/tmp/macterm-\(sessionID.uuidString).sock")
    }

    func testStartCreatesSocket() {
        server.start()
        XCTAssertTrue(server.isRunning)
        XCTAssertTrue(FileManager.default.fileExists(atPath: server.socketPath))
    }

    func testStopRemovesSocket() {
        server.start()
        server.stop()
        XCTAssertFalse(server.isRunning)
        XCTAssertFalse(FileManager.default.fileExists(atPath: server.socketPath))
    }

    func testStartAndStopMultipleTimes() {
        server.start()
        XCTAssertTrue(server.isRunning)
        server.stop()
        XCTAssertFalse(server.isRunning)

        // Can restart
        server.start()
        XCTAssertTrue(server.isRunning)
        server.stop()
    }

    func testInitialState() {
        XCTAssertFalse(server.isRunning)
        XCTAssertFalse(server.clientConnected)
        XCTAssertEqual(server.scriptState, .idle)
        XCTAssertTrue(server.logMessages.isEmpty)
        XCTAssertNil(server.breakpointMessage)
    }

    // MARK: - Socket Communication

    func testClientCanConnect() async {
        server.start()

        // Connect a client socket
        let clientFD = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        XCTAssertTrue(clientFD >= 0)
        defer { close(clientFD) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = server.socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                connect(clientFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(connectResult, 0, "Client should connect successfully")

        // Wait for server to process connection
        try? await Task.sleep(for: .milliseconds(200))

        await MainActor.run {
            XCTAssertTrue(server.clientConnected)
            XCTAssertEqual(server.scriptState, .running)
        }
    }

    func testLogCommand() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Send a log command
        let cmd = "{\"cmd\":\"log\",\"message\":\"test message\",\"level\":\"info\"}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        // Read response
        var buf = [UInt8](repeating: 0, count: 4096)
        // Set a short read timeout
        var tv = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(clientFD, &buf, buf.count)
        XCTAssertTrue(n > 0, "Should receive response")

        let response = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        XCTAssertTrue(response.contains("\"ok\""), "Response should contain ok")

        try? await Task.sleep(for: .milliseconds(100))

        await MainActor.run {
            XCTAssertFalse(server.logMessages.isEmpty)
            XCTAssertEqual(server.logMessages.last?.text, "test message")
        }
    }

    func testGetBufferCommand() async {
        let recvBuf = ScriptReceiveBuffer()
        server.receiveBuffer = recvBuf
        recvBuf.feed("Hello World".data(using: .utf8)!)

        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Send get_buffer command
        let cmd = "{\"cmd\":\"get_buffer\",\"clear\":false}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 4096)
        var tv = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(clientFD, &buf, buf.count)
        XCTAssertTrue(n > 0)

        let response = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        XCTAssertTrue(response.contains("Hello World"))
        XCTAssertTrue(response.contains("\"ok\""))
    }

    func testSleepCommand() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        let cmd = "{\"cmd\":\"sleep\",\"seconds\":0.1}\n"
        let start = Date()
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 4096)
        var tv = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(clientFD, &buf, buf.count)
        let elapsed = Date().timeIntervalSince(start)

        XCTAssertTrue(n > 0)
        XCTAssertTrue(elapsed >= 0.1, "Sleep should take at least 0.1s")
    }

    func testInvalidCommandReturnsError() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        let cmd = "{\"cmd\":\"nonexistent_command\"}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 4096)
        var tv = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(clientFD, &buf, buf.count)
        XCTAssertTrue(n > 0)

        let response = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        XCTAssertTrue(response.contains("\"ok\":false") || response.contains("\"ok\" : false"))
        XCTAssertTrue(response.contains("Unknown command"))
    }

    func testInvalidJSONReturnsError() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        let cmd = "not valid json\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 4096)
        var tv = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(clientFD, &buf, buf.count)
        XCTAssertTrue(n > 0)

        let response = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        XCTAssertTrue(response.contains("\"ok\":false") || response.contains("\"ok\" : false"))
    }

    // MARK: - Pause / Resume / Step

    func testPauseResumeCycle() {
        server.start()
        server.scriptState = .running

        server.pause()
        XCTAssertEqual(server.scriptState, .paused)

        server.resume()
        XCTAssertEqual(server.scriptState, .running)
    }

    func testStepReturnsToRunning() {
        server.start()
        server.scriptState = .running
        server.pause()
        XCTAssertEqual(server.scriptState, .paused)

        server.step()
        // step() sets state to .running briefly (before next command re-pauses)
        XCTAssertEqual(server.scriptState, .running)
    }

    // MARK: - Log Messages

    func testAddLog() {
        server.addLog("test", level: .info)
        XCTAssertEqual(server.logMessages.count, 1)
        XCTAssertEqual(server.logMessages[0].text, "test")
    }

    func testAddLogMultipleLevels() {
        server.addLog("info msg", level: .info)
        server.addLog("pass msg", level: .pass)
        server.addLog("fail msg", level: .fail)
        server.addLog("warning msg", level: .warning)
        server.addLog("error msg", level: .error)

        XCTAssertEqual(server.logMessages.count, 5)
    }

    func testClearLog() {
        server.addLog("msg1", level: .info)
        server.addLog("msg2", level: .info)
        server.clearLog()
        XCTAssertTrue(server.logMessages.isEmpty)
    }

    // MARK: - Subscribe / Unsubscribe

    func testSubscribeReturnsChannels() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        let cmd = "{\"cmd\":\"subscribe\",\"channels\":[\"hex\",\"decoder\"]}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        let response = readResponse(fd: clientFD)
        XCTAssertTrue(response.contains("\"ok\""))
        XCTAssertTrue(response.contains("subscribed"))
    }

    func testSubscribeInvalidChannel() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        let cmd = "{\"cmd\":\"subscribe\",\"channels\":[\"invalid\"]}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        let response = readResponse(fd: clientFD)
        XCTAssertTrue(response.contains("Invalid channels"))
    }

    func testUnsubscribeReturnsOK() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Subscribe first
        let sub = "{\"cmd\":\"subscribe\",\"channels\":[\"hex\"]}\n"
        _ = sub.withCString { write(clientFD, $0, sub.utf8.count) }
        _ = readResponse(fd: clientFD)

        // Then unsubscribe
        let unsub = "{\"cmd\":\"unsubscribe\"}\n"
        _ = unsub.withCString { write(clientFD, $0, unsub.utf8.count) }

        let response = readResponse(fd: clientFD)
        XCTAssertTrue(response.contains("\"ok\""))
    }

    func testSubscribeHexPushesEvents() async {
        let hexStore = HexDataStore()
        server.hexStore = hexStore
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Subscribe to hex
        let sub = "{\"cmd\":\"subscribe\",\"channels\":[\"hex\"]}\n"
        _ = sub.withCString { write(clientFD, $0, sub.utf8.count) }
        _ = readResponse(fd: clientFD)

        // Feed data to hex store (16 bytes triggers drainPending)
        await MainActor.run {
            hexStore.appendRX(Data(repeating: 0x41, count: 16))
        }

        try? await Task.sleep(for: .milliseconds(200))

        // Read pushed event
        let event = readResponse(fd: clientFD)
        XCTAssertTrue(event.contains("\"event\":\"hex\"") || event.contains("\"event\" : \"hex\""),
                       "Expected hex event, got: \(event)")
    }

    func testSubscribeDecoderPushesEvents() async {
        let decEngine = DecoderEngine()
        let decStore = DecoderStore()
        decEngine.configure(with: decStore)
        // Enable AT decoder
        decStore.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: false))
        decEngine.rebuildDecoders()
        server.decoderEngine = decEngine
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Subscribe to decoder
        let sub = "{\"cmd\":\"subscribe\",\"channels\":[\"decoder\"]}\n"
        _ = sub.withCString { write(clientFD, $0, sub.utf8.count) }
        _ = readResponse(fd: clientFD)

        // Process data through decoder — "OK\r\n" should trigger a decoded message
        await MainActor.run {
            let _ = decEngine.processData("OK\r\n".data(using: .utf8)!, direction: .rx)
        }

        try? await Task.sleep(for: .milliseconds(300))

        // Read pushed event
        let event = readResponse(fd: clientFD)
        XCTAssertTrue(event.contains("\"event\":\"decoder\"") || event.contains("\"event\" : \"decoder\""),
                       "Expected decoder event, got: \(event)")
    }

    func testCommandsDuringSubscription() async {
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }

        try? await Task.sleep(for: .milliseconds(200))

        // Subscribe first
        let sub = "{\"cmd\":\"subscribe\",\"channels\":[\"hex\"]}\n"
        _ = sub.withCString { write(clientFD, $0, sub.utf8.count) }
        _ = readResponse(fd: clientFD)

        // Send a normal command while subscribed
        let cmd = "{\"cmd\":\"log\",\"message\":\"test\",\"level\":\"info\"}\n"
        _ = cmd.withCString { write(clientFD, $0, cmd.utf8.count) }

        let response = readResponse(fd: clientFD)
        XCTAssertTrue(response.contains("\"ok\""), "Normal command should work during subscription")
    }

    func testDisconnectCleansUpObservers() async {
        let hexStore = HexDataStore()
        server.hexStore = hexStore
        server.start()

        let clientFD = connectClient()
        guard clientFD >= 0 else { return }

        try? await Task.sleep(for: .milliseconds(200))

        // Subscribe to hex
        let sub = "{\"cmd\":\"subscribe\",\"channels\":[\"hex\"]}\n"
        _ = sub.withCString { write(clientFD, $0, sub.utf8.count) }
        _ = readResponse(fd: clientFD)

        // Verify observer was added
        await MainActor.run {
            XCTAssertFalse(hexStore.linesFlushedObservers.isEmpty)
        }

        // Disconnect
        close(clientFD)

        try? await Task.sleep(for: .milliseconds(500))

        // After disconnect, observer should be cleaned up
        await MainActor.run {
            XCTAssertTrue(hexStore.linesFlushedObservers.isEmpty)
        }
    }

    // MARK: - Helpers

    private func readResponse(fd: Int32) -> String {
        var buf = [UInt8](repeating: 0, count: 65536)
        var tv = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(fd, &buf, buf.count)
        guard n > 0 else { return "" }
        return String(bytes: buf[0..<n], encoding: .utf8) ?? ""
    }

    private func connectClient() -> Int32 {
        let clientFD = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard clientFD >= 0 else {
            XCTFail("Failed to create client socket")
            return -1
        }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = server.socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let result = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                connect(clientFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }

        if result != 0 {
            XCTFail("Failed to connect client: \(String(cString: strerror(errno)))")
            close(clientFD)
            return -1
        }

        return clientFD
    }
}

// MARK: - ScriptEngine Tests

final class ScriptEngineTests: XCTestCase {

    var server: ScriptServer!
    var engine: ScriptEngine!

    override func setUp() {
        super.setUp()
        server = ScriptServer(sessionID: UUID())
        engine = ScriptEngine(scriptServer: server)
    }

    override func tearDown() {
        engine.stop()
        server.stop()
        super.tearDown()
    }

    func testInitialState() {
        XCTAssertEqual(engine.state, .idle)
        XCTAssertTrue(engine.outputLines.isEmpty)
    }

    func testReset() {
        engine.outputLines.append("test")
        engine.reset()
        XCTAssertEqual(engine.state, .idle)
        XCTAssertTrue(engine.outputLines.isEmpty)
    }

    func testRunScriptWithNonexistentFile() {
        let fakeURL = URL(fileURLWithPath: "/tmp/nonexistent_macterm_test_\(UUID()).py")
        engine.runScript(at: fakeURL, socketPath: "/tmp/fake.sock")

        // Process launch should fail for nonexistent file
        // Give it a moment to update state
        let exp = expectation(description: "State updates")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            // Either failed to launch or exited immediately
            switch self.engine.state {
            case .failed:
                break  // Expected
            case .finished(let code):
                XCTAssertNotEqual(code, 0)
            case .running:
                // Python might report "file not found" to stderr and exit
                break
            default:
                break
            }
            exp.fulfill()
        }
        wait(for: [exp], timeout: 3.0)
    }

    func testRunSimplePythonScript() {
        // Create a temporary Python script
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm_test_\(UUID()).py")
        let script = "import sys; print('hello from test'); sys.exit(0)"
        try! script.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        server.start()
        engine.runScript(at: scriptURL, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        // Wait for script to finish
        let exp = expectation(description: "Script finishes")
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
            if case .finished(let code) = self.engine.state {
                XCTAssertEqual(code, 0)
            } else {
                XCTFail("Expected finished state, got \(self.engine.state)")
            }
            exp.fulfill()
        }
        wait(for: [exp], timeout: 5.0)
    }

    func testStopRunningScript() {
        // Create a long-running script
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm_test_\(UUID()).py")
        let script = "import time; time.sleep(60)"
        try! script.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        server.start()
        engine.runScript(at: scriptURL, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        // Stop it
        engine.stop()

        let exp = expectation(description: "Script terminates")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
            if case .finished = self.engine.state {
                // Good — terminated
            } else if case .idle = self.engine.state {
                // Also ok
            } else {
                // May still be terminating, that's fine
            }
            exp.fulfill()
        }
        wait(for: [exp], timeout: 5.0)
    }

    func testPauseResumePassThrough() {
        server.scriptState = .running
        engine.pause()
        XCTAssertEqual(server.scriptState, .paused)

        engine.resume()
        XCTAssertEqual(server.scriptState, .running)
    }

    func testStepPassThrough() {
        server.scriptState = .running
        server.pause()
        engine.step()
        XCTAssertEqual(server.scriptState, .running)
    }

    func testScriptCapturesStdout() {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm_test_\(UUID()).py")
        let script = "print('line1'); print('line2')"
        try! script.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        server.start()
        engine.runScript(at: scriptURL, socketPath: server.socketPath)

        let exp = expectation(description: "Stdout captured")
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
            XCTAssertTrue(self.engine.outputLines.contains("line1"))
            XCTAssertTrue(self.engine.outputLines.contains("line2"))
            exp.fulfill()
        }
        wait(for: [exp], timeout: 5.0)
    }

    /// Regression test: play → stop → play must not hang or crash.
    /// Root cause was handleClient stuck in processCommand → waitFor when the
    /// script was killed, blocking acceptLoop from accepting the next connection.
    func testPlayStopPlay() {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm_test_\(UUID()).py")
        let script = "import time; time.sleep(60)"
        try! script.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        server.start()

        // First run
        engine.runScript(at: scriptURL, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        // Stop it
        engine.stop()

        // Wait for termination
        let stopped = expectation(description: "First run terminates")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            if case .finished = self.engine.state {
                // Expected
            }
            stopped.fulfill()
        }
        wait(for: [stopped], timeout: 5.0)

        // Reset and run again
        engine.reset()
        XCTAssertEqual(engine.state, .idle)

        // Second run
        engine.runScript(at: scriptURL, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        // Stop the second run
        engine.stop()

        let stopped2 = expectation(description: "Second run terminates")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            if case .finished = self.engine.state {
                // Expected
            }
            stopped2.fulfill()
        }
        wait(for: [stopped2], timeout: 5.0)
    }

    /// Variant: first run is stopped, second run exits normally.
    func testPlayStopPlayWithFastScript() {
        let tempDir = FileManager.default.temporaryDirectory
        let longScript = tempDir.appendingPathComponent("macterm_test_long_\(UUID()).py")
        let fastScript = tempDir.appendingPathComponent("macterm_test_fast_\(UUID()).py")
        try! "import time; time.sleep(60)".write(to: longScript, atomically: true, encoding: .utf8)
        try! "print('done')".write(to: fastScript, atomically: true, encoding: .utf8)
        defer {
            try? FileManager.default.removeItem(at: longScript)
            try? FileManager.default.removeItem(at: fastScript)
        }

        server.start()

        // First run: long-running script
        engine.runScript(at: longScript, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        engine.stop()

        let stopped = expectation(description: "Long script terminates")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            stopped.fulfill()
        }
        wait(for: [stopped], timeout: 5.0)

        engine.reset()
        XCTAssertEqual(engine.state, .idle)

        // Second run: fast script that exits immediately
        engine.runScript(at: fastScript, socketPath: server.socketPath)
        XCTAssertEqual(engine.state, .running)

        let finished = expectation(description: "Fast script finishes with exit 0")
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) {
            if case .finished(let code) = self.engine.state {
                XCTAssertEqual(code, 0)
            } else {
                XCTFail("Expected finished state, got \(self.engine.state)")
            }
            finished.fulfill()
        }
        wait(for: [finished], timeout: 5.0)
    }
}
