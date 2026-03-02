import Foundation
import Combine

/// A headless serial session that wires up all components without SwiftUI.
///
/// Mirrors `SessionContainerView.onAppear` wiring:
/// - SerialConnection → HexDataStore (RX/TX byte tracking)
/// - SerialConnection → DecoderEngine (protocol decoding)
/// - SerialConnection → ScriptReceiveBuffer (waitFor support)
/// - ScriptServer (socket commands: send, hex_dump, session_info, etc.)
/// - Optional SessionLogger (via onLogStateChanged)
class HeadlessSession {
    let sessionID: UUID
    let config: SessionConfig
    let connection: SerialConnection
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

    /// Local echo setting for script server sends.
    var localEcho: Bool = false {
        didSet { scriptServer.localEcho = localEcho }
    }

    var socketPath: String { scriptServer.socketPath }

    init(config: SessionConfig) {
        self.sessionID = config.id
        self.config = config

        connection = SerialConnection(
            portPath: config.serialPort,
            config: config.serialPortConfig
        )
        hexStore = HexDataStore()
        decoderEngine = DecoderEngine()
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
        scriptServer.onLogStateChanged = { [weak self] isOn, url, format in
            self?.handleLogStateChanged(isOn: isOn, url: url, format: format)
        }

        // Wire data flow: connection → hex store + decoder engine + receive buffer + onDataReceived
        connection.onDataReceived = { [weak self] data in
            guard let self else { return }
            self.hexStore.appendRX(data)
            let _ = self.decoderEngine.processData(data, direction: .rx)
            self.onDataReceived?(data)
        }

        connection.dataObservers.append { [weak receiveBuffer] data in
            receiveBuffer?.feed(data)
        }

        // Connect
        try connection.connect()

        // Start socket server
        scriptServer.start()
    }

    /// Disconnect and clean up all resources.
    func stop() {
        scriptServer.stop()
        connection.disconnect()
        stopCompanionLoggers()
        logger?.stop()
        logger = nil
        decoderEngine.resetDecoders()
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
