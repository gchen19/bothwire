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

// MARK: - Helpers

extension GlobalOptions {
    var formatter: OutputFormatter {
        OutputFormatter(jsonMode: json)
    }

    var appClient: SocketClient {
        SocketClient(socketPath: appSocket)
    }

    /// Returns the session socket path for the active or specified session.
    func sessionSocketPath() throws -> String {
        if let sessionID = session {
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
