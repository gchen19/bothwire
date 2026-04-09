import Foundation
#if canImport(Combine)
import Combine
#endif
#if os(Linux)
import Glibc
private let sysClose = Glibc.close
private let sysConnect = Glibc.connect
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
private let sysClose = Darwin.close
private let sysConnect = Darwin.connect
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

/// App-level Unix domain socket server for CLI / AI tool control.
///
/// Listens on `/tmp/macterm-app.sock`, accepts multiple concurrent clients,
/// reads newline-delimited JSON commands, and dispatches them to manage
/// sessions, ports, and profiles. Per-session data I/O uses the existing
/// `ScriptServer` sockets at `/tmp/macterm-{UUID}.sock`.
class AppControlServer: ObservableObject {

    // MARK: - Published State

    @Published var isRunning = false
    @Published var connectedClients = 0

    // MARK: - Dependencies

    weak var sessionStore: SessionStore?
    #if os(macOS)
    weak var portManager: SerialPortManager?
    #endif
    weak var profileStore: ProfileStore?

    // MARK: - Private

    static let defaultSocketPath = "/tmp/macterm-app.sock"
    let socketPath: String

    private var serverFD: Int32 = -1
    private var listenTask: Task<Void, Never>?
    private var clientTasks: [Int32: Task<Void, Never>] = [:]
    private let clientLock = NSLock()

    init(socketPath: String = AppControlServer.defaultSocketPath) {
        self.socketPath = socketPath
    }

    deinit {
        stop()
    }

    // MARK: - Server Lifecycle

