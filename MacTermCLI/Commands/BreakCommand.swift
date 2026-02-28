import ArgumentParser
import Foundation

struct BreakCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "break",
        abstract: "Send a break signal"
    )

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let response = try client.send(["cmd": "send_break"])
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
        } else {
            print("Break sent.")
        }
    }
}
