import ArgumentParser
import Foundation

struct SendCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "send",
        abstract: "Send data to the active serial session"
    )

    @Argument(help: "Text to send (or hex bytes if --hex)")
    var data: String

    @Flag(name: .long, help: "Interpret data as space-separated hex bytes (e.g., \"FF 01 03\")")
    var hex = false

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let cmd: [String: Any]
        if hex {
            cmd = ["cmd": "send_hex", "data": data]
        } else {
            cmd = ["cmd": "send", "data": data]
        }

        let response = try client.send(cmd)
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
        } else {
            // Silent on success for pipe-friendliness
        }
    }
}
