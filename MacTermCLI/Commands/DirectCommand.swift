import ArgumentParser
import Foundation

// MARK: - Argument Enums

enum ParityOption: String, CaseIterable, ExpressibleByArgument {
    case none
    case odd
    case even
}

enum StopBitsOption: String, CaseIterable, ExpressibleByArgument {
    case one = "1"
    case onePointFive = "1.5"
    case two = "2"
}

struct DirectCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "direct",
        abstract: "Open a headless serial session (no GUI required)"
    )

    @Argument(help: "Serial port path (e.g., /dev/cu.usbserial-1420)", completion: .file())
    var port: String

    @Option(name: .long, help: "Baud rate (default: 115200)")
    var baud: Int = 115200

    @Option(name: [.customLong("data-bits")], help: "Data bits: 5, 6, 7, 8 (default: 8)")
    var dataBits: Int = 8

    @Option(name: [.customLong("stop-bits")], help: "Stop bits: 1, 1.5, 2 (default: 1)")
    var stopBits: StopBitsOption = .one

    @Option(name: .long, help: "Parity: none, odd, even (default: none)")
    var parity: ParityOption = .none

    @Flag(name: [.customLong("rts-cts")], help: "Enable RTS/CTS hardware flow control")
    var rtsCts = false

    @Flag(name: [.customLong("xon-xoff")], help: "Enable XON/XOFF software flow control")
    var xonXoff = false

    @Flag(name: .long, help: "Enable local echo")
    var echo = false

    @Flag(name: .long, help: "Run in background (socket only, no stdin/stdout)")
    var background = false

    func run() throws {
        let config = try buildConfig()
        let session = HeadlessSession(config: config)
        session.localEcho = echo

        if background {
            try runBackground(session: session)
        } else {
            try runInteractive(session: session)
        }
    }

    // MARK: - Config Builder

    func buildConfig() throws -> SessionConfig {
        let portConfig = try buildSerialConfig()

        var config = SessionConfig(
            name: port.components(separatedBy: "/").last ?? "Serial",
            connectionType: .serial
        )
        config.serialPort = port
        config.baudRate = baud
        config.serialPortConfig = portConfig
        return config
    }

    func buildSerialConfig() throws -> SerialPortConfig {
        var config = SerialPortConfig()
        config.baudRate = baud

        switch dataBits {
        case 5: config.dataBits = .five
        case 6: config.dataBits = .six
        case 7: config.dataBits = .seven
        case 8: config.dataBits = .eight
        default:
            throw ValidationError("Invalid data bits: \(dataBits). Must be 5, 6, 7, or 8.")
        }

        switch stopBits {
        case .one:          config.stopBits = .one
        case .onePointFive: config.stopBits = .onePointFive
        case .two:          config.stopBits = .two
        }

        switch parity {
        case .none: config.parity = .none
        case .odd:  config.parity = .odd
        case .even: config.parity = .even
        }

        config.flowControlCTS = rtsCts
        config.flowControlXON = xonXoff

        return config
    }

    // MARK: - Interactive Mode

    private func runInteractive(session: HeadlessSession) throws {
        // Save terminal state
        var originalTermios = termios()
        tcgetattr(STDIN_FILENO, &originalTermios)
        let savedTermios = originalTermios

        // Set raw mode
        var raw = originalTermios
        cfmakeraw(&raw)
        tcsetattr(STDIN_FILENO, TCSANOW, &raw)

        // Print session info to stderr (stdout is for serial data)
        FileHandle.standardError.write(
            "Connected to \(port) at \(baud) baud\n".data(using: .utf8)!
        )
        FileHandle.standardError.write(
            "Session: \(session.sessionID)\n".data(using: .utf8)!
        )
        FileHandle.standardError.write(
            "Socket: \(session.socketPath)\n".data(using: .utf8)!
        )
        FileHandle.standardError.write(
            "Press Ctrl+C to disconnect.\n".data(using: .utf8)!
        )

        // Wire serial RX → stdout
        session.onDataReceived = { data in
            FileHandle.standardOutput.write(data)
        }

        // Connect
        do {
            try session.start()
        } catch {
            // Restore terminal before exiting
            var restore = savedTermios
            tcsetattr(STDIN_FILENO, TCSANOW, &restore)
            throw error
        }

        // Trap SIGINT for clean shutdown
        let sigintSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
        signal(SIGINT, SIG_IGN) // Ignore default handler
        sigintSource.setEventHandler {
            session.stop()
            var restore = savedTermios
            tcsetattr(STDIN_FILENO, TCSANOW, &restore)
            FileHandle.standardError.write("\nDisconnected.\n".data(using: .utf8)!)
            _Exit(0)
        }
        sigintSource.resume()

        // Read stdin → serial
        let stdinSource = DispatchSource.makeReadSource(fileDescriptor: STDIN_FILENO, queue: .main)
        stdinSource.setEventHandler {
            var buf = [UInt8](repeating: 0, count: 4096)
            let n = read(STDIN_FILENO, &buf, buf.count)
            if n > 0 {
                let data = Data(buf[0..<n])
                try? session.connection.send(data)
                session.hexStore.appendTX(data)
                if session.localEcho {
                    FileHandle.standardOutput.write(data)
                }
            } else if n == 0 {
                // EOF on stdin
                session.stop()
                var restore = savedTermios
                tcsetattr(STDIN_FILENO, TCSANOW, &restore)
                FileHandle.standardError.write("\nStdin closed. Disconnected.\n".data(using: .utf8)!)
                _Exit(0)
            }
        }
        stdinSource.resume()

        // Watch for disconnect
        session.connection.onDisconnected = { _ in
            session.stop()
            var restore = savedTermios
            tcsetattr(STDIN_FILENO, TCSANOW, &restore)
            FileHandle.standardError.write("\nPort disconnected.\n".data(using: .utf8)!)
            _Exit(1)
        }

        // Keep run loop alive
        dispatchMain()
    }

    // MARK: - Background Mode

    private func runBackground(session: HeadlessSession) throws {
        try session.start()

        FileHandle.standardError.write(
            "Session: \(session.sessionID)\n".data(using: .utf8)!
        )
        FileHandle.standardError.write(
            "Socket: \(session.socketPath)\n".data(using: .utf8)!
        )
        FileHandle.standardError.write(
            "Running in background. Use `macterm send --session \(session.sessionID)` to interact.\n".data(using: .utf8)!
        )

        // Trap SIGINT/SIGTERM for clean shutdown
        for sig in [SIGINT, SIGTERM] {
            signal(sig, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            source.setEventHandler {
                session.stop()
                FileHandle.standardError.write("\nDisconnected.\n".data(using: .utf8)!)
                _Exit(0)
            }
            source.resume()
        }

        // Watch for disconnect
        session.connection.onDisconnected = { _ in
            session.stop()
            FileHandle.standardError.write("\nPort disconnected.\n".data(using: .utf8)!)
            _Exit(1)
        }

        dispatchMain()
    }
}
