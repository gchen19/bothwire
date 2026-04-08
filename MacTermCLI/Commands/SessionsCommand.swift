import ArgumentParser
import Foundation

struct SessionsCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "sessions",
        abstract: "Manage active sessions",
        subcommands: [
            List.self,
            Create.self,
            Close.self,
            Select.self,
        ],
        defaultSubcommand: List.self
    )

    // MARK: - List

    struct List: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "List active sessions")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let fmt = options.formatter

            // Try app server first; fall back to headless discovery
            if options.appClient.isAvailable {
                do {
                    let response = try options.appClient.send(["cmd": "list_sessions"])
                    try validateResponse(response)

                    if fmt.jsonMode {
                        fmt.printResult(response)
                        return
                    }

                    guard let sessions = response["sessions"] as? [[String: Any]] else { return }
                    if sessions.isEmpty {
                        print("No active sessions.")
                        return
                    }

                    var rows: [[String]] = []
                    for s in sessions {
                        let id = s["id"] as? String ?? ""
                        let name = s["name"] as? String ?? ""
                        let type = s["type"] as? String ?? ""
                        let selected = (s["selected"] as? Bool == true) ? "→" : " "
                        let shortID = String(id.prefix(8))
                        rows.append([selected, shortID, type, name])
                    }
                    fmt.printTable(headers: [" ", "ID", "TYPE", "NAME"], rows: rows)
                    return
                } catch {
                    // App socket not responding — fall through
                }
            }

            // Discover headless sessions
            let sockets = GlobalOptions.discoverSessionSockets()
            if sockets.isEmpty {
                if fmt.jsonMode {
                    fmt.printJSON(["ok": true, "sessions": [] as [Any]])
                } else {
                    print("No active sessions.")
                }
                return
            }

            if fmt.jsonMode {
                let sessions = sockets.map { path -> [String: Any] in
                    let id = URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
                        .replacingOccurrences(of: "macterm-", with: "")
                    return ["id": id, "type": "headless", "socket_path": path]
                }
                fmt.printJSON(["ok": true, "sessions": sessions])
            } else {
                var rows: [[String]] = []
                for path in sockets {
                    let id = URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
                        .replacingOccurrences(of: "macterm-", with: "")
                    let shortID = String(id.prefix(8))
                    rows.append([" ", shortID, "headless", "direct"])
                }
                fmt.printTable(headers: [" ", "ID", "TYPE", "NAME"], rows: rows)
            }
        }
    }

    // MARK: - Create

    struct Create: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Create a new session",
            subcommands: [Serial.self, Shell.self, SSH.self]
        )

        struct Serial: ParsableCommand {
            static let configuration = CommandConfiguration(abstract: "Create a serial session")

            @Argument(help: "Serial port path (e.g., /dev/cu.usbserial-1420)")
            var port: String

            @Option(name: .long, help: "Baud rate")
            var baud: Int = 115200

            @Option(name: .long, help: "Data bits (5, 6, 7, 8)")
            var dataBits: Int = 8

            @Option(name: .long, help: "Stop bits (1, 1.5, 2)")
            var stopBits: String = "1"

            @Option(name: .long, help: "Parity (None, Even, Odd)")
            var parity: String = "None"

            @Option(name: .long, help: "Session name")
            var name: String?

            @OptionGroup var options: GlobalOptions

            func run() throws {
                var cmd: [String: Any] = [
                    "cmd": "create_session",
                    "type": "Serial",
                    "serial_port": port,
                    "baud_rate": baud,
                    "data_bits": dataBits,
                    "stop_bits": stopBits,
                    "parity": parity,
                ]
                if let n = name { cmd["name"] = n }

                let response = try options.appClient.send(cmd)
                try validateResponse(response)

                let fmt = options.formatter
                if fmt.jsonMode {
                    fmt.printResult(response)
                } else {
                    let id = response["session_id"] as? String ?? ""
                    let socketPath = response["socket_path"] as? String ?? "none"
                    print("Session created: \(String(id.prefix(8)))")
                    print("Socket: \(socketPath)")
                }
            }
        }

        struct Shell: ParsableCommand {
            static let configuration = CommandConfiguration(abstract: "Create a local shell session")

            @Option(name: .long, help: "Session name")
            var name: String = "Local Shell"

            @OptionGroup var options: GlobalOptions

            func run() throws {
                let cmd: [String: Any] = [
                    "cmd": "create_session",
                    "type": "Local Shell",
                    "name": name,
                ]
                let response = try options.appClient.send(cmd)
                try validateResponse(response)

                let fmt = options.formatter
                if fmt.jsonMode {
                    fmt.printResult(response)
                } else {
                    let id = response["session_id"] as? String ?? ""
                    print("Session created: \(String(id.prefix(8)))")
                }
            }
        }

        struct SSH: ParsableCommand {
            static let configuration = CommandConfiguration(
                commandName: "ssh",
                abstract: "Create an SSH session"
            )

            @Argument(help: "Host to connect to")
            var host: String

            @Option(name: .long, help: "SSH port")
            var port: Int = 22

            @Option(name: .long, help: "Username")
            var username: String = ""

            @Option(name: .long, help: "Identity file path")
            var identityFile: String?

            @Option(name: .long, help: "Session name")
            var name: String?

            @OptionGroup var options: GlobalOptions

            func run() throws {
                var cmd: [String: Any] = [
                    "cmd": "create_session",
                    "type": "SSH",
                    "host": host,
                    "port": port,
                    "username": username,
                ]
                if let n = name { cmd["name"] = n }
                if let id = identityFile { cmd["identity_file"] = id }

                let response = try options.appClient.send(cmd)
                try validateResponse(response)

                let fmt = options.formatter
                if fmt.jsonMode {
                    fmt.printResult(response)
                } else {
                    let id = response["session_id"] as? String ?? ""
                    print("Session created: \(String(id.prefix(8)))")
                }
            }
        }
    }

    // MARK: - Close

    struct Close: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Close a session")

        @Argument(help: "Session ID to close")
        var sessionID: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let response = try options.appClient.send([
                "cmd": "close_session",
                "session_id": sessionID,
            ])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Session closed.")
            }
        }
    }

    // MARK: - Select

    struct Select: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Switch the active session")

        @Argument(help: "Session ID to select")
        var sessionID: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let response = try options.appClient.send([
                "cmd": "select_session",
                "session_id": sessionID,
            ])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Session selected.")
            }
        }
    }
}
