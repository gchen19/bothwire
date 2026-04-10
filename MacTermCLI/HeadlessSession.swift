import Foundation
#if canImport(Combine)
import Combine
#endif

/// A headless serial session that wires up all components without SwiftUI.
///
/// Mirrors `SessionContainerView.onAppear` wiring:
/// - SerialConnection → HexDataStore (RX/TX byte tracking)
/// - SerialConnection → DecoderEngine (protocol decoding)
/// - SerialConnection → ScriptReceiveBuffer (waitFor support)
/// - ScriptServer (socket commands: send, hex_dump, session_info, etc.)
/// - Optional SessionLogger (via onLogStateChanged)
class HeadlessSession {
    enum SessionState: String {
        case connected
        case reconnecting
        case failed
        case disconnected
    }

    let sessionID: UUID
    let config: SessionConfig
    private(set) var connection: SerialConnection
    let hexStore: HexDataStore
    let decoderEngine: DecoderEngine
    let decoderStore: DecoderStore
    let scriptServer: ScriptServer
    let receiveBuffer: ScriptReceiveBuffer

    private var logger: SessionLogger?
    private var companionLoggers: [CompanionLogger] = []
    private var hexObserverToken: UUID?
    private var decoderObserverToken: UUID?

    /// Called when the script server starts/stops logging.
    var onLogStateChanged: ((Bool, URL?, LogFormat?) -> Void)?

    /// Called when data is received from the serial port (for interactive stdout).
    var onDataReceived: ((Data) -> Void)?

    /// Called when the session state changes.
    var onStateChanged: ((SessionState) -> Void)?

    /// Local echo setting for script server sends.
    var localEcho: Bool = false {
        didSet { scriptServer.localEcho = localEcho }
    }

    var socketPath: String { scriptServer.socketPath }

    // MARK: - Reconnect State

    private(set) var state: SessionState = .disconnected
    var reconnectEnabled = false
    var reconnectTimeout: TimeInterval = 30
    private(set) var reconnectCount = 0
    private(set) var reconnectSince: Date?
    private var reconnectTimer: DispatchSourceTimer?

    init(config: SessionConfig) {
        self.sessionID = config.id
        self.config = config

        connection = SerialConnection(
            portPath: config.serialPort,
            config: config.serialPortConfig
        )
        hexStore = HexDataStore()
        hexStore.isViewVisible = true  // Always publish — no SwiftUI view, but CLI reads lines
        decoderEngine = DecoderEngine()
        decoderEngine.isViewVisible = true  // Always publish — CLI reads messages
        decoderStore = DecoderStore()
        receiveBuffer = ScriptReceiveBuffer()
        scriptServer = ScriptServer(sessionID: config.id)
    }

    /// Connect to the serial port and start the socket server.
    func start() throws {
        // Wire decoder engine
        decoderEngine.configure(with: decoderStore)

        // Wire script server dependencies
        scriptServer.connection = connection
        scriptServer.receiveBuffer = receiveBuffer
        scriptServer.hexStore = hexStore
        scriptServer.decoderEngine = decoderEngine
        scriptServer.decoderStore = decoderStore
        scriptServer.sessionConfig = config
        scriptServer.localEcho = localEcho
        scriptServer.sessionStateProvider = { [weak self] in self?.state.rawValue ?? "disconnected" }
        scriptServer.reconnectInfoProvider = { [weak self] in
            guard let self else { return (0, nil) }
            return (self.reconnectCount, self.reconnectSince)
        }
        scriptServer.onLogStateChanged = { [weak self] isOn, url, format in
            self?.handleLogStateChanged(isOn: isOn, url: url, format: format)
        }

        // Wire data flow
        wireConnection(connection)

        // Connect
        try connection.connect()
        setState(.connected)

        // Start socket server
        scriptServer.start()
    }

    /// Disconnect and clean up all resources.
    func stop() {
        reconnectTimer?.cancel()
        reconnectTimer = nil
        scriptServer.stop()
        connection.disconnect()
        stopCompanionLoggers()
        logger?.stop()
        logger = nil
        decoderEngine.resetDecoders()
        setState(.disconnected)
    }

    // MARK: - Connection Wiring