    func start() {
        // Probe for an existing server — if one is already listening, skip.
        if probeExistingServer() {
            return
        }

        // Clean up stale socket file
        unlink(socketPath)

        // Create Unix domain socket
        serverFD = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard serverFD >= 0 else { return }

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
                bind(serverFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bindResult == 0 else {
            sysClose(serverFD)
            serverFD = -1
            return
        }

        guard listen(serverFD, 5) == 0 else {
            sysClose(serverFD)
            serverFD = -1
            return
        }

        isRunning = true

        listenTask = Task.detached { [weak self] in
            await self?.acceptLoop()
        }
    }

    func stop() {
        isRunning = false
        listenTask?.cancel()

        clientLock.lock()
        for (fd, task) in clientTasks {
            task.cancel()
            sysClose(fd)
        }
        clientTasks.removeAll()
        clientLock.unlock()

        if serverFD >= 0 {
            sysClose(serverFD)
            serverFD = -1
        }
        unlink(socketPath)

        DispatchQueue.main.async { [weak self] in
            self?.connectedClients = 0
        }
    }

    // MARK: - Private: Probe

    private func probeExistingServer() -> Bool {
        let probeFD = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard probeFD >= 0 else { return false }
        defer { sysClose(probeFD) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let result = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                sysConnect(probeFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        return result == 0  // Another instance is listening
    }

    // MARK: - Private: Accept Loop

    private func acceptLoop() async {
        while !Task.isCancelled && serverFD >= 0 {
            var pfd = pollfd(fd: serverFD, events: Int16(POLLIN), revents: 0)
            let pollResult = poll(&pfd, 1, 500)
            if pollResult <= 0 { continue }

            let newClient = accept(serverFD, nil, nil)
            guard newClient >= 0 else { continue }

            await MainActor.run {
                connectedClients += 1
            }

            let task = Task.detached { [weak self] in
                await self?.handleClient(fd: newClient)

                await MainActor.run { [weak self] in
                    self?.connectedClients -= 1
                }

                self?.clientLock.lock()
                self?.clientTasks.removeValue(forKey: newClient)
                self?.clientLock.unlock()
            }

            clientLock.lock()
            clientTasks[newClient] = task
            clientLock.unlock()
        }
    }

    // MARK: - Private: Client Handler

    private func handleClient(fd: Int32) async {
        var lineBuffer = Data()

        while !Task.isCancelled && fd >= 0 {
            var readBuf = [UInt8](repeating: 0, count: 4096)
            var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let pollResult = poll(&pfd, 1, 500)
            if pollResult < 0 { break }
            if pollResult == 0 { continue }

            let bytesRead = read(fd, &readBuf, readBuf.count)
            if bytesRead <= 0 { break }

            lineBuffer.append(contentsOf: readBuf[0..<bytesRead])

            while let newlineIndex = lineBuffer.firstIndex(of: UInt8(ascii: "\n")) {
                let lineData = lineBuffer[lineBuffer.startIndex..<newlineIndex]
                lineBuffer = Data(lineBuffer[(newlineIndex + 1)...])

                guard let line = String(data: lineData, encoding: .utf8),
                      !line.isEmpty else { continue }

                let response = await processCommand(line)
                let responseData = (response + "\n").data(using: .utf8)!
                _ = responseData.withUnsafeBytes { buf in
                    write(fd, buf.baseAddress!, buf.count)
                }
            }
        }

        sysClose(fd)
    }

    // MARK: - Private: Command Processing

    private func processCommand(_ jsonString: String) async -> String {
        guard let data = jsonString.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = json["cmd"] as? String else {
            return errorResponse("Invalid JSON command")
        }

        switch cmd {
        case "list_sessions":
            return await handleListSessions()
        case "create_session":
            return await handleCreateSession(json)
        case "close_session":
            return await handleCloseSession(json)
        case "select_session":
            return await handleSelectSession(json)
        case "active_session":
            return await handleActiveSession()
        case "list_ports":
            return await handleListPorts()
        case "list_profiles":
            return await handleListProfiles()
        case "connect_profile":
            return await handleConnectProfile(json)
        case "app_status":
            return await handleAppStatus()
        default:
            return errorResponse("Unknown command: \(cmd)")
        }
    }

    // MARK: - Command Handlers

    private func handleListSessions() async -> String {
        let sessions = await MainActor.run {
            guard let store = sessionStore else { return [[String: Any]]() }
            return store.sessions.map { sessionDict($0, selectedID: store.selectedSessionID) }
        }
        return okResponseWith(["sessions": sessions])
    }

    private func handleCreateSession(_ json: [String: Any]) async -> String {
        guard let typeStr = json["type"] as? String else {
            return errorResponse("Missing 'type' field")
        }

        guard let type = ConnectionType(rawValue: typeStr) else {
            return errorResponse("Invalid type: \(typeStr). Valid: Serial, SSH, Local Shell, Router")
        }

        let name = json["name"] as? String ?? typeStr
        let hasCustomName = json["name"] != nil

        var config = SessionConfig(name: name, hasCustomName: hasCustomName, connectionType: type)

        switch type {
        case .serial:
            config.serialPort = json["serial_port"] as? String ?? ""
            config.baudRate = json["baud_rate"] as? Int ?? 115200
            var portConfig = SerialPortConfig(baudRate: config.baudRate)
            if let db = json["data_bits"] as? Int,
               let bits = SerialPortConfig.DataBits(rawValue: db) {
                portConfig.dataBits = bits
            }
            if let sb = json["stop_bits"] as? String,
               let bits = SerialPortConfig.StopBits(rawValue: sb) {
                portConfig.stopBits = bits
            }
            if let p = json["parity"] as? String,
               let parity = SerialPortConfig.Parity(rawValue: p) {
                portConfig.parity = parity
            }
            if let cts = json["flow_control_cts"] as? Bool {
                portConfig.flowControlCTS = cts
            }
            if let xon = json["flow_control_xon"] as? Bool {
                portConfig.flowControlXON = xon
            }
            config.serialPortConfig = portConfig
        case .ssh:
            config.host = json["host"] as? String ?? ""
            config.port = json["port"] as? Int ?? 22
            config.username = json["username"] as? String ?? ""
            config.sshIdentityFile = json["identity_file"] as? String
        case .shell:
            break
        case .router:
            var rc = RouterConfig()
            rc.portA = json["port_a"] as? String ?? ""
            rc.portB = json["port_b"] as? String ?? ""
            rc.autoStart = json["auto_start"] as? Bool ?? false
            if let baud = json["baud_rate_a"] as? Int { rc.configA.baudRate = baud }
            if let baud = json["baud_rate_b"] as? Int { rc.configB.baudRate = baud }
            config.routerConfig = rc
        case .modbusClient:
            var mc = ModbusClientConfig()
            if let transport = json["transport"] as? String {
                mc.transportType = ModbusTransportType(rawValue: transport) ?? .serialRTU
            }
            mc.serialPort = json["serial_port"] as? String ?? ""
            if let baud = json["baud_rate"] as? Int { mc.serialConfig.baudRate = baud }
            mc.tcpHost = json["tcp_host"] as? String ?? ""
            if let p = json["tcp_port"] as? Int { mc.tcpPort = UInt16(p) }
            if let uid = json["unit_id"] as? Int { mc.unitID = UInt8(uid) }
            if let t = json["timeout"] as? Double { mc.timeout = t }
            if let r = json["retries"] as? Int { mc.retries = r }
            config.modbusConfig = mc
        }

        let sessionID = config.id
        let socketPath = type == .serial ? "/tmp/macterm-\(sessionID.uuidString).sock" : nil

        await MainActor.run {
            sessionStore?.add(config)
        }

        var response: [String: Any] = ["session_id": sessionID.uuidString]
        if let sp = socketPath {
            response["socket_path"] = sp
        }
        return okResponseWith(response)
    }

    private func handleCloseSession(_ json: [String: Any]) async -> String {
        guard let idStr = json["session_id"] as? String,
              let uuid = UUID(uuidString: idStr) else {
            return errorResponse("Missing or invalid 'session_id'")
        }

        let found = await MainActor.run {
            guard let store = sessionStore else { return false }
            return store.sessions.contains { $0.id == uuid }
        }

        guard found else {
            return errorResponse("Session not found: \(idStr)")
        }

        await MainActor.run {
            sessionStore?.remove(id: uuid)
        }

        return okResponse()
    }

    private func handleSelectSession(_ json: [String: Any]) async -> String {
        guard let idStr = json["session_id"] as? String,
              let uuid = UUID(uuidString: idStr) else {
            return errorResponse("Missing or invalid 'session_id'")
        }

        let found = await MainActor.run {
            guard let store = sessionStore else { return false }
            return store.sessions.contains { $0.id == uuid }
        }

        guard found else {
            return errorResponse("Session not found: \(idStr)")
        }

        await MainActor.run {
            sessionStore?.selectedSessionID = uuid
        }

        return okResponse()
    }

    private func handleActiveSession() async -> String {
        let session: [String: Any]? = await MainActor.run {
            guard let store = sessionStore,
                  let active = store.selectedSession else { return nil }
            return sessionDict(active, selectedID: store.selectedSessionID)
        }

        if let s = session {
            return okResponseWith(["session": s])
        } else {
            return okResponseWith(["session": NSNull()])
        }
    }

    private func handleListPorts() async -> String {
        #if os(macOS)
        let ports = await MainActor.run {
            portManager?.refresh()
            return portManager?.availablePorts ?? []
        }
        return okResponseWith(["ports": ports])
        #else
        return okResponseWith(["ports": [String]()])
        #endif
    }

    private func handleListProfiles() async -> String {
        let profiles = await MainActor.run {
            guard let store = profileStore else { return [[String: Any]]() }
            return store.profiles.map { profileDict($0) }
        }
        return okResponseWith(["profiles": profiles])
    }

    private func handleConnectProfile(_ json: [String: Any]) async -> String {
        let name = json["name"] as? String
        let profileIDStr = json["profile_id"] as? String

        guard name != nil || profileIDStr != nil else {
            return errorResponse("Missing 'name' or 'profile_id'")
        }

        let result: (config: SessionConfig, profileID: UUID)? = await MainActor.run {
            guard let store = profileStore else { return nil }

            var profile: ConnectionProfile?
            if let idStr = profileIDStr, let uuid = UUID(uuidString: idStr) {
                profile = store.profiles.first { $0.id == uuid }
            } else if let n = name {
                profile = store.profiles.first { $0.name == n }
            }

            guard let p = profile else { return nil }
            store.markUsed(p)
            return (p.toSessionConfig(), p.id)
        }

        guard let r = result else {
            return errorResponse("Profile not found")
        }

        let sessionID = r.config.id
        let socketPath = r.config.connectionType == .serial
            ? "/tmp/macterm-\(sessionID.uuidString).sock" : nil

        await MainActor.run {
            sessionStore?.add(r.config)
        }

        var response: [String: Any] = ["session_id": sessionID.uuidString]
        if let sp = socketPath {
            response["socket_path"] = sp
        }
        return okResponseWith(response)
    }

    private func handleAppStatus() async -> String {
        let (sessionCount, profileCount) = await MainActor.run {
            (sessionStore?.sessions.count ?? 0, profileStore?.profiles.count ?? 0)
        }

        clientLock.lock()
        let clients = clientTasks.count
        clientLock.unlock()

        let dict: [String: Any] = [
            "version": "1.0",
            "session_count": sessionCount,
            "profile_count": profileCount,
            "connected_clients": clients
        ]
        return okResponseWith(dict)
    }

    // MARK: - Helpers

    private func sessionDict(_ config: SessionConfig, selectedID: UUID?) -> [String: Any] {
        var dict: [String: Any] = [
            "id": config.id.uuidString,
            "name": config.name,
            "type": config.connectionType.rawValue,
            "selected": config.id == selectedID
        ]
        if config.connectionType == .serial {
            dict["socket_path"] = "/tmp/macterm-\(config.id.uuidString).sock"
        }
        return dict
    }

    private func profileDict(_ profile: ConnectionProfile) -> [String: Any] {
        var dict: [String: Any] = [
            "id": profile.id.uuidString,
            "name": profile.name,
            "type": profile.connectionType
        ]
        if let lastUsed = profile.lastUsedAt {
            dict["last_used"] = ISO8601DateFormatter().string(from: lastUsed)
        }
        return dict
    }

    // MARK: - JSON Helpers

    private func okResponse() -> String {
        "{\"ok\":true}"
    }

    private func okResponseWith(_ fields: [String: Any]) -> String {
        var dict = fields
        dict["ok"] = true
        return jsonEncode(dict)
    }

    private func errorResponse(_ message: String) -> String {
        jsonEncode(["ok": false, "error": message])
    }

    private func jsonEncode(_ dict: [String: Any]) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return "{\"ok\":false,\"error\":\"JSON encoding failed\"}"
        }
        return str
    }
}
