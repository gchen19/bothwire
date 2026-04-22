import ArgumentParser
import Foundation

struct LogCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "log",
        abstract: "Session logging control",
        subcommands: [Start.self, Stop.self]
    )

    // MARK: - Start

    struct Start: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Start logging session data to a file")

        @Argument(help: "File path to write the log to")
        var path: String

        @Flag(name: .long, help: "Use timestamped format (default: raw)")
        var timestamped = false

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            // Resolve to absolute path
            let resolvedPath: String
            if path.hasPrefix("/") {
                resolvedPath = path
            } else {
                resolvedPath = FileManager.default.currentDirectoryPath + "/" + path
            }

            var cmd: [String: Any] = ["cmd": "log_start", "path": resolvedPath]
            if timestamped {
                cmd["timestamped"] = true
            }

            let response = try client.send(cmd)
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Logging started: \(resolvedPath)")
            }
        }
    }

    // MARK: - Stop

    struct Stop: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Stop logging")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "log_stop"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Logging stopped.")
            }
        }
    }
}
