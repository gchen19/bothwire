import XCTest
@testable import MacTerm

final class AppControlServerTests: XCTestCase {

    var server: AppControlServer!
    var sessionStore: SessionStore!
    var portManager: SerialPortManager!
    var profileStore: ProfileStore!
    var tmpDir: URL!
    var testSocketPath: String!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("macterm-test-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)

        testSocketPath = "/tmp/macterm-test-\(UUID().uuidString).sock"

        sessionStore = SessionStore()
        portManager = SerialPortManager()
        profileStore = ProfileStore(fileURL: tmpDir.appendingPathComponent("profiles.json"))

        server = AppControlServer(socketPath: testSocketPath)
        server.sessionStore = sessionStore
        server.portManager = portManager
        server.profileStore = profileStore
    }

    override func tearDown() {
        server.stop()
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    // MARK: - Server Lifecycle

    func testStartCreatesSocket() {
        server.start()
        XCTAssertTrue(server.isRunning)
        XCTAssertTrue(FileManager.default.fileExists(atPath: testSocketPath))
    }

    func testStopRemovesSocket() {
        server.start()
        server.stop()
        XCTAssertFalse(server.isRunning)
        XCTAssertFalse(FileManager.default.fileExists(atPath: testSocketPath))
    }

    func testRestartCycle() {
        server.start()
        XCTAssertTrue(server.isRunning)
        server.stop()
        XCTAssertFalse(server.isRunning)

        server.start()
        XCTAssertTrue(server.isRunning)
        server.stop()
    }

    func testStaleSocketCleanup() {
        // Create a stale socket file
        FileManager.default.createFile(atPath: testSocketPath, contents: nil)
        XCTAssertTrue(FileManager.default.fileExists(atPath: testSocketPath))

        server.start()
        XCTAssertTrue(server.isRunning)
    }

    func testInitialState() {
        XCTAssertFalse(server.isRunning)
        XCTAssertEqual(server.connectedClients, 0)
    }

    // MARK: - Multi-Client

    func testMultipleClientsConnect() async {
        server.start()

        let fd1 = connectClient()
        guard fd1 >= 0 else { return }
        defer { close(fd1) }

        let fd2 = connectClient()
        guard fd2 >= 0 else { return }
        defer { close(fd2) }

        try? await Task.sleep(for: .milliseconds(300))

        await MainActor.run {
            XCTAssertEqual(server.connectedClients, 2)
        }
    }

    func testClientDisconnectDecrementsCount() async {
        server.start()

        let fd1 = connectClient()
        guard fd1 >= 0 else { return }

        let fd2 = connectClient()
        guard fd2 >= 0 else { return }
        defer { close(fd2) }

        try? await Task.sleep(for: .milliseconds(300))

        // Disconnect first client
        close(fd1)

        try? await Task.sleep(for: .milliseconds(800))

        await MainActor.run {
            XCTAssertEqual(server.connectedClients, 1)
        }
    }

    // MARK: - list_sessions

    func testListSessionsEmpty() async {
        server.start()
        let response = await sendCommand(["cmd": "list_sessions"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let sessions = response?["sessions"] as? [[String: Any]]
        XCTAssertNotNil(sessions)
        XCTAssertEqual(sessions?.count, 0)
    }

    @MainActor
    func testListSessionsWithSessions() async {
        let config = SessionConfig(name: "Test Shell", connectionType: .shell)
        sessionStore.add(config)

        server.start()
        let response = await sendCommand(["cmd": "list_sessions"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let sessions = response?["sessions"] as? [[String: Any]]
        XCTAssertEqual(sessions?.count, 1)
        XCTAssertEqual(sessions?[0]["name"] as? String, "Test Shell")
        XCTAssertEqual(sessions?[0]["type"] as? String, "Local Shell")
        XCTAssertEqual(sessions?[0]["selected"] as? Bool, true)
    }

    // MARK: - create_session

    func testCreateShellSession() async {
        server.start()
        let response = await sendCommand(["cmd": "create_session", "type": "Local Shell", "name": "CLI Shell"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(response?["session_id"] as? String)
        // Shell sessions don't have socket_path
        XCTAssertNil(response?["socket_path"])

        await MainActor.run {
            XCTAssertEqual(sessionStore.sessions.count, 1)
            XCTAssertEqual(sessionStore.sessions[0].name, "CLI Shell")
            XCTAssertEqual(sessionStore.sessions[0].connectionType, .shell)
        }
    }

    func testCreateSerialSession() async {
        server.start()
        let response = await sendCommand([
            "cmd": "create_session",
            "type": "Serial",
            "name": "My Serial",
            "serial_port": "/dev/cu.test",
            "baud_rate": 9600
        ])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(response?["session_id"])
        XCTAssertNotNil(response?["socket_path"] as? String)

        await MainActor.run {
            XCTAssertEqual(sessionStore.sessions.count, 1)
            XCTAssertEqual(sessionStore.sessions[0].connectionType, .serial)
            XCTAssertEqual(sessionStore.sessions[0].serialPort, "/dev/cu.test")
            XCTAssertEqual(sessionStore.sessions[0].baudRate, 9600)
        }
    }

    func testCreateSSHSession() async {
        server.start()
        let response = await sendCommand([
            "cmd": "create_session",
            "type": "SSH",
            "host": "example.com",
            "port": 2222,
            "username": "user"
        ])
        XCTAssertEqual(response?["ok"] as? Bool, true)

        await MainActor.run {
            XCTAssertEqual(sessionStore.sessions.count, 1)
            XCTAssertEqual(sessionStore.sessions[0].connectionType, .ssh)
            XCTAssertEqual(sessionStore.sessions[0].host, "example.com")
            XCTAssertEqual(sessionStore.sessions[0].port, 2222)
            XCTAssertEqual(sessionStore.sessions[0].username, "user")
        }
    }

    func testCreateSessionMissingType() async {
        server.start()
        let response = await sendCommand(["cmd": "create_session", "name": "No Type"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
        XCTAssertNotNil(response?["error"])
    }

    func testCreateSessionInvalidType() async {
        server.start()
        let response = await sendCommand(["cmd": "create_session", "type": "Telnet"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
        let error = response?["error"] as? String ?? ""
        XCTAssertTrue(error.contains("Invalid type"))
    }

    // MARK: - close_session

    @MainActor
    func testCloseSession() async {
        let config = SessionConfig(name: "ToClose", connectionType: .shell)
        let id = config.id
        sessionStore.add(config)

        server.start()
        let response = await sendCommand(["cmd": "close_session", "session_id": id.uuidString])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertEqual(sessionStore.sessions.count, 0)
    }

    func testCloseSessionNotFound() async {
        server.start()
        let response = await sendCommand(["cmd": "close_session", "session_id": UUID().uuidString])
        XCTAssertEqual(response?["ok"] as? Bool, false)
        XCTAssertNotNil(response?["error"])
    }

    func testCloseSessionMissingID() async {
        server.start()
        let response = await sendCommand(["cmd": "close_session"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - select_session

    @MainActor
    func testSelectSession() async {
        let config1 = SessionConfig(name: "S1", connectionType: .shell)
        let config2 = SessionConfig(name: "S2", connectionType: .shell)
        sessionStore.add(config1)
        sessionStore.add(config2)
        // config2 is now selected (add selects it)
        XCTAssertEqual(sessionStore.selectedSessionID, config2.id)

        server.start()
        let response = await sendCommand(["cmd": "select_session", "session_id": config1.id.uuidString])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertEqual(sessionStore.selectedSessionID, config1.id)
    }

    func testSelectSessionNotFound() async {
        server.start()
        let response = await sendCommand(["cmd": "select_session", "session_id": UUID().uuidString])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - active_session

    func testActiveSessionNone() async {
        server.start()
        let response = await sendCommand(["cmd": "active_session"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        // session should be NSNull
        XCTAssertTrue(response?["session"] is NSNull)
    }

    @MainActor
    func testActiveSessionExists() async {
        let config = SessionConfig(name: "Active", connectionType: .shell)
        sessionStore.add(config)

        server.start()
        let response = await sendCommand(["cmd": "active_session"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let session = response?["session"] as? [String: Any]
        XCTAssertNotNil(session)
        XCTAssertEqual(session?["name"] as? String, "Active")
    }

    // MARK: - list_ports

    func testListPorts() async {
        server.start()
        let response = await sendCommand(["cmd": "list_ports"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(response?["ports"] as? [String])
    }

    // MARK: - list_profiles

    func testListProfilesEmpty() async {
        server.start()
        let response = await sendCommand(["cmd": "list_profiles"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let profiles = response?["profiles"] as? [[String: Any]]
        XCTAssertEqual(profiles?.count, 0)
    }

    @MainActor
    func testListProfilesWithData() async {
        let profile = ConnectionProfile(name: "My Profile", connectionType: "Serial")
        profileStore.save(profile)

        server.start()
        let response = await sendCommand(["cmd": "list_profiles"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let profiles = response?["profiles"] as? [[String: Any]]
        XCTAssertEqual(profiles?.count, 1)
        XCTAssertEqual(profiles?[0]["name"] as? String, "My Profile")
        XCTAssertEqual(profiles?[0]["type"] as? String, "Serial")
    }

    // MARK: - connect_profile

    @MainActor
    func testConnectProfileByName() async {
        var profile = ConnectionProfile(name: "Quick Shell", connectionType: "Local Shell")
        profileStore.save(profile)

        server.start()
        let response = await sendCommand(["cmd": "connect_profile", "name": "Quick Shell"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(response?["session_id"])
        XCTAssertEqual(sessionStore.sessions.count, 1)
        XCTAssertEqual(sessionStore.sessions[0].connectionType, .shell)
    }

    @MainActor
    func testConnectProfileByID() async {
        let profile = ConnectionProfile(name: "By ID", connectionType: "Local Shell")
        profileStore.save(profile)

        server.start()
        let response = await sendCommand(["cmd": "connect_profile", "profile_id": profile.id.uuidString])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(response?["session_id"])
    }

    func testConnectProfileNotFound() async {
        server.start()
        let response = await sendCommand(["cmd": "connect_profile", "name": "Nonexistent"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    func testConnectProfileMissingFields() async {
        server.start()
        let response = await sendCommand(["cmd": "connect_profile"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - app_status

    @MainActor
    func testAppStatus() async {
        sessionStore.add(SessionConfig(name: "S1", connectionType: .shell))
        let profile = ConnectionProfile(name: "P1", connectionType: "Serial")
        profileStore.save(profile)

        server.start()
        let response = await sendCommand(["cmd": "app_status"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertEqual(response?["version"] as? String, "1.0")
        XCTAssertEqual(response?["session_count"] as? Int, 1)
        XCTAssertEqual(response?["profile_count"] as? Int, 1)
        XCTAssertNotNil(response?["connected_clients"])
    }

    // MARK: - Error Handling

    func testUnknownCommand() async {
        server.start()
        let response = await sendCommand(["cmd": "bogus_command"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
        let error = response?["error"] as? String ?? ""
        XCTAssertTrue(error.contains("Unknown command"))
    }

    func testInvalidJSON() async {
        server.start()
        let response = await sendRaw("not valid json\n")
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    func testMissingCmdField() async {
        server.start()
        let response = await sendCommand(["foo": "bar"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - Socket Path in Responses

    @MainActor
    func testSerialSessionIncludesSocketPath() async {
        let config = SessionConfig(name: "Serial", connectionType: .serial)
        sessionStore.add(config)

        server.start()
        let response = await sendCommand(["cmd": "list_sessions"])
        let sessions = response?["sessions"] as? [[String: Any]]
        XCTAssertNotNil(sessions?[0]["socket_path"] as? String)
    }

    @MainActor
    func testShellSessionExcludesSocketPath() async {
        let config = SessionConfig(name: "Shell", connectionType: .shell)
        sessionStore.add(config)

        server.start()
        let response = await sendCommand(["cmd": "list_sessions"])
        let sessions = response?["sessions"] as? [[String: Any]]
        XCTAssertNil(sessions?[0]["socket_path"])
    }

    // MARK: - Helpers

    private func connectClient() -> Int32 {
        let clientFD = socket(AF_UNIX, SOCK_STREAM, 0)
        guard clientFD >= 0 else {
            XCTFail("Failed to create client socket")
            return -1
        }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = testSocketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let result = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.connect(clientFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }

        if result != 0 {
            XCTFail("Failed to connect client: \(String(cString: strerror(errno)))")
            close(clientFD)
            return -1
        }

        return clientFD
    }

    private func sendCommand(_ dict: [String: Any]) async -> [String: Any]? {
        // Wait for server accept loop to be ready (Task.detached may not run immediately in CI)
        try? await Task.sleep(for: .milliseconds(500))

        let fd = connectClient()
        guard fd >= 0 else { return nil }
        defer { close(fd) }

        // Give the server time to accept and start handling
        try? await Task.sleep(for: .milliseconds(300))

        guard let jsonData = try? JSONSerialization.data(withJSONObject: dict),
              let jsonStr = String(data: jsonData, encoding: .utf8) else {
            XCTFail("Failed to encode command")
            return nil
        }

        let cmd = jsonStr + "\n"
        _ = cmd.withCString { write(fd, $0, cmd.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 8192)
        var tv = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(fd, &buf, buf.count)
        guard n > 0 else {
            XCTFail("No response received")
            return nil
        }

        let responseStr = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        // Strip trailing newline
        let trimmed = responseStr.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let responseData = trimmed.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: responseData) as? [String: Any] else {
            XCTFail("Failed to parse response: \(responseStr)")
            return nil
        }
        return json
    }

    private func sendRaw(_ text: String) async -> [String: Any]? {
        try? await Task.sleep(for: .milliseconds(500))

        let fd = connectClient()
        guard fd >= 0 else { return nil }
        defer { close(fd) }

        try? await Task.sleep(for: .milliseconds(300))

        _ = text.withCString { write(fd, $0, text.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 8192)
        var tv = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        let n = read(fd, &buf, buf.count)
        guard n > 0 else { return nil }

        let responseStr = String(bytes: buf[0..<n], encoding: .utf8) ?? ""
        let trimmed = responseStr.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let responseData = trimmed.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: responseData) as? [String: Any] else {
            return nil
        }
        return json
    }
}
