import ArgumentParser
import Foundation
#if os(Linux)
import Glibc
private let sysConnect = Glibc.connect
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
import Darwin
private let sysConnect = Darwin.connect
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

public struct MacTermCLI: ParsableCommand {
    public init() {}
    public static let configuration = CommandConfiguration(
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

        // Try the app server first
        if appClient.isAvailable {
            do {
                let response = try appClient.send(["cmd": "active_session"])
                try validateResponse(response)

                if let sessionInfo = response["session"] as? [String: Any],
                   let socketPath = sessionInfo["socket_path"] as? String {
                    return socketPath
                }
            } catch {
                // App socket exists but not responding — fall through to auto-discovery
            }
        }

        // Auto-discover headless session sockets
        let sockets = Self.discoverSessionSockets()

        if sockets.count == 1 {
            return sockets[0]
        } else if sockets.count > 1 {
            let ids = sockets.map { URL(fileURLWithPath: $0).deletingPathExtension().lastPathComponent.replacingOccurrences(of: "macterm-", with: "") }
            throw CLIError.serverError("Multiple headless sessions found. Use --session <id> to pick one:\n" + ids.joined(separator: "\n"))
        }

        throw CLIError.serverError("No active session. Start one with 'macterm direct <port> --background' or use --session <id>.")
    }

    /// Scans /tmp for live macterm session sockets (excludes app and test sockets).
    static func discoverSessionSockets() -> [String] {
        let fm = FileManager.default
        guard let items = try? fm.contentsOfDirectory(atPath: "/tmp") else { return [] }

        return items.compactMap { name -> String? in
            guard name.hasPrefix("macterm-"),
                  name.hasSuffix(".sock"),
                  name != "macterm-app.sock",
                  !name.hasPrefix("macterm-test-") else { return nil }
            let path = "/tmp/\(name)"
            // Verify socket is live by attempting a connect
            let fd = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
            guard fd >= 0 else { return nil }
            defer { close(fd) }
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            withUnsafeMutableBytes(of: &addr.sun_path) { buf in
                let bytes = path.utf8CString
                for i in 0..<min(bytes.count, buf.count - 1) {
                    buf[i] = UInt8(bitPattern: bytes[i])
                }
            }
            let result = withUnsafePointer(to: &addr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                    sysConnect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
                }
            }
            return result == 0 ? path : nil
        }
    }

    var sessionClient: SocketClient {
        get throws {
            let path = try sessionSocketPath()
            return SocketClient(socketPath: path)
        }
    }
}
