import Foundation
#if canImport(Combine)
import Combine
#endif
#if os(Linux)
import Glibc
private let sysClose = Glibc.close
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
import Darwin
private let sysClose = Darwin.close
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

/// Per-session Unix domain socket server for the Python scripting bridge.
///
/// Listens on `/tmp/macterm-{session-id}.sock`, accepts one client at a time,
/// reads newline-delimited JSON commands, and dispatches them through the
/// existing SerialConnection. All data flows through the normal terminal view
/// pipeline so hex view, logging, TX/RX counters all work while scripts run.
class ScriptServer: ObservableObject {
    enum ScriptState: Equatable {
        case idle
        case running
        case paused
        case stopped
    }

    struct LogMessage: Identifiable {
        let id = UUID()
        let timestamp = Date()
        let text: String
        let level: LogLevel
    }

    enum LogLevel: String {
        case info, warning, error, pass, fail, stdout, stderr
    }

    // MARK: - Published State

    @Published var isRunning = false
    @Published var clientConnected = false
    @Published var scriptState: ScriptState = .idle
    @Published var logMessages: [LogMessage] = []
    @Published var breakpointMessage: String?

    // MARK: - Dependencies

    var connection: SerialConnection?
    var receiveBuffer: ScriptReceiveBuffer?
    var hexStore: HexDataStore?
    var terminalFeed: ((Data) -> Void)?
    /// Whether to echo sent data back to the terminal feed. Injected by the host.
    var localEcho: Bool = false

    // Phase 2: Extended protocol dependencies
    var decoderEngine: DecoderEngine?
    var decoderStore: DecoderStore?
    var sessionConfig: SessionConfig?
    var sessionLogger: SessionLogger?
    /// Called when CLI starts/stops logging so the view can sync its state.
    var onLogStateChanged: ((Bool, URL?, LogFormat?) -> Void)?

    // Headless reconnect state (injected by HeadlessSession)
    var sessionStateProvider: (() -> String)?
    var reconnectInfoProvider: (() -> (count: Int, since: Date?))?

    // MARK: - Private

    internal var socketPath: String
    private var serverFD: Int32 = -1
    private var clientFD: Int32 = -1
    private var listenTask: Task<Void, Never>?
    private var clientTask: Task<Void, Never>?

    // Pause gate
    private var pauseContinuation: CheckedContinuation<Void, Never>?
    private var isPausedGate = false

    // Streaming subscriptions
    private var subscribedChannels: Set<String> = []
    private var hexObserverToken: UUID?
    private var decoderObserverToken: UUID?
    private var rxObserverIndex: Int?
    private let writeLock = NSLock()

    init(sessionID: UUID) {
        self.socketPath = "/tmp/macterm-\(sessionID.uuidString).sock"
    }

    /// Initializer that accepts a custom socket path. If `autoStart` is false,
    /// the socket listener is not started (call `start()` manually).
    init(socketPath: String, autoStart: Bool = false) {
        self.socketPath = socketPath
        if autoStart {
            startListening()
        }
    }

    deinit {
        // Only clean up if this instance actually started listening.
        // SwiftUI may create multiple ScriptServer instances in init but
        // only keep one via @StateObject — the extras must not unlink
        // the socket when they are deallocated.
        if isRunning || serverFD >= 0 {
            stop()
        }
    }

    // MARK: - Server Lifecycle

    /// Start the socket listener if not already running.
    /// For `init(sessionID:)` this is called automatically; for `init(socketPath:)` callers
    /// must call this explicitly (or pass `autoStart: true`).
    func start() {
        guard !isRunning else { return }
        startListening()
    }

    /// Creates and binds the Unix domain socket, then begins accepting connections.
    private func startListening() {
        guard !isRunning else { return }
        // Clean up stale socket
        unlink(socketPath)

        // Create Unix domain socket
        serverFD = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard serverFD >= 0 else {
            addLog("Failed to create socket: \(String(cString: strerror(errno)))", level: .error)
            return
        }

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
            addLog("Failed to bind socket: \(String(cString: strerror(errno)))", level: .error)
            sysClose(serverFD)
            serverFD = -1
            return
        }

