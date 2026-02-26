import Foundation
import Combine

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

    // MARK: - Private

    let socketPath: String
    private var serverFD: Int32 = -1
    private var clientFD: Int32 = -1
    private var listenTask: Task<Void, Never>?
    private var clientTask: Task<Void, Never>?

    // Pause gate
    private var pauseContinuation: CheckedContinuation<Void, Never>?
    private var isPausedGate = false

    init(sessionID: UUID) {
        self.socketPath = "/tmp/macterm-\(sessionID.uuidString).sock"
    }

    deinit {
        stop()
    }

    // MARK: - Server Lifecycle

    func start() {
        // Clean up stale socket
        unlink(socketPath)

        // Create Unix domain socket
        serverFD = socket(AF_UNIX, SOCK_STREAM, 0)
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
            Darwin.close(serverFD)
            serverFD = -1
            return
        }

        guard listen(serverFD, 1) == 0 else {
            addLog("Failed to listen on socket: \(String(cString: strerror(errno)))", level: .error)
            Darwin.close(serverFD)
            serverFD = -1
            return
        }

        isRunning = true

        // Accept connections on a background thread
        listenTask = Task.detached { [weak self] in
            await self?.acceptLoop()
        }
    }

    func stop() {
        isRunning = false
        listenTask?.cancel()
        clientTask?.cancel()

        // Release pause gate if held
        if let cont = pauseContinuation {
            pauseContinuation = nil
            cont.resume()
        }

        if clientFD >= 0 {
            Darwin.close(clientFD)
            clientFD = -1
        }
        if serverFD >= 0 {
            Darwin.close(serverFD)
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
                Darwin.close(clientFD)
            }
            clientFD = newClient

            await MainActor.run {
                clientConnected = true
                scriptState = .running
                isPausedGate = false
            }

            addLog("Script connected", level: .info)
            await handleClient(fd: newClient)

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
                let responseData = (response + "\n").data(using: .utf8)!
                _ = responseData.withUnsafeBytes { buf in
                    write(fd, buf.baseAddress!, buf.count)
                }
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
                let appearance = TerminalAppearance.shared
                if appearance.localEcho {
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
}
