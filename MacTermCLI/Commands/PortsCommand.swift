import ArgumentParser
import Foundation

struct PortsCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "ports",
        abstract: "Serial port discovery",
        subcommands: [List.self],
        defaultSubcommand: List.self
    )

    struct List: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "List available serial ports")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let response = try options.appClient.send(["cmd": "list_ports"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            guard let ports = response["ports"] as? [String] else { return }
            if ports.isEmpty {
                print("No serial ports found.")
                return
            }

            for port in ports {
                print(port)
            }
        }
    }
}
