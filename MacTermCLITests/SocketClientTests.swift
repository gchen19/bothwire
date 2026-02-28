import XCTest

/// Tests for SocketClient and OutputFormatter.
/// Uses a real Unix domain socket server to verify JSON round-trips.
final class SocketClientTests: XCTestCase {

    var socketPath: String!
    var serverFD: Int32 = -1
    var serverTask: Task<Void, Never>?

    override func setUp() {
        super.setUp()
        socketPath = "/tmp/macterm-cli-test-\(UUID().uuidString).sock"
    }

    override func tearDown() {
        serverTask?.cancel()
        if serverFD >= 0 {
            close(serverFD)
            serverFD = -1
        }
        unlink(socketPath)
        super.tearDown()
    }

    // MARK: - SocketClient Tests

    func testSendAndReceiveJSON() throws {
        startMockServer { _ in
            return ["ok": true, "message": "hello"]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "test"])
        XCTAssertEqual(response["ok"] as? Bool, true)
        XCTAssertEqual(response["message"] as? String, "hello")
    }

    func testSendWithNestedResponse() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "sessions": [
                    ["id": "abc", "name": "Test", "type": "Serial"]
                ]
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "list_sessions"])
        XCTAssertEqual(response["ok"] as? Bool, true)
        let sessions = response["sessions"] as? [[String: Any]]
        XCTAssertEqual(sessions?.count, 1)
        XCTAssertEqual(sessions?[0]["name"] as? String, "Test")
    }

    func testConnectionToNonExistentSocket() {
        let client = SocketClient(socketPath: "/tmp/nonexistent-\(UUID()).sock")
        XCTAssertThrowsError(try client.send(["cmd": "test"])) { error in
            XCTAssertTrue("\(error)".contains("Cannot connect"))
        }
    }

    func testIsAvailable() {
        let client = SocketClient(socketPath: socketPath)
        XCTAssertFalse(client.isAvailable)

        startMockServer { _ in ["ok": true] }
        XCTAssertTrue(client.isAvailable)
    }

    func testErrorResponse() throws {
        startMockServer { _ in
            return ["ok": false, "error": "Something went wrong"]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "test"])
        XCTAssertEqual(response["ok"] as? Bool, false)
        XCTAssertEqual(response["error"] as? String, "Something went wrong")
    }

    func testMultipleCommandsOnSeparateConnections() throws {
        var callCount = 0
        startMockServer { _ in
            callCount += 1
            return ["ok": true, "count": callCount]
        }

        let client = SocketClient(socketPath: socketPath)

        let r1 = try client.send(["cmd": "first"])
        XCTAssertEqual(r1["ok"] as? Bool, true)

        let r2 = try client.send(["cmd": "second"])
        XCTAssertEqual(r2["ok"] as? Bool, true)
    }

    func testCommandPassedCorrectly() throws {
        var receivedCmd: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "list_ports", "extra": "data"])

        // Give mock server time to process
        Thread.sleep(forTimeInterval: 0.1)
        XCTAssertEqual(receivedCmd, "list_ports")
    }

    // MARK: - OutputFormatter Tests

    func testJSONOutput() {
        let fmt = OutputFormatter(jsonMode: true)
        // Just verify it doesn't crash — output goes to stdout
        fmt.printResult(["ok": true, "data": "test"])
        fmt.printError("test error")
        fmt.printSuccess("test success")
    }

    func testHumanOutput() {
        let fmt = OutputFormatter(jsonMode: false)
        fmt.printError("test error")
        fmt.printSuccess("test success")
    }

    func testTableFormatting() {
        let fmt = OutputFormatter(jsonMode: false)
        fmt.printTable(headers: ["A", "B"], rows: [["1", "2"], ["long value", "x"]])
    }

    func testEmptyTablePrintsNothing() {
        let fmt = OutputFormatter(jsonMode: false)
        fmt.printTable(headers: ["A", "B"], rows: [])
    }

    // MARK: - validateResponse Tests

    func testValidateResponseSuccess() {
        XCTAssertNoThrow(try validateResponse(["ok": true]))
    }

    func testValidateResponseFailure() {
        XCTAssertThrowsError(try validateResponse(["ok": false, "error": "bad"])) { error in
            XCTAssertTrue("\(error)".contains("bad"))
        }
    }

    func testValidateResponseMissingOK() {
        XCTAssertThrowsError(try validateResponse(["data": "test"]))
    }

    // MARK: - CLIError Tests

    func testCLIErrorDescriptions() {
        XCTAssertTrue(CLIError.connectionFailed("/tmp/test.sock").description.contains("MacTerm running"))
        XCTAssertTrue(CLIError.socketError("timeout").description.contains("timeout"))
        XCTAssertTrue(CLIError.serverError("not found").description.contains("not found"))
        XCTAssertTrue(CLIError.missingField("port").description.contains("port"))
    }

    // MARK: - Mock Server

    /// Starts a simple Unix domain socket server that accepts one client at a time,
    /// reads a JSON command, calls the handler, and sends back the response.
    private func startMockServer(handler: @escaping ([String: Any]) -> [String: Any]) {
        serverFD = socket(AF_UNIX, SOCK_STREAM, 0)
        guard serverFD >= 0 else { XCTFail("Failed to create socket"); return }

        unlink(socketPath)

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let bindResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.bind(serverFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bindResult == 0 else { XCTFail("Failed to bind"); return }
        guard listen(serverFD, 5) == 0 else { XCTFail("Failed to listen"); return }

        let fd = serverFD
        serverTask = Task.detached { [weak self] in
            while !Task.isCancelled {
                guard let self = self, fd >= 0 else { break }

                var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let pr = poll(&pfd, 1, 500)
                if pr <= 0 { continue }

                let clientFD = accept(fd, nil, nil)
                guard clientFD >= 0 else { continue }

                // Read command
                var buf = [UInt8](repeating: 0, count: 65536)
                var tv = timeval(tv_sec: 5, tv_usec: 0)
                setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
                let n = read(clientFD, &buf, buf.count)
                if n > 0 {
                    let str = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
                    let trimmed = str.trimmingCharacters(in: .whitespacesAndNewlines)
                    if let data = trimmed.data(using: .utf8),
                       let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                        let response = handler(json)
                        if let respData = try? JSONSerialization.data(withJSONObject: response),
                           let respStr = String(data: respData, encoding: .utf8) {
                            let line = respStr + "\n"
                            _ = line.withCString { write(clientFD, $0, line.utf8.count) }
                        }
                    }
                }

                close(clientFD)
            }
        }

        // Give server time to start listening
        Thread.sleep(forTimeInterval: 0.05)
    }
}
