import ArgumentParser
import Foundation

struct DecodersCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "decoders",
        abstract: "Protocol decoder operations",
        subcommands: [List.self, Enable.self, Disable.self, Messages.self],
        defaultSubcommand: List.self
    )

    // MARK: - List

    struct List: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "List available protocol decoders")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "decoder_list"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            let decoders = response["decoders"] as? [[String: Any]] ?? []
            if decoders.isEmpty {
                print("No decoders available.")
                return
            }

            var rows: [[String]] = []
            for decoder in decoders {
                let id = decoder["id"] as? String ?? ""
                let name = decoder["name"] as? String ?? ""
                let enabled = (decoder["enabled"] as? Bool == true) ? "ON" : "OFF"
                let ansi = (decoder["ansi_injection"] as? Bool == true) ? "ON" : "OFF"
                rows.append([id, name, enabled, ansi])
            }
            fmt.printTable(headers: ["ID", "Name", "Enabled", "ANSI"], rows: rows)
        }
    }

    // MARK: - Enable

    struct Enable: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Enable a protocol decoder")

        @Argument(help: "Decoder ID (e.g., at-commands, nmea-0183)")
        var id: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "decoder_enable", "id": id])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Decoder '\(id)' enabled.")
            }
        }
    }

    // MARK: - Disable

    struct Disable: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Disable a protocol decoder")

        @Argument(help: "Decoder ID (e.g., at-commands, nmea-0183)")
        var id: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "decoder_disable", "id": id])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Decoder '\(id)' disabled.")
            }
        }
    }

    // MARK: - Messages

    struct Messages: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Show decoded protocol messages")

        @Option(name: .long, help: "Maximum number of messages to show")
        var limit: Int?

        @Option(name: .long, help: "Only show messages since this Unix timestamp (ms)")
        var since: Int?

        @Flag(name: .long, help: "Stream new decoded messages as they arrive")
        var follow = false

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            var cmd: [String: Any] = ["cmd": "decoder_messages"]
            if let limit = limit {
                cmd["limit"] = limit
            }
            if let since = since {
                cmd["since"] = since
            }

            let response = try client.send(cmd)
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode && !follow {
                fmt.printResult(response)
                return
            }

            let messages = response["messages"] as? [[String: Any]] ?? []
            let total = response["total"] as? Int ?? 0

            if !messages.isEmpty || !follow {
                for msg in messages {
                    Self.printDecoderMessage(msg)
                }

                if !follow {
                    if messages.isEmpty {
                        print("No decoded messages. (\(total) total)")
                    } else if messages.count < total {
                        print("\nShowing \(messages.count) of \(total) messages.")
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
                    Self.printDecoderMessage(data)
                }
                fflush(stdout)
            }

            streamClient.onDisconnect = {
                FileHandle.standardError.write("Connection lost.\n".data(using: .utf8)!)
                _Exit(1)
            }

            try streamClient.connect()
            streamClient.subscribe(channels: ["decoder"])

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

        static func printDecoderMessage(_ msg: [String: Any]) {
            let timestamp = msg["timestamp"] as? String ?? ""
            let direction = msg["direction"] as? String ?? ""
            let decoder = msg["decoder"] as? String ?? ""
            let summary = msg["summary"] as? String ?? ""

            let timePart: String
            if let tIndex = timestamp.firstIndex(of: "T"),
               let dotIndex = timestamp.firstIndex(of: ".") ?? timestamp.firstIndex(of: "Z") {
                timePart = String(timestamp[timestamp.index(after: tIndex)..<dotIndex])
            } else {
                timePart = timestamp
            }

            print("[\(timePart)] \(direction) [\(decoder)] \(summary)")

            if let fields = msg["fields"] as? [[String: String]] {
                for field in fields {
                    print("  \(field["name"] ?? ""): \(field["value"] ?? "")")
                }
            }
        }
    }
}
