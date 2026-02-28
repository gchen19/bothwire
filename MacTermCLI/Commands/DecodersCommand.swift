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
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            let messages = response["messages"] as? [[String: Any]] ?? []
            let total = response["total"] as? Int ?? 0

            if messages.isEmpty {
                print("No decoded messages. (\(total) total)")
                return
            }

            for msg in messages {
                let timestamp = msg["timestamp"] as? String ?? ""
                let direction = msg["direction"] as? String ?? ""
                let decoder = msg["decoder"] as? String ?? ""
                let summary = msg["summary"] as? String ?? ""

                // Extract just time portion from ISO timestamp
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
                        let name = field["name"] ?? ""
                        let value = field["value"] ?? ""
                        print("  \(name): \(value)")
                    }
                }
            }

            if messages.count < total {
                print("\nShowing \(messages.count) of \(total) messages.")
            }
        }
    }
}
