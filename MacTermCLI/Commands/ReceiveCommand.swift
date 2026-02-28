import ArgumentParser
import Foundation

struct ReceiveCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "receive",
        abstract: "Wait for data from the active serial session"
    )

    @Option(name: .long, help: "Wait for this literal pattern in received data")
    var waitFor: String?

    @Option(name: .long, help: "Wait for this regex pattern in received data")
    var waitForRegex: String?

    @Option(name: .long, help: "Timeout in seconds (default: 10)")
    var timeout: Double = 10.0

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let cmd: [String: Any]
        if let pattern = waitFor {
            cmd = ["cmd": "wait_for", "pattern": pattern, "timeout": timeout]
        } else if let pattern = waitForRegex {
            cmd = ["cmd": "wait_for_regex", "pattern": pattern, "timeout": timeout]
        } else {
            // Default: dump current buffer
            cmd = ["cmd": "get_buffer", "clear": false]
        }

        let response = try client.send(cmd)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
            if response["ok"] as? Bool != true {
                throw ExitCode(1)
            }
            return
        }

        if response["ok"] as? Bool == true {
            if let match = response["match"] as? String {
                print(match)
            } else if let buffer = response["buffer"] as? String, !buffer.isEmpty {
                print(buffer)
            }
        } else {
            let error = response["error"] as? String ?? "Unknown error"
            if error == "timeout" {
                if let buffer = response["buffer"] as? String, !buffer.isEmpty {
                    FileHandle.standardError.write(Data("Timeout. Buffer so far:\n".utf8))
                    print(buffer)
                } else {
                    FileHandle.standardError.write(Data("Timeout. No data received.\n".utf8))
                }
            } else {
                FileHandle.standardError.write(Data("Error: \(error)\n".utf8))
            }
            throw ExitCode(1)
        }
    }
}
