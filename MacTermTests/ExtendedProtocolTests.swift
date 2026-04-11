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

/// Tests for Phase 2 extended ScriptServer commands: hex, decoders, logging, config, info.
final class ExtendedProtocolTests: XCTestCase {

    var server: ScriptServer!
    var sessionID: UUID!
    var hexStore: HexDataStore!
    var decoderEngine: DecoderEngine!
    var decoderStore: DecoderStore!
    var tempDir: URL!

    override func setUp() {
        super.setUp()
        sessionID = UUID()
        server = ScriptServer(sessionID: sessionID)
        hexStore = HexDataStore(skipTimers: true)
        hexStore.isViewVisible = true
        decoderEngine = DecoderEngine()
        decoderEngine.isViewVisible = true

        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("macterm-ext-test-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)

        let storeURL = tempDir.appendingPathComponent("decoders.json")
        let decodersDir = tempDir.appendingPathComponent("decoders")
        decoderStore = DecoderStore(fileURL: storeURL, decodersDir: decodersDir)
        decoderEngine.configure(with: decoderStore)

        server.hexStore = hexStore
        server.decoderEngine = decoderEngine
        server.decoderStore = decoderStore
    }

    override func tearDown() {
        server.stop()
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - Hex Dump

    func testHexDumpEmpty() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "hex_dump"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let entries = response?["entries"] as? [[String: Any]]
        XCTAssertEqual(entries?.count, 0)
        XCTAssertEqual(response?["rx_bytes"] as? Int, 0)
        XCTAssertEqual(response?["tx_bytes"] as? Int, 0)
    }

    func testHexDumpWithData() async {
        // Add some hex data
        hexStore.appendRX(Data([0x48, 0x65, 0x6C, 0x6C, 0x6F]))
        hexStore.appendTX(Data([0x41, 0x54]))
        hexStore.flushPending()
        hexStore.publishStaged()

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "hex_dump"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let entries = response?["entries"] as? [[String: Any]]
        XCTAssertEqual(entries?.count, 2)
        XCTAssertEqual(response?["rx_bytes"] as? Int, 5)
        XCTAssertEqual(response?["tx_bytes"] as? Int, 2)
    }

    func testHexDumpLast() async {
        // Add multiple lines
        hexStore.appendRX(Data(repeating: 0x41, count: 16))
        hexStore.appendRX(Data(repeating: 0x42, count: 16))
        hexStore.appendRX(Data(repeating: 0x43, count: 16))
        hexStore.flushPending()
        hexStore.publishStaged()

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "hex_dump", "last": 1])
        let entries = response?["entries"] as? [[String: Any]]
        XCTAssertEqual(entries?.count, 1)
    }

    // MARK: - Hex Clear

    func testHexClear() async {
        hexStore.appendRX(Data([0x48, 0x65]))
        hexStore.flushPending()
        hexStore.publishStaged()
        XCTAssertFalse(hexStore.lines.isEmpty)

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "hex_clear"])
        XCTAssertEqual(response?["ok"] as? Bool, true)

        try? await Task.sleep(for: .milliseconds(100))
        await MainActor.run {
            XCTAssertTrue(hexStore.lines.isEmpty)
        }
    }

    // MARK: - Decoder List

    func testDecoderList() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_list"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let decoders = response?["decoders"] as? [[String: Any]]
        XCTAssertNotNil(decoders)
        // Should have at least AT commands and NMEA built-in decoders
        XCTAssertTrue((decoders?.count ?? 0) >= 2)

        // Check structure
        if let first = decoders?.first {
            XCTAssertNotNil(first["id"] as? String)
            XCTAssertNotNil(first["name"] as? String)
            XCTAssertNotNil(first["enabled"])
            XCTAssertNotNil(first["ansi_injection"])
        }
    }

    // MARK: - Decoder Enable/Disable

    func testDecoderEnable() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_enable", "id": "at-commands"])
        XCTAssertEqual(response?["ok"] as? Bool, true)

        try? await Task.sleep(for: .milliseconds(100))
        await MainActor.run {
            let config = decoderStore.config(for: "at-commands")
            XCTAssertTrue(config.enabled)
        }
    }

    func testDecoderDisable() async {
        // Enable first
        await MainActor.run {
            var config = decoderStore.config(for: "at-commands")
            config.enabled = true
            decoderStore.updateConfig(config)
        }

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_disable", "id": "at-commands"])
        XCTAssertEqual(response?["ok"] as? Bool, true)

        try? await Task.sleep(for: .milliseconds(100))
        await MainActor.run {
            let config = decoderStore.config(for: "at-commands")
            XCTAssertFalse(config.enabled)
        }
    }

    func testDecoderEnableMissingID() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_enable"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - Decoder Messages

    func testDecoderMessagesEmpty() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_messages"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        let messages = response?["messages"] as? [[String: Any]]
        XCTAssertEqual(messages?.count, 0)
        XCTAssertEqual(response?["total"] as? Int, 0)
    }

    func testDecoderMessagesWithLimit() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "decoder_messages", "limit": 5])
        XCTAssertEqual(response?["ok"] as? Bool, true)
    }

    // MARK: - Log Start/Stop

    func testLogStart() async {
        let logPath = tempDir.appendingPathComponent("test.log").path

        var callbackCalled = false
        server.onLogStateChanged = { isOn, url, format in
            callbackCalled = isOn
        }

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: [
            "cmd": "log_start",
            "path": logPath,
            "timestamped": true
        ])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNotNil(server.sessionLogger)
        XCTAssertTrue(server.sessionLogger?.isActive == true)

        try? await Task.sleep(for: .milliseconds(100))
        await MainActor.run {
            XCTAssertTrue(callbackCalled)
        }

        // Clean up
        server.sessionLogger?.stop()
    }

    func testLogStop() async {
        let logPath = tempDir.appendingPathComponent("test2.log").path
        let logger = SessionLogger(fileURL: URL(fileURLWithPath: logPath), format: .raw)
        try? logger.start()
        server.sessionLogger = logger

        var callbackStopped = false
        server.onLogStateChanged = { isOn, _, _ in
            if !isOn { callbackStopped = true }
        }

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "log_stop"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertNil(server.sessionLogger)

        try? await Task.sleep(for: .milliseconds(100))
        await MainActor.run {
            XCTAssertTrue(callbackStopped)
        }
    }

    func testLogStartMissingPath() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "log_start"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    func testLogStopWhenNotLogging() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "log_stop"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - Config Get (no connection)

    func testConfigGetNoConnection() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "config_get"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
        let error = response?["error"] as? String
        XCTAssertTrue(error?.contains("No serial connection") == true)
    }

    // MARK: - Config Update (no connection)

    func testConfigUpdateNoConnection() async {
        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "config_update", "baud_rate": 9600])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    // MARK: - Session Info

    func testSessionInfoNoConfig() async {
        server.sessionConfig = nil

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "session_info"])
        XCTAssertEqual(response?["ok"] as? Bool, false)
    }

    func testSessionInfoWithConfig() async {
        let config = SessionConfig(name: "Test Serial", connectionType: .serial)
        server.sessionConfig = config

        server.start()
        let clientFD = connectClient()
        guard clientFD >= 0 else { return }
        defer { close(clientFD) }
        try? await Task.sleep(for: .milliseconds(200))

        let response = sendCommand(fd: clientFD, cmd: ["cmd": "session_info"])
        XCTAssertEqual(response?["ok"] as? Bool, true)
        XCTAssertEqual(response?["name"] as? String, "Test Serial")
        XCTAssertEqual(response?["type"] as? String, "Serial")
        XCTAssertEqual(response?["connected"] as? Bool, false)
        XCTAssertEqual(response?["bytes_sent"] as? Int, 0)
        XCTAssertEqual(response?["bytes_received"] as? Int, 0)
    }

    // MARK: - Helpers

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

    private func sendCommand(fd: Int32, cmd: [String: Any]) -> [String: Any]? {
        guard let data = try? JSONSerialization.data(withJSONObject: cmd),
              let str = String(data: data, encoding: .utf8) else { return nil }

        let line = str + "\n"
        _ = line.withCString { write(fd, $0, line.utf8.count) }

        var buf = [UInt8](repeating: 0, count: 262144)
        var tv = timeval(tv_sec: 5, tv_usec: 0)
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
