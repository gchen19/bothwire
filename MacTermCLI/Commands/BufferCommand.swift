import ArgumentParser
import Foundation

struct BufferCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "buffer",
        abstract: "Dump or clear the receive buffer"
    )

    @Flag(name: .long, help: "Clear the buffer after dumping")
    var clear = false

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let response = try client.send(["cmd": "get_buffer", "clear": clear])
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
            return
        }

        if let buffer = response["buffer"] as? String, !buffer.isEmpty {
            print(buffer, terminator: "")
        }
    }
}
