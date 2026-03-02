import ArgumentParser
import Foundation

struct HexCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "hex",
        abstract: "Hex dump operations",
        subcommands: [Dump.self, Clear.self],
        defaultSubcommand: Dump.self
    )

    // MARK: - Dump

    struct Dump: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Show hex dump of session data")

        @Option(name: .long, help: "Show only the last N lines")
        var last: Int?

        @Flag(name: .long, help: "Stream new hex lines as they arrive")
        var follow = false

        @OptionGroup var options: GlobalOptions

        func run() throws {
            // One-shot dump first
            let client = try options.sessionClient

            var cmd: [String: Any] = ["cmd": "hex_dump"]
            if let last = last {
                cmd["last"] = last
            }

            let response = try client.send(cmd)
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode && !follow {
                fmt.printResult(response)
                return
            }

            let entries = response["entries"] as? [[String: Any]] ?? []
            let rxBytes = response["rx_bytes"] as? Int ?? 0
            let txBytes = response["tx_bytes"] as? Int ?? 0

            if !entries.isEmpty || !follow {
                for entry in entries {
                    let dir = entry["direction"] as? String ?? "??"
                    let hex = entry["hex"] as? String ?? ""
                    let ascii = entry["ascii"] as? String ?? ""
                    let offset = entry["offset"] as? Int ?? 0
                    print(String(format: "%@ %08X  %@  %@", dir, offset, hex, ascii))
                }

                if !follow {
                    if entries.isEmpty {
                        print("No hex data captured yet.")
                    } else {
                        print("\nRX: \(rxBytes) bytes  TX: \(txBytes) bytes")
                    }
                    return
                }
            }

            // --follow mode: switch to streaming
            let socketPath = try options.sessionSocketPath()
            let streamClient = StreamingSocketClient(socketPath: socketPath)
            let jsonMode = fmt.jsonMode

            streamClient.onEvent = { event in
                guard let data = event["data"] as? [String: Any] else { return }
                if jsonMode {
                    if let jsonData = try? JSONSerialization.data(withJSONObject: event, options: [.sortedKeys]),
                       let str = String(data: jsonData, encoding: .utf8) {
                        print(str)
                    }
                } else {
                    let dir = data["direction"] as? String ?? "??"
                    let offset = data["offset"] as? Int ?? 0
                    let hex = data["hex"] as? String ?? ""
                    let ascii = data["ascii"] as? String ?? ""
                    print(String(format: "%@ %08X  %@  %@", dir, offset, hex, ascii))
                }
                fflush(stdout)
            }

            streamClient.onDisconnect = {
                FileHandle.standardError.write("Connection lost.\n".data(using: .utf8)!)
                _Exit(1)
            }

            try streamClient.connect()
            streamClient.subscribe(channels: ["hex"])

            let sigintSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
            signal(SIGINT, SIG_IGN)
            sigintSource.setEventHandler {
                streamClient.unsubscribe()
                streamClient.disconnect()
                _Exit(0)
            }
            sigintSource.resume()

            dispatchMain()
        }
    }

    // MARK: - Clear

    struct Clear: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Clear hex dump data")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "hex_clear"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Hex data cleared.")
            }
        }
    }
}
