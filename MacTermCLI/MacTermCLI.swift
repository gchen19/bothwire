import ArgumentParser
import Foundation

struct MacTermCLI: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "macterm",
        abstract: "MacTerm CLI — control serial ports, sessions, and profiles",
        version: "0.1.0",
        subcommands: [
            SessionsCommand.self,
            PortsCommand.self,
            ProfilesCommand.self,
            SendCommand.self,
            ReceiveCommand.self,
            BufferCommand.self,
            ModemCommand.self,
            BreakCommand.self,
            StatusCommand.self,
            HexCommand.self,
            DecodersCommand.self,
            LogCommand.self,
            ConfigCommand.self,
            InfoCommand.self,
            DirectCommand.self,
            FollowCommand.self,
            ScriptCommand.self,
            CLISettingsCommand.self,
        ]
    )
}

// MARK: - Shared Options

struct GlobalOptions: ParsableArguments {
    @Option(name: .long, help: "Target a specific session by ID")
    var session: String?

    @Flag(name: .long, help: "Machine-readable JSON output")
    var json = false

    @Option(name: .long, help: "Override app socket path")
    var appSocket: String = "/tmp/macterm-app.sock"
}

// MARK: - Effective Values (with CLIConfig fallback)

extension GlobalOptions {
    private var config: CLIConfig { CLIConfig.load() }

    var effectiveJSON: Bool { json || (config.outputFormat == "json") }

    var effectiveSession: String? { session ?? config.defaultSession }

    var effectiveAppSocket: String {
        if appSocket != "/tmp/macterm-app.sock" { return appSocket }
        return config.appSocket ?? "/tmp/macterm-app.sock"
    }

    var formatter: OutputFormatter {
        OutputFormatter(jsonMode: effectiveJSON)
    }

    var appClient: SocketClient {
        SocketClient(socketPath: effectiveAppSocket)
    }

    /// Returns the session socket path for the active or specified session.
    func sessionSocketPath() throws -> String {
        if let sessionID = effectiveSession {
            return "/tmp/macterm-\(sessionID).sock"
        }

        // Get active session from app server
        let response = try appClient.send(["cmd": "active_session"])
        try validateResponse(response)

        guard let sessionInfo = response["session"] as? [String: Any],
              let socketPath = sessionInfo["socket_path"] as? String else {
            throw CLIError.serverError("No active serial session. Use --session <id> or select a serial session.")
        }

        return socketPath
    }

    var sessionClient: SocketClient {
        get throws {
            let path = try sessionSocketPath()
            return SocketClient(socketPath: path)
        }
    }
}
