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

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            var cmd: [String: Any] = ["cmd": "hex_dump"]
            if let last = last {
                cmd["last"] = last
            }

            let response = try client.send(cmd)
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            let entries = response["entries"] as? [[String: Any]] ?? []
            let rxBytes = response["rx_bytes"] as? Int ?? 0
            let txBytes = response["tx_bytes"] as? Int ?? 0

            if entries.isEmpty {
                print("No hex data captured yet.")
                return
            }

            for entry in entries {
                let dir = entry["direction"] as? String ?? "??"
                let hex = entry["hex"] as? String ?? ""
                let ascii = entry["ascii"] as? String ?? ""
                let offset = entry["offset"] as? Int ?? 0
                print(String(format: "%@ %08X  %@  %@", dir, offset, hex, ascii))
            }

            print("\nRX: \(rxBytes) bytes  TX: \(txBytes) bytes")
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
