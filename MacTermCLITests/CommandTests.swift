import XCTest

/// Tests CLI command logic by verifying they send the correct socket commands
/// and produce proper output formatting.
final class CommandTests: XCTestCase {

    var socketPath: String!
    var serverFD: Int32 = -1
    var serverTask: Task<Void, Never>?

    override func setUp() {
        super.setUp()
        socketPath = "/tmp/macterm-cli-cmd-test-\(UUID().uuidString).sock"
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

    // MARK: - Sessions Commands

    func testSessionsListSendsCorrectCommand() throws {
        var receivedCmd: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            return ["ok": true, "sessions": []]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "list_sessions"])
        XCTAssertEqual(receivedCmd, "list_sessions")
        XCTAssertEqual(response["ok"] as? Bool, true)
    }

    func testSessionsListParsesSessionArray() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "sessions": [
                    ["id": "11111111-2222-3333-4444-555555555555",
                     "name": "My Serial",
                     "type": "Serial",
                     "selected": true,
                     "socket_path": "/tmp/macterm-11111111-2222-3333-4444-555555555555.sock"],
                    ["id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                     "name": "Shell",
                     "type": "Local Shell",
                     "selected": false]
                ]
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "list_sessions"])
        let sessions = response["sessions"] as? [[String: Any]]
        XCTAssertEqual(sessions?.count, 2)
        XCTAssertEqual(sessions?[0]["selected"] as? Bool, true)
        XCTAssertEqual(sessions?[1]["type"] as? String, "Local Shell")
    }

    func testCreateSerialSessionFields() throws {
        var receivedFields: [String: Any]?
        startMockServer { cmd in
            receivedFields = cmd
            return ["ok": true, "session_id": UUID().uuidString, "socket_path": "/tmp/test.sock"]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send([
            "cmd": "create_session",
            "type": "Serial",
            "serial_port": "/dev/cu.test",
            "baud_rate": 9600,
            "data_bits": 8,
            "stop_bits": "1",
            "parity": "None"
        ])

        XCTAssertEqual(receivedFields?["type"] as? String, "Serial")
        XCTAssertEqual(receivedFields?["serial_port"] as? String, "/dev/cu.test")
        XCTAssertEqual(receivedFields?["baud_rate"] as? Int, 9600)
    }

    func testCloseSessionSendsID() throws {
        var receivedID: String?
        startMockServer { cmd in
            receivedID = cmd["session_id"] as? String
            return ["ok": true]
        }

        let testID = UUID().uuidString
        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "close_session", "session_id": testID])
        XCTAssertEqual(receivedID, testID)
    }

    func testSelectSessionSendsID() throws {
        var receivedID: String?
        startMockServer { cmd in
            receivedID = cmd["session_id"] as? String
            return ["ok": true]
        }

        let testID = UUID().uuidString
        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "select_session", "session_id": testID])
        XCTAssertEqual(receivedID, testID)
    }

    // MARK: - Ports Command

    func testListPortsResponse() throws {
        startMockServer { _ in
            return ["ok": true, "ports": ["/dev/cu.usbserial-1420", "/dev/cu.Bluetooth-Incoming-Port"]]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "list_ports"])
        let ports = response["ports"] as? [String]
        XCTAssertEqual(ports?.count, 2)
        XCTAssertTrue(ports?.contains("/dev/cu.usbserial-1420") == true)
    }

    // MARK: - Send Command

    func testSendTextCommand() throws {
        var receivedData: String?
        startMockServer { cmd in
            receivedData = cmd["data"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "send", "data": "AT\r\n"])
        XCTAssertEqual(receivedData, "AT\r\n")
    }

    func testSendHexCommand() throws {
        var receivedCmd: String?
        var receivedData: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            receivedData = cmd["data"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "send_hex", "data": "FF 01 03"])
        XCTAssertEqual(receivedCmd, "send_hex")
        XCTAssertEqual(receivedData, "FF 01 03")
    }

    // MARK: - Receive / Wait-for

    func testWaitForCommand() throws {
        startMockServer { cmd in
            let pattern = cmd["pattern"] as? String ?? ""
            return ["ok": true, "match": pattern, "buffer": "AT\r\n\(pattern)\r\n"]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "wait_for", "pattern": "OK", "timeout": 5.0])
        XCTAssertEqual(response["ok"] as? Bool, true)
        XCTAssertEqual(response["match"] as? String, "OK")
    }

    func testWaitForTimeout() throws {
        startMockServer { _ in
            return ["ok": false, "error": "timeout", "buffer": "partial data"]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "wait_for", "pattern": "OK", "timeout": 0.1])
        XCTAssertEqual(response["ok"] as? Bool, false)
        XCTAssertEqual(response["error"] as? String, "timeout")
        XCTAssertEqual(response["buffer"] as? String, "partial data")
    }

    // MARK: - Buffer Command

    func testGetBufferCommand() throws {
        startMockServer { cmd in
            let clear = cmd["clear"] as? Bool ?? false
            return ["ok": true, "buffer": "buffered data", "cleared": clear]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "get_buffer", "clear": true])
        XCTAssertEqual(response["ok"] as? Bool, true)
        XCTAssertEqual(response["buffer"] as? String, "buffered data")
    }

    // MARK: - Modem Commands

    func testModemStatusResponse() throws {
        startMockServer { _ in
            return ["ok": true, "cts": true, "dsr": false, "dcd": true, "ri": false]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "modem_status"])
        XCTAssertEqual(response["cts"] as? Bool, true)
        XCTAssertEqual(response["dsr"] as? Bool, false)
        XCTAssertEqual(response["dcd"] as? Bool, true)
        XCTAssertEqual(response["ri"] as? Bool, false)
    }

    func testSetDTRCommand() throws {
        var receivedEnabled: Bool?
        startMockServer { cmd in
            receivedEnabled = cmd["enabled"] as? Bool
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "set_dtr", "enabled": true])
        XCTAssertEqual(receivedEnabled, true)
    }

    func testSetRTSCommand() throws {
        var receivedEnabled: Bool?
        startMockServer { cmd in
            receivedEnabled = cmd["enabled"] as? Bool
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "set_rts", "enabled": false])
        XCTAssertEqual(receivedEnabled, false)
    }

    // MARK: - Break Command

    func testSendBreakCommand() throws {
        var receivedCmd: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "send_break"])
        XCTAssertEqual(receivedCmd, "send_break")
    }

    // MARK: - Profiles Commands

    func testListProfilesResponse() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "profiles": [
                    ["id": "aaa", "name": "My Device", "type": "Serial", "last_used": "2025-01-01T00:00:00Z"]
                ]
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "list_profiles"])
        let profiles = response["profiles"] as? [[String: Any]]
        XCTAssertEqual(profiles?.count, 1)
        XCTAssertEqual(profiles?[0]["name"] as? String, "My Device")
    }

    func testConnectProfileByName() throws {
        var receivedName: String?
        startMockServer { cmd in
            receivedName = cmd["name"] as? String
            return ["ok": true, "session_id": UUID().uuidString]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "connect_profile", "name": "My Device"])
        XCTAssertEqual(receivedName, "My Device")
    }

    // MARK: - Status Command

    func testAppStatusResponse() throws {
        startMockServer { _ in
            return ["ok": true, "version": "1.0", "session_count": 3, "profile_count": 2, "connected_clients": 1]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "app_status"])
        XCTAssertEqual(response["version"] as? String, "1.0")
        XCTAssertEqual(response["session_count"] as? Int, 3)
        XCTAssertEqual(response["profile_count"] as? Int, 2)
    }

    // MARK: - Hex Commands

    func testHexDumpCommand() throws {
        startMockServer { cmd in
            let last = cmd["last"] as? Int
            return [
                "ok": true,
                "entries": [
                    ["offset": 0, "hex": "48 65 6C 6C", "ascii": "|Hell|", "direction": "RX", "timestamp": "2025-01-01T00:00:00Z"]
                ],
                "rx_bytes": 4,
                "tx_bytes": 0
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "hex_dump", "last": 10])
        XCTAssertEqual(response["ok"] as? Bool, true)
        let entries = response["entries"] as? [[String: Any]]
        XCTAssertEqual(entries?.count, 1)
        XCTAssertEqual(response["rx_bytes"] as? Int, 4)
    }

    func testHexClearCommand() throws {
        var receivedCmd: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "hex_clear"])
        XCTAssertEqual(receivedCmd, "hex_clear")
    }

    // MARK: - Decoder Commands

    func testDecoderListCommand() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "decoders": [
                    ["id": "at-commands", "name": "AT Commands", "enabled": true, "ansi_injection": false],
                    ["id": "nmea-0183", "name": "NMEA 0183", "enabled": false, "ansi_injection": false]
                ]
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "decoder_list"])
        let decoders = response["decoders"] as? [[String: Any]]
        XCTAssertEqual(decoders?.count, 2)
        XCTAssertEqual(decoders?[0]["id"] as? String, "at-commands")
    }

    func testDecoderEnableCommand() throws {
        var receivedID: String?
        startMockServer { cmd in
            receivedID = cmd["id"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "decoder_enable", "id": "at-commands"])
        XCTAssertEqual(receivedID, "at-commands")
    }

    func testDecoderDisableCommand() throws {
        var receivedID: String?
        startMockServer { cmd in
            receivedID = cmd["id"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "decoder_disable", "id": "nmea-0183"])
        XCTAssertEqual(receivedID, "nmea-0183")
    }

    func testDecoderMessagesCommand() throws {
        startMockServer { cmd in
            return [
                "ok": true,
                "messages": [
                    ["timestamp": "2025-01-01T00:00:00Z", "direction": "TX", "decoder": "AT", "summary": "AT+CSQ", "fields": []]
                ],
                "total": 1
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "decoder_messages", "limit": 10])
        let messages = response["messages"] as? [[String: Any]]
        XCTAssertEqual(messages?.count, 1)
        XCTAssertEqual(response["total"] as? Int, 1)
    }

    // MARK: - Log Commands

    func testLogStartCommand() throws {
        var receivedPath: String?
        var receivedTimestamped: Bool?
        startMockServer { cmd in
            receivedPath = cmd["path"] as? String
            receivedTimestamped = cmd["timestamped"] as? Bool
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "log_start", "path": "/tmp/test.log", "timestamped": true])
        XCTAssertEqual(receivedPath, "/tmp/test.log")
        XCTAssertEqual(receivedTimestamped, true)
    }

    func testLogStopCommand() throws {
        var receivedCmd: String?
        startMockServer { cmd in
            receivedCmd = cmd["cmd"] as? String
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "log_stop"])
        XCTAssertEqual(receivedCmd, "log_stop")
    }

    // MARK: - Config Commands

    func testConfigGetCommand() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "config": [
                    "baud_rate": 115200,
                    "data_bits": 8,
                    "stop_bits": "1",
                    "parity": "None",
                    "flow_control_cts": false,
                    "flow_control_xon": false
                ]
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "config_get"])
        let config = response["config"] as? [String: Any]
        XCTAssertEqual(config?["baud_rate"] as? Int, 115200)
        XCTAssertEqual(config?["data_bits"] as? Int, 8)
    }

    func testConfigUpdateCommand() throws {
        var receivedBaud: Int?
        startMockServer { cmd in
            receivedBaud = cmd["baud_rate"] as? Int
            return ["ok": true]
        }

        let client = SocketClient(socketPath: socketPath)
        _ = try client.send(["cmd": "config_update", "baud_rate": 9600])
        XCTAssertEqual(receivedBaud, 9600)
    }

    // MARK: - Info Command

    func testSessionInfoCommand() throws {
        startMockServer { _ in
            return [
                "ok": true,
                "id": "test-uuid",
                "name": "My Serial",
                "type": "Serial",
                "connected": true,
                "bytes_sent": 100,
                "bytes_received": 250
            ]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "session_info"])
        XCTAssertEqual(response["name"] as? String, "My Serial")
        XCTAssertEqual(response["connected"] as? Bool, true)
        XCTAssertEqual(response["bytes_sent"] as? Int, 100)
    }

    // MARK: - Error Handling

    func testServerErrorPropagates() throws {
        startMockServer { _ in
            return ["ok": false, "error": "Session not found"]
        }

        let client = SocketClient(socketPath: socketPath)
        let response = try client.send(["cmd": "close_session", "session_id": "bad-id"])
        XCTAssertThrowsError(try validateResponse(response)) { error in
            XCTAssertTrue("\(error)".contains("Session not found"))
        }
    }

    // MARK: - Mock Server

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

        Thread.sleep(forTimeInterval: 0.05)
    }

    // MARK: - Direct Command

    func testDirectCommandDefaultConfig() throws {
        let cmd = try DirectCommand.parse(["/dev/cu.test"])
        XCTAssertEqual(cmd.port, "/dev/cu.test")
        XCTAssertEqual(cmd.baud, 115200)
        XCTAssertEqual(cmd.dataBits, 8)
        XCTAssertEqual(cmd.stopBits, .one)
        XCTAssertEqual(cmd.parity, .none)
        XCTAssertFalse(cmd.rtsCts)
        XCTAssertFalse(cmd.xonXoff)
        XCTAssertFalse(cmd.echo)
        XCTAssertFalse(cmd.background)
    }

    func testDirectCommandCustomBaud() throws {
        let cmd = try DirectCommand.parse(["/dev/cu.test", "--baud", "9600"])
        XCTAssertEqual(cmd.baud, 9600)
    }

    func testDirectCommandAllFlags() throws {
        let cmd = try DirectCommand.parse([
            "/dev/cu.test",
            "--baud", "57600",
            "--data-bits", "7",
            "--stop-bits", "2",
            "--parity", "even",
            "--rts-cts",
            "--xon-xoff",
            "--echo",
            "--background"
        ])
        XCTAssertEqual(cmd.port, "/dev/cu.test")
        XCTAssertEqual(cmd.baud, 57600)
        XCTAssertEqual(cmd.dataBits, 7)
        XCTAssertEqual(cmd.stopBits, .two)
        XCTAssertEqual(cmd.parity, .even)
        XCTAssertTrue(cmd.rtsCts)
        XCTAssertTrue(cmd.xonXoff)
        XCTAssertTrue(cmd.echo)
        XCTAssertTrue(cmd.background)
    }

    func testDirectCommandBuildSerialConfig() throws {
        let cmd = try DirectCommand.parse([
            "/dev/cu.test",
            "--baud", "9600",
            "--data-bits", "7",
            "--stop-bits", "1.5",
            "--parity", "odd",
            "--rts-cts"
        ])
        let config = try cmd.buildSerialConfig()
        XCTAssertEqual(config.baudRate, 9600)
        XCTAssertEqual(config.dataBits, .seven)
        XCTAssertEqual(config.stopBits, .onePointFive)
        XCTAssertEqual(config.parity, .odd)
        XCTAssertTrue(config.flowControlCTS)
        XCTAssertFalse(config.flowControlXON)
    }

    func testDirectCommandParityEnum() throws {
        let cmd = try DirectCommand.parse(["/dev/cu.test", "--parity", "even"])
        XCTAssertEqual(cmd.parity, .even)
    }

    func testDirectCommandStopBitsEnum() throws {
        let cmd = try DirectCommand.parse(["/dev/cu.test", "--stop-bits", "1.5"])
        XCTAssertEqual(cmd.stopBits, .onePointFive)
    }

    func testDirectCommandInvalidParity() {
        XCTAssertThrowsError(try DirectCommand.parse(["/dev/cu.test", "--parity", "invalid"]))
    }

    func testDirectCommandInvalidStopBits() {
        XCTAssertThrowsError(try DirectCommand.parse(["/dev/cu.test", "--stop-bits", "3"]))
    }

    // MARK: - Follow Command

    func testFollowCommandDefaultChannels() throws {
        let cmd = try FollowCommand.parse([])
        XCTAssertFalse(cmd.hex)
        XCTAssertFalse(cmd.decoder)
        XCTAssertFalse(cmd.rx)
        // When no flags set, all channels are subscribed (handled in run())
    }

    func testFollowCommandHexOnly() throws {
        let cmd = try FollowCommand.parse(["--hex"])
        XCTAssertTrue(cmd.hex)
        XCTAssertFalse(cmd.decoder)
        XCTAssertFalse(cmd.rx)
    }

    func testFollowCommandMultipleChannels() throws {
        let cmd = try FollowCommand.parse(["--hex", "--decoder"])
        XCTAssertTrue(cmd.hex)
        XCTAssertTrue(cmd.decoder)
        XCTAssertFalse(cmd.rx)
    }

    func testFollowCommandAllChannels() throws {
        let cmd = try FollowCommand.parse(["--hex", "--decoder", "--rx"])
        XCTAssertTrue(cmd.hex)
        XCTAssertTrue(cmd.decoder)
        XCTAssertTrue(cmd.rx)
    }

    func testFollowCommandWithSessionAndJson() throws {
        let cmd = try FollowCommand.parse(["--hex", "--session", "test-uuid", "--json"])
        XCTAssertTrue(cmd.hex)
        XCTAssertEqual(cmd.options.session, "test-uuid")
        XCTAssertTrue(cmd.options.json)
    }

    // MARK: - --follow Flag on Existing Commands

    func testHexDumpFollowFlag() throws {
        let cmd = try HexCommand.Dump.parse(["--follow"])
        XCTAssertTrue(cmd.follow)
        XCTAssertNil(cmd.last)
    }

    func testHexDumpFollowWithLast() throws {
        let cmd = try HexCommand.Dump.parse(["--follow", "--last", "20"])
        XCTAssertTrue(cmd.follow)
        XCTAssertEqual(cmd.last, 20)
    }

    func testDecodersMessagesFollowFlag() throws {
        let cmd = try DecodersCommand.Messages.parse(["--follow"])
        XCTAssertTrue(cmd.follow)
    }

    func testDecodersMessagesFollowWithLimit() throws {
        let cmd = try DecodersCommand.Messages.parse(["--follow", "--limit", "50"])
        XCTAssertTrue(cmd.follow)
        XCTAssertEqual(cmd.limit, 50)
    }

    func testReceiveFollowFlag() throws {
        let cmd = try ReceiveCommand.parse(["--follow"])
        XCTAssertTrue(cmd.follow)
        XCTAssertNil(cmd.waitFor)
        XCTAssertNil(cmd.waitForRegex)
    }

    // MARK: - Settings Command

    func testSettingsShowParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["settings", "show"])
        XCTAssertTrue(cmd is CLISettingsCommand.Show)
    }

    func testSettingsSetParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["settings", "set", "output_format", "json"]) as! CLISettingsCommand.Set
        XCTAssertEqual(cmd.key, "output_format")
        XCTAssertEqual(cmd.value, "json")
    }

    func testSettingsResetParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["settings", "reset"])
        XCTAssertTrue(cmd is CLISettingsCommand.Reset)
    }

    func testSettingsPathParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["settings", "path"])
        XCTAssertTrue(cmd is CLISettingsCommand.Path)
    }

    func testSettingsDefaultSubcommandIsShow() throws {
        let cmd = try MacTermCLI.parseAsRoot(["settings"])
        XCTAssertTrue(cmd is CLISettingsCommand.Show)
    }

    // MARK: - Send Escape Sequences

    func testInterpretEscapesCRLF() {
        let result = SendCommand.interpretEscapes("hello\\r\\n")
        XCTAssertEqual(result, "hello\r\n")
    }

    func testInterpretEscapesTab() {
        let result = SendCommand.interpretEscapes("a\\tb")
        XCTAssertEqual(result, "a\tb")
    }

    func testInterpretEscapesNull() {
        let result = SendCommand.interpretEscapes("end\\0")
        XCTAssertEqual(result, "end\0")
    }

    func testInterpretEscapesBackslash() {
        let result = SendCommand.interpretEscapes("path\\\\file")
        XCTAssertEqual(result, "path\\file")
    }

    func testInterpretEscapesHex() {
        let result = SendCommand.interpretEscapes("\\x41\\x42")
        XCTAssertEqual(result, "AB")
    }

    func testInterpretEscapesHexLowercase() {
        let result = SendCommand.interpretEscapes("\\x0d\\x0a")
        XCTAssertEqual(result, "\r\n")
    }

    func testInterpretEscapesMixed() {
        let result = SendCommand.interpretEscapes("AT\\r\\nOK")
        XCTAssertEqual(result, "AT\r\nOK")
    }

    func testInterpretEscapesNoEscapes() {
        let result = SendCommand.interpretEscapes("plain text")
        XCTAssertEqual(result, "plain text")
    }

    func testInterpretEscapesInvalidHexPassesThrough() {
        let result = SendCommand.interpretEscapes("\\xZZ")
        XCTAssertEqual(result, "\\xZZ")
    }

    func testInterpretEscapesUnknownPassesThrough() {
        let result = SendCommand.interpretEscapes("\\q")
        XCTAssertEqual(result, "\\q")
    }

    func testInterpretEscapesTrailingBackslash() {
        let result = SendCommand.interpretEscapes("end\\")
        XCTAssertEqual(result, "end\\")
    }

    func testSendRawFlagParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["send", "--raw", "hello\\r\\n"])
        let send = try XCTUnwrap(cmd as? SendCommand)
        XCTAssertTrue(send.raw)
        XCTAssertEqual(send.data, "hello\\r\\n")
    }

    // MARK: - Script Command Parsing

    func testScriptRunParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertEqual(run.script, "test.py")
    }

    func testScriptDefaultSubcommandIsRun() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertEqual(run.script, "test.py")
    }

    func testScriptBatchParsing() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "batch", "a.py", "b.py", "c.py"])
        let batch = try XCTUnwrap(cmd as? ScriptCommand.Batch)
        XCTAssertEqual(batch.scripts, ["a.py", "b.py", "c.py"])
        XCTAssertFalse(batch.noStopOnFailure)
        XCTAssertEqual(batch.delay, 2.0)
    }

    func testScriptBatchNoStopOnFailure() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "batch", "--no-stop-on-failure", "a.py"])
        let batch = try XCTUnwrap(cmd as? ScriptCommand.Batch)
        XCTAssertTrue(batch.noStopOnFailure)
    }

    func testScriptBatchCustomDelay() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "batch", "--delay", "0.5", "a.py"])
        let batch = try XCTUnwrap(cmd as? ScriptCommand.Batch)
        XCTAssertEqual(batch.delay, 0.5)
    }

    func testScriptRunWithSession() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "--session", "ABC123", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertEqual(run.script, "test.py")
        XCTAssertEqual(run.options.session, "ABC123")
    }

    func testScriptRunWithJson() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "--json", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertTrue(run.options.json)
    }

    // MARK: - ScriptRunner Unit Tests

    func testScriptRunnerWithSimpleScript() throws {
        // Create a temp script that exits 0
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-test-pass-\(UUID()).py")
        try "import sys; sys.exit(0)".write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        // ScriptRunner doesn't need a real socket for basic execution
        let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: "/tmp/nonexistent.sock", json: false)
        XCTAssertEqual(exitCode, 0)
    }

    func testScriptRunnerFailingScript() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-test-fail-\(UUID()).py")
        try "import sys; sys.exit(42)".write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: "/tmp/nonexistent.sock", json: false)
        XCTAssertEqual(exitCode, 42)
    }

    func testScriptRunnerBatchAllPass() throws {
        let tempDir = FileManager.default.temporaryDirectory
        var urls: [URL] = []
        for i in 0..<3 {
            let url = tempDir.appendingPathComponent("macterm-batch-pass-\(i)-\(UUID()).py")
            try "import sys; sys.exit(0)".write(to: url, atomically: true, encoding: .utf8)
            urls.append(url)
        }
        defer { urls.forEach { try? FileManager.default.removeItem(at: $0) } }

        let exitCode = ScriptRunner.runBatch(
            scripts: urls,
            socketPath: "/tmp/nonexistent.sock",
            stopOnFirstFailure: true,
            interScriptDelay: 0,
            json: false
        )
        XCTAssertEqual(exitCode, 0)
    }

    func testScriptRunnerBatchWithFailure() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let pass = tempDir.appendingPathComponent("macterm-batch-p-\(UUID()).py")
        let fail = tempDir.appendingPathComponent("macterm-batch-f-\(UUID()).py")
        try "import sys; sys.exit(0)".write(to: pass, atomically: true, encoding: .utf8)
        try "import sys; sys.exit(1)".write(to: fail, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: pass); try? FileManager.default.removeItem(at: fail) }

        let exitCode = ScriptRunner.runBatch(
            scripts: [pass, fail],
            socketPath: "/tmp/nonexistent.sock",
            stopOnFirstFailure: true,
            interScriptDelay: 0,
            json: false
        )
        XCTAssertEqual(exitCode, 1)
    }

    func testScriptRunnerBatchStopOnFailure() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let fail = tempDir.appendingPathComponent("macterm-batch-sf-\(UUID()).py")
        let after = tempDir.appendingPathComponent("macterm-batch-sa-\(UUID()).py")
        try "import sys; sys.exit(1)".write(to: fail, atomically: true, encoding: .utf8)
        // This script writes a marker file — if stop-on-failure works, it should NOT run
        let marker = tempDir.appendingPathComponent("macterm-marker-\(UUID())")
        try "import pathlib; pathlib.Path('\(marker.path)').touch()".write(to: after, atomically: true, encoding: .utf8)
        defer {
            try? FileManager.default.removeItem(at: fail)
            try? FileManager.default.removeItem(at: after)
            try? FileManager.default.removeItem(at: marker)
        }

        _ = ScriptRunner.runBatch(
            scripts: [fail, after],
            socketPath: "/tmp/nonexistent.sock",
            stopOnFirstFailure: true,
            interScriptDelay: 0,
            json: false
        )
        // Marker file should NOT exist — second script was skipped
        XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
    }

    // MARK: - Mock Mode Parsing

    func testScriptRunMockFlag() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "--mock", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertTrue(run.mock)
        XCTAssertTrue(run.isMockMode)
    }

    func testScriptRunMockEchoFlag() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "--mock-echo", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertTrue(run.mockEcho)
        XCTAssertTrue(run.isMockMode)
    }

    func testScriptRunMockResponder() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "run", "--mock-responder", "device.py", "test.py"])
        let run = try XCTUnwrap(cmd as? ScriptCommand.Run)
        XCTAssertEqual(run.mockResponder, "device.py")
        XCTAssertTrue(run.isMockMode)
    }

    func testScriptBatchMockFlag() throws {
        let cmd = try MacTermCLI.parseAsRoot(["script", "batch", "--mock", "a.py", "b.py"])
        let batch = try XCTUnwrap(cmd as? ScriptCommand.Batch)
        XCTAssertTrue(batch.mock)
        XCTAssertTrue(batch.isMockMode)
    }

    // MARK: - Mock Serial Integration

    func testMockSerialCreation() throws {
        let mock = try MockSerial()
        XCTAssertTrue(mock.masterFD >= 0)
        XCTAssertFalse(mock.slavePath.isEmpty)
        XCTAssertTrue(FileManager.default.fileExists(atPath: mock.slavePath))
    }

    func testMockRunPassingScript() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-mock-pass-\(UUID()).py")
        try "import sys; sys.exit(0)".write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = try ScriptRunner.runMock(script: scriptURL, echo: false, responder: nil, json: false)
        XCTAssertEqual(exitCode, 0)
    }

    func testMockRunFailingScript() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-mock-fail-\(UUID()).py")
        try "import sys; sys.exit(1)".write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = try ScriptRunner.runMock(script: scriptURL, echo: false, responder: nil, json: false)
        XCTAssertEqual(exitCode, 1)
    }

    func testMockRunWithEcho() throws {
        let tempDir = FileManager.default.temporaryDirectory
        let scriptURL = tempDir.appendingPathComponent("macterm-mock-echo-\(UUID()).py")
        // Script that sends data and verifies echo comes back
        try """
        import sys, os, time
        sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath("\(#filePath)")), "..", "python"))
        from macterm import MacTerm, TimeoutError
        mt = MacTerm()
        mt.clear_buffer()
        mt.send("ECHO123")
        time.sleep(0.3)
        buf = mt.get_buffer()
        sys.exit(0 if "ECHO123" in buf else 1)
        """.write(to: scriptURL, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: scriptURL) }

        let exitCode = try ScriptRunner.runMock(script: scriptURL, echo: true, responder: nil, json: false)
        XCTAssertEqual(exitCode, 0)
    }
}