    private func wireConnection(_ conn: SerialConnection) {
        conn.onDataReceived = { [weak self] data in
            guard let self else { return }
            self.hexStore.appendRX(data)
            let _ = self.decoderEngine.processData(data, direction: .rx)
            self.logger?.log(data)
            self.onDataReceived?(data)
        }

        conn.dataObservers = []
        conn.dataObservers.append { [weak receiveBuffer] data in
            receiveBuffer?.feed(data)
        }
    }

    // MARK: - Reconnect

    /// Called when the port disconnects. If reconnect is enabled, starts polling.
    func handleDisconnect() {
        connection.disconnect()

        guard reconnectEnabled else {
            setState(.disconnected)
            return
        }

        reconnectSince = Date()
        setState(.reconnecting)

        let deadline = Date().addingTimeInterval(reconnectTimeout)
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        timer.schedule(deadline: .now() + .milliseconds(500), repeating: .milliseconds(500))
        timer.setEventHandler { [weak self] in
            self?.attemptReconnect(deadline: deadline)
        }
        timer.resume()
        reconnectTimer = timer
    }

    private func attemptReconnect(deadline: Date) {
        if Date() > deadline {
            reconnectTimer?.cancel()
            reconnectTimer = nil
            reconnectSince = nil
            DispatchQueue.main.async { [weak self] in
                self?.setState(.failed)
            }
            return
        }

        // Check if port exists
        guard FileManager.default.fileExists(atPath: config.serialPort) else { return }

        // Try to open
        let newConn = SerialConnection(
            portPath: config.serialPort,
            config: config.serialPortConfig
        )
        do {
            try newConn.connect()
        } catch {
            return  // Port exists but not ready yet — keep polling
        }

        // Success — swap connection
        reconnectTimer?.cancel()
        reconnectTimer = nil
        reconnectCount += 1
        reconnectSince = nil

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.wireConnection(newConn)
            self.connection = newConn
            self.scriptServer.connection = newConn

            // Clear stale buffer
            _ = self.receiveBuffer.getBuffer(clear: true)

            self.setState(.connected)
        }
    }

    private func setState(_ newState: SessionState) {
        state = newState
        onStateChanged?(newState)
    }

    // MARK: - Logging

    private func handleLogStateChanged(isOn: Bool, url: URL?, format: LogFormat?) {
        if isOn, let url = url {
            stopCompanionLoggers()
            logger?.stop()
            logger = scriptServer.sessionLogger
            startCompanionLoggers(baseURL: url)
        } else {
            stopCompanionLoggers()
            logger?.stop()
            logger = nil
            scriptServer.sessionLogger = nil
        }
        onLogStateChanged?(isOn, url, format)
    }

    private func startCompanionLoggers(baseURL: URL) {
        // Decoder companion (plain text)
        let dURL = CompanionLogger.companionURL(baseURL, suffix: "decoder")
        let dLog = CompanionLogger(fileURL: dURL)
        try? dLog.start(header: CompanionLogger.makeHeader("Decoder"))
        companionLoggers.append(dLog)

        let dToken = UUID()
        decoderObserverToken = dToken
        decoderEngine.messagesDecodedObservers[dToken] = { [weak dLog] messages in
            for msg in messages {
                dLog?.log(CompanionLogger.formatDecoderMessage(msg))
            }
        }

        // Hex companion (plain text)
        let hURL = CompanionLogger.companionURL(baseURL, suffix: "hex")
        let hLog = CompanionLogger(fileURL: hURL)
        try? hLog.start(header: CompanionLogger.makeHeader("Hex"))
        companionLoggers.append(hLog)

        let hToken = UUID()
        hexObserverToken = hToken
        hexStore.linesFlushedObservers[hToken] = { [weak hLog] lines in
            for line in lines {
                hLog?.log(line.fullString)
            }
        }
    }

    private func stopCompanionLoggers() {
        if let token = decoderObserverToken {
            decoderEngine.messagesDecodedObservers.removeValue(forKey: token)
            decoderObserverToken = nil
        }
        if let token = hexObserverToken {
            hexStore.linesFlushedObservers.removeValue(forKey: token)
            hexObserverToken = nil
        }
        for logger in companionLoggers {
            logger.stop()
        }
        companionLoggers.removeAll()
    }
}