        guard listen(serverFD, 1) == 0 else {
            addLog("Failed to listen on socket: \(String(cString: strerror(errno)))", level: .error)
            sysClose(serverFD)
            serverFD = -1
            return
        }

        isRunning = true

        // Accept connections on a background thread
        listenTask = Task.detached { [weak self] in
            await self?.acceptLoop()
        }
    }

    /// Aborts the current script session without stopping the server.
    /// Called by ScriptEngine.stop() to unblock handleClient so the
    /// acceptLoop can accept the next script's connection.
    func abortCurrentScript() {
        scriptState = .stopped

        // Cancel any pending waitFor so processCommand can return
        receiveBuffer?.cancelPendingWait()

        // Release pause gate if held
        isPausedGate = false
        if let cont = pauseContinuation {
            pauseContinuation = nil
            cont.resume()
        }

        // Close the client fd so handleClient's poll/read detects disconnect
        if clientFD >= 0 {
            sysClose(clientFD)
            clientFD = -1
        }
    }

    func stop() {
        isRunning = false
        listenTask?.cancel()
        clientTask?.cancel()
        teardownSubscriptions()

        // Release pause gate if held
        if let cont = pauseContinuation {
            pauseContinuation = nil
            cont.resume()
        }

        if clientFD >= 0 {
            sysClose(clientFD)
            clientFD = -1
        }
        if serverFD >= 0 {
            sysClose(serverFD)
            serverFD = -1
        }
        unlink(socketPath)

        DispatchQueue.main.async { [weak self] in
            self?.clientConnected = false
            self?.scriptState = .idle
        }
    }

    // MARK: - Pause / Resume / Step

    func pause() {
        guard scriptState == .running else { return }
        isPausedGate = true
        scriptState = .paused
    }

    func resume() {
        isPausedGate = false
        scriptState = .running
        breakpointMessage = nil
        if let cont = pauseContinuation {
            pauseContinuation = nil
            cont.resume()
        }
    }

    func step() {
        // Release one command, then re-pause
        isPausedGate = true
        scriptState = .running
        breakpointMessage = nil
        if let cont = pauseContinuation {
            pauseContinuation = nil
            cont.resume()
        }
    }

    func clearLog() {
        logMessages.removeAll()
    }

    // MARK: - Logging

    func addLog(_ text: String, level: LogLevel) {
        let msg = LogMessage(text: text, level: level)
        if Thread.isMainThread {
            logMessages.append(msg)
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.logMessages.append(msg)
            }
        }
    }

    // MARK: - Private: Accept Loop

    private func acceptLoop() async {
        while !Task.isCancelled && serverFD >= 0 {
            // Set up a pollfd so we can check for cancellation periodically
            var pfd = pollfd(fd: serverFD, events: Int16(POLLIN), revents: 0)
            let pollResult = poll(&pfd, 1, 500)  // 500ms timeout
            if pollResult <= 0 { continue }

            let newClient = accept(serverFD, nil, nil)
            guard newClient >= 0 else { continue }

            // Close previous client if any
            if clientFD >= 0 {
                sysClose(clientFD)
            }
            clientFD = newClient

            await MainActor.run {
                clientConnected = true
                scriptState = .running
                isPausedGate = false
            }

            addLog("Script connected", level: .info)
            await handleClient(fd: newClient)
            teardownSubscriptions()

            await MainActor.run {
                clientConnected = false
                if scriptState != .stopped {
                    scriptState = .idle
                }
                breakpointMessage = nil
            }

            addLog("Script disconnected", level: .info)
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

            // Process complete lines
            while let newlineIndex = lineBuffer.firstIndex(of: UInt8(ascii: "\n")) {
                let lineData = lineBuffer[lineBuffer.startIndex..<newlineIndex]
                lineBuffer = Data(lineBuffer[(newlineIndex + 1)...])

                guard let line = String(data: lineData, encoding: .utf8),
                      !line.isEmpty else { continue }

                let response = await processCommand(line)
                writeToClient(fd: fd, string: response + "\n")
            }
        }
    }

    // MARK: - Private: Command Processing

    private func processCommand(_ jsonString: String) async -> String {
        guard let data = jsonString.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = json["cmd"] as? String else {
            return errorResponse("Invalid JSON command")
        }

        // Pause gate: wait before processing if paused
        // (except for log commands which are non-blocking)
        if cmd != "log" {
            await waitForPauseGate()
        }

        // Check if stopped
        guard scriptState != .stopped else {
            return errorResponse("Script stopped")
        }

        // Gate commands that require an active connection during reconnect
        if let stateProvider = sessionStateProvider, stateProvider() == "reconnecting" {
            let gatedCommands: Set = ["send", "send_hex", "send_break", "set_dtr", "set_rts"]
            if gatedCommands.contains(cmd) {
                return errorResponse("Session is reconnecting, port not available")
            }
        }

        switch cmd {
        case "send":
            return await handleSend(json)
        case "send_hex":
            return await handleSendHex(json)
        case "wait_for":
            return await handleWaitFor(json, isRegex: false)
        case "wait_for_regex":
            return await handleWaitFor(json, isRegex: true)
        case "breakpoint":
            return await handleBreakpoint(json)
        case "send_break":
            return await handleSendBreak()
        case "set_dtr":
            return await handleSetDTR(json)
        case "set_rts":
            return await handleSetRTS(json)
        case "modem_status":
            return await handleModemStatus()
        case "log":
            return handleLog(json)
        case "get_buffer":
            return handleGetBuffer(json)
        case "sleep":
            return await handleSleep(json)
        // Phase 2: Extended protocol commands
        case "hex_dump":
            return await handleHexDump(json)
        case "hex_clear":
            return await handleHexClear()
        case "decoder_list":
            return await handleDecoderList()
        case "decoder_enable":
            return await handleDecoderEnable(json)
        case "decoder_disable":
            return await handleDecoderDisable(json)
        case "decoder_messages":
            return await handleDecoderMessages(json)
        case "log_start":
            return await handleLogStart(json)
        case "log_stop":
            return await handleLogStop()
        case "config_get":
            return await handleConfigGet()
        case "config_update":
            return await handleConfigUpdate(json)
        case "session_info":
            return await handleSessionInfo()
        case "subscribe":
            return await handleSubscribe(json)
        case "unsubscribe":
            return handleUnsubscribe()
        default:
            return errorResponse("Unknown command: \(cmd)")
        }
    }

    // MARK: - Command Handlers

    private func handleSend(_ json: [String: Any]) async -> String {
        guard let text = json["data"] as? String,
              let data = text.data(using: .utf8) else {
            return errorResponse("Missing or invalid 'data' field")
        }
        return await sendData(data)
    }

    private func handleSendHex(_ json: [String: Any]) async -> String {
        guard let hexString = json["data"] as? String else {
            return errorResponse("Missing 'data' field")
        }
        let bytes = hexString.split(separator: " ").compactMap { UInt8($0, radix: 16) }
        guard !bytes.isEmpty else {
            return errorResponse("Invalid hex data")
        }
        return await sendData(Data(bytes))
    }

    private func sendData(_ data: Data) async -> String {
        guard let conn = connection else {
            return errorResponse("No serial connection")
        }
        do {
            try await MainActor.run {
                try conn.send(data)
                hexStore?.appendTX(data)
                // Feed to terminal for local echo if needed
                if localEcho {
                    terminalFeed?(data)
                }
            }
            return okResponse()
        } catch {
            return errorResponse(error.localizedDescription)
        }
    }

    private func handleWaitFor(_ json: [String: Any], isRegex: Bool) async -> String {
        guard let pattern = json["pattern"] as? String else {
            return errorResponse("Missing 'pattern' field")
        }
        let timeout = json["timeout"] as? Double ?? 10.0
        guard let buf = receiveBuffer else {
            return errorResponse("No receive buffer")
        }

        let result = await buf.waitFor(pattern: pattern, isRegex: isRegex, timeout: timeout)
        switch result {
        case .matched(let match, let buffer):
            return okResponseWith(["match": match, "buffer": buffer])
        case .timeout(let buffer):
            return errorResponseWith("timeout", buffer: buffer)
        }
    }

    private func handleBreakpoint(_ json: [String: Any]) async -> String {
        let message = json["message"] as? String ?? "Breakpoint"

        await MainActor.run {
            breakpointMessage = message
            isPausedGate = true
            scriptState = .paused
        }

        addLog("Breakpoint: \(message)", level: .warning)

        // Wait until resumed
        await waitForPauseGate()

        return okResponse()
    }

    private func handleSendBreak() async -> String {
        await MainActor.run {
            connection?.sendBreak()
        }
        return okResponse()
    }

    private func handleSetDTR(_ json: [String: Any]) async -> String {
        let enabled = json["enabled"] as? Bool ?? true
        await MainActor.run {
            connection?.setDTR(enabled)
        }
        return okResponse()
    }

    private func handleSetRTS(_ json: [String: Any]) async -> String {
        let enabled = json["enabled"] as? Bool ?? true
        await MainActor.run {
            connection?.setRTS(enabled)
        }
        return okResponse()
    }

    private func handleModemStatus() async -> String {
        let status = await MainActor.run {
            connection?.modemStatus() ?? SerialConnection.ModemStatus()
        }
        let dict: [String: Any] = [
            "ok": true,
            "cts": status.cts,
            "dsr": status.dsr,
            "dcd": status.dcd,
            "ri": status.ri
        ]
        return jsonEncode(dict)
    }

    private func handleLog(_ json: [String: Any]) -> String {
        let message = json["message"] as? String ?? ""
        let levelStr = json["level"] as? String ?? "info"
        let level = LogLevel(rawValue: levelStr) ?? .info
        addLog(message, level: level)
        return okResponse()
    }

    private func handleGetBuffer(_ json: [String: Any]) -> String {
        let clear = json["clear"] as? Bool ?? false
        let contents = receiveBuffer?.getBuffer(clear: clear) ?? ""
        return okResponseWith(["buffer": contents])
    }

    private func handleSleep(_ json: [String: Any]) async -> String {
        let seconds = json["seconds"] as? Double ?? 0.5
        try? await Task.sleep(for: .seconds(seconds))
        return okResponse()
    }

    // MARK: - Phase 2: Extended Protocol Handlers

    private static let isoFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private func handleHexDump(_ json: [String: Any]) async -> String {
        guard let store = hexStore else {
            return errorResponse("No hex store available")
        }
        let (lines, rxBytes, txBytes) = await MainActor.run {
            let allLines = store.lines
            return (allLines, store.rxByteCount, store.txByteCount)
        }

        let last = json["last"] as? Int
        let selected = last != nil ? Array(lines.suffix(last!)) : lines

        let entries: [[String: Any]] = selected.map { line in
            [
                "offset": line.offset,
                "hex": line.hexString,
                "ascii": line.asciiString,
                "direction": line.direction == .tx ? "TX" : "RX",
                "timestamp": Self.isoFormatter.string(from: line.timestamp)
            ]
        }

        return okResponseWith([
            "entries": entries,
            "rx_bytes": rxBytes,
            "tx_bytes": txBytes
        ])
    }

    private func handleHexClear() async -> String {
        guard let store = hexStore else {
            return errorResponse("No hex store available")
        }
        await MainActor.run {
            store.clear()
        }
        return okResponse()
    }

    private func handleDecoderList() async -> String {
        guard let engine = decoderEngine, let store = decoderStore else {
            return errorResponse("No decoder engine available")
        }
        let decoders = await MainActor.run {
            engine.decoderInfo.map { info -> [String: Any] in
                let config = store.config(for: info.id)
                return [
                    "id": info.id,
                    "name": info.name,
                    "enabled": config.enabled,
                    "ansi_injection": config.ansiInjectionEnabled
                ]
            }
        }
        return okResponseWith(["decoders": decoders])
    }

    private func handleDecoderEnable(_ json: [String: Any]) async -> String {
        guard let id = json["id"] as? String else {
            return errorResponse("Missing 'id' field")
        }
        guard let engine = decoderEngine, let store = decoderStore else {
            return errorResponse("No decoder engine available")
        }
        await MainActor.run {
            var config = store.config(for: id)
            config.enabled = true
            store.updateConfig(config)
            engine.rebuildDecoders()
        }
        return okResponse()
    }

    private func handleDecoderDisable(_ json: [String: Any]) async -> String {
        guard let id = json["id"] as? String else {
            return errorResponse("Missing 'id' field")
        }
        guard let engine = decoderEngine, let store = decoderStore else {
            return errorResponse("No decoder engine available")
        }
        await MainActor.run {
            var config = store.config(for: id)
            config.enabled = false
            store.updateConfig(config)
            engine.rebuildDecoders()
        }
        return okResponse()
    }

    private func handleDecoderMessages(_ json: [String: Any]) async -> String {
        guard let engine = decoderEngine else {
            return errorResponse("No decoder engine available")
        }
        let allMessages = await MainActor.run { engine.messages }
        let total = allMessages.count

        var filtered = allMessages

        // Filter by since (Unix timestamp in milliseconds)
        if let since = json["since"] as? Int {
            let sinceDate = Date(timeIntervalSince1970: Double(since) / 1000.0)
            filtered = filtered.filter { $0.timestamp >= sinceDate }
        }

        // Apply limit
        if let limit = json["limit"] as? Int, limit > 0 {
            filtered = Array(filtered.suffix(limit))
        }

        let messages: [[String: Any]] = filtered.map { msg in
            let fields: [[String: String]] = msg.fields.map { field in
                ["name": field.name, "value": field.value]
            }
            return [
                "timestamp": Self.isoFormatter.string(from: msg.timestamp),
                "direction": msg.direction.rawValue,
                "decoder": msg.decoderName,
                "summary": msg.summary,
                "fields": fields
            ]
        }

        return okResponseWith(["messages": messages, "total": total])
    }

    private func handleLogStart(_ json: [String: Any]) async -> String {
        guard let path = json["path"] as? String else {
            return errorResponse("Missing 'path' field")
        }
        let timestamped = json["timestamped"] as? Bool ?? false
        let format: LogFormat = timestamped ? .timestamped : .raw
        let url = URL(fileURLWithPath: path)

        let newLogger = SessionLogger(fileURL: url, format: format)
        do {
            try newLogger.start()
            sessionLogger = newLogger
            await MainActor.run {
                onLogStateChanged?(true, url, format)
            }
            return okResponse()
        } catch {
            return errorResponse("Failed to start logging: \(error.localizedDescription)")
        }
    }

    private func handleLogStop() async -> String {
        guard let logger = sessionLogger, logger.isActive else {
            return errorResponse("Not currently logging")
        }
        logger.stop()
        sessionLogger = nil
        await MainActor.run {
            onLogStateChanged?(false, nil, nil)
        }
        return okResponse()
    }

    private func handleConfigGet() async -> String {
        guard let conn = connection else {
            return errorResponse("No serial connection")
        }
        let config = await MainActor.run { conn.config }
        let dict: [String: Any] = [
            "baud_rate": config.baudRate,
            "data_bits": config.dataBits.rawValue,
            "stop_bits": config.stopBits.rawValue,
            "parity": config.parity.rawValue,
            "flow_control_cts": config.flowControlCTS,
            "flow_control_xon": config.flowControlXON
        ]
        return okResponseWith(["config": dict])
    }

    private func handleConfigUpdate(_ json: [String: Any]) async -> String {
        guard let conn = connection else {
            return errorResponse("No serial connection")
        }
        do {
            try await MainActor.run {
                var config = conn.config

                if let baud = json["baud_rate"] as? Int {
                    config.baudRate = baud
                }
                if let dataBits = json["data_bits"] as? Int,
                   let db = SerialPortConfig.DataBits(rawValue: dataBits) {
                    config.dataBits = db
                }
                if let stopBits = json["stop_bits"] as? String,
                   let sb = SerialPortConfig.StopBits(rawValue: stopBits) {
                    config.stopBits = sb
                }
                if let parity = json["parity"] as? String,
                   let p = SerialPortConfig.Parity(rawValue: parity) {
                    config.parity = p
                }
                if let cts = json["flow_control_cts"] as? Bool {
                    config.flowControlCTS = cts
                }
                if let xon = json["flow_control_xon"] as? Bool {
                    config.flowControlXON = xon
                }

                try conn.updateConfig(config)
            }
            return okResponse()
        } catch {
            return errorResponse(error.localizedDescription)
        }
    }

    private func handleSessionInfo() async -> String {
        guard let config = sessionConfig else {
            return errorResponse("No session config available")
        }
        let (connected, sent, received) = await MainActor.run {
            (connection?.isConnected ?? false,
             connection?.bytesSent ?? 0,
             connection?.bytesReceived ?? 0)
        }
        var result: [String: Any] = [
            "id": config.id.uuidString,
            "name": config.name,
            "type": config.connectionType.rawValue,
            "connected": connected,
            "bytes_sent": sent,
            "bytes_received": received
        ]

        // Include reconnect state if available (headless sessions)
        if let stateProvider = sessionStateProvider {
            result["state"] = stateProvider()
        }
        if let reconnectInfo = reconnectInfoProvider?() {
            result["reconnect_count"] = reconnectInfo.count
            if let since = reconnectInfo.since {
                result["reconnect_since"] = Self.isoFormatter.string(from: since)
            }
        }

        return okResponseWith(result)
    }

    // MARK: - Subscribe / Unsubscribe

    private static let eventFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private func handleSubscribe(_ json: [String: Any]) async -> String {
        guard let channels = json["channels"] as? [String], !channels.isEmpty else {
            return errorResponse("Missing or empty 'channels' array")
        }

        let validChannels: Set<String> = ["hex", "decoder", "rx"]
        let requested = Set(channels)
        let invalid = requested.subtracting(validChannels)
        if !invalid.isEmpty {
            return errorResponse("Invalid channels: \(invalid.sorted().joined(separator: ", ")). Valid: hex, decoder, rx")
        }

        // Clean up previous subscriptions
        teardownSubscriptions()
        subscribedChannels = requested

        let fd = clientFD

        if requested.contains("hex") {
            let token = UUID()
            hexObserverToken = token
            await MainActor.run { [weak self] in
                self?.hexStore?.linesFlushedObservers[token] = { [weak self] lines in
                    self?.pushHexEvents(lines, fd: fd)
                }
            }
        }

        if requested.contains("decoder") {
            let token = UUID()
            decoderObserverToken = token
            await MainActor.run { [weak self] in
                self?.decoderEngine?.messagesDecodedObservers[token] = { [weak self] messages in
                    self?.pushDecoderEvents(messages, fd: fd)
                }
            }
        }

        if requested.contains("rx") {
            await MainActor.run { [weak self] in
                guard let self, let conn = self.connection else { return }
                let index = conn.dataObservers.count
                self.rxObserverIndex = index
                conn.dataObservers.append { [weak self] data in
                    self?.pushRXEvent(data, fd: fd)
                }
            }
        }

        return okResponseWith(["subscribed": Array(requested.sorted())])
    }

    private func handleUnsubscribe() -> String {
        teardownSubscriptions()
        return okResponse()
    }

    private func teardownSubscriptions() {
        if let token = hexObserverToken {
            hexStore?.linesFlushedObservers.removeValue(forKey: token)
            hexObserverToken = nil
        }
        if let token = decoderObserverToken {
            decoderEngine?.messagesDecodedObservers.removeValue(forKey: token)
            decoderObserverToken = nil
        }
        if let index = rxObserverIndex {
            // Remove by setting to no-op (can't remove by index safely; set to empty closure)
            if let conn = connection, index < conn.dataObservers.count {
                conn.dataObservers[index] = { _ in }
            }
            rxObserverIndex = nil
        }
        subscribedChannels.removeAll()
    }

    // MARK: - Event Push Methods

    private func pushHexEvents(_ lines: [HexLine], fd: Int32) {
        for line in lines {
            let event: [String: Any] = [
                "event": "hex",
                "data": [
                    "offset": line.offset,
                    "hex": line.hexString,
                    "ascii": line.asciiString,
                    "direction": line.direction == .tx ? "TX" : "RX",
                    "timestamp": Self.eventFormatter.string(from: line.timestamp)
                ]
            ]
            if let str = jsonEncodeOptional(event) {
                writeToClient(fd: fd, string: str + "\n")
            }
        }
    }

    private func pushDecoderEvents(_ messages: [DecodedMessage], fd: Int32) {
        for msg in messages {
            let fields: [[String: String]] = msg.fields.map { ["name": $0.name, "value": $0.value] }
            let event: [String: Any] = [
                "event": "decoder",
                "data": [
                    "timestamp": Self.eventFormatter.string(from: msg.timestamp),
                    "direction": msg.direction.rawValue,
                    "decoder": msg.decoderName,
                    "summary": msg.summary,
                    "fields": fields
                ]
            ]
            if let str = jsonEncodeOptional(event) {
                writeToClient(fd: fd, string: str + "\n")
            }
        }
    }

    private func pushRXEvent(_ data: Data, fd: Int32) {
        let hexStr = data.map { String(format: "%02X", $0) }.joined()
        let text = String(data: data, encoding: .utf8) ?? ""
        let event: [String: Any] = [
            "event": "rx",
            "data": [
                "bytes": hexStr,
                "text": text,
                "length": data.count,
                "timestamp": Self.eventFormatter.string(from: Date())
            ]
        ]
        if let str = jsonEncodeOptional(event) {
            writeToClient(fd: fd, string: str + "\n")
        }
    }

    // MARK: - Thread-safe Write

    private func writeToClient(fd: Int32, string: String) {
        writeLock.lock()
        defer { writeLock.unlock() }
        guard fd >= 0 else { return }
        let data = string.data(using: .utf8)!
        _ = data.withUnsafeBytes { buf in
            write(fd, buf.baseAddress!, buf.count)
        }
    }

    // MARK: - Pause Gate

    private func waitForPauseGate() async {
        while isPausedGate {
            await withCheckedContinuation { continuation in
                if !isPausedGate {
                    continuation.resume()
                    return
                }
                pauseContinuation = continuation
            }
        }

        // If step mode, re-pause after this command
        // (step() sets isPausedGate=true before releasing)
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

    private func errorResponseWith(_ error: String, buffer: String) -> String {
        jsonEncode(["ok": false, "error": error, "buffer": buffer])
    }

    private func jsonEncode(_ dict: [String: Any]) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return "{\"ok\":false,\"error\":\"JSON encoding failed\"}"
        }
        return str
    }

    private func jsonEncodeOptional(_ dict: [String: Any]) -> String? {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return nil
        }
        return str
    }
}
