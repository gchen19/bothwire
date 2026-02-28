import ArgumentParser
import Foundation

struct ModemCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "modem",
        abstract: "Modem signal control",
        subcommands: [Status.self, DTR.self, RTS.self],
        defaultSubcommand: Status.self
    )

    // MARK: - Status

    struct Status: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Show modem signal status")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "modem_status"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            let cts = (response["cts"] as? Bool == true) ? "ON " : "OFF"
            let dsr = (response["dsr"] as? Bool == true) ? "ON " : "OFF"
            let dcd = (response["dcd"] as? Bool == true) ? "ON " : "OFF"
            let ri  = (response["ri"]  as? Bool == true) ? "ON " : "OFF"
            print("CTS: \(cts)  DSR: \(dsr)  DCD: \(dcd)  RI: \(ri)")
        }
    }

    // MARK: - DTR

    struct DTR: ParsableCommand {
        static let configuration = CommandConfiguration(
            commandName: "dtr",
            abstract: "Set DTR signal"
        )

        @Argument(help: "on or off")
        var state: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let enabled: Bool
            switch state.lowercased() {
            case "on", "1", "true", "high": enabled = true
            case "off", "0", "false", "low": enabled = false
            default:
                throw ValidationError("Invalid state '\(state)'. Use 'on' or 'off'.")
            }

            let client = try options.sessionClient
            let response = try client.send(["cmd": "set_dtr", "enabled": enabled])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("DTR \(enabled ? "ON" : "OFF")")
            }
        }
    }

    // MARK: - RTS

    struct RTS: ParsableCommand {
        static let configuration = CommandConfiguration(
            commandName: "rts",
            abstract: "Set RTS signal"
        )

        @Argument(help: "on or off")
        var state: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let enabled: Bool
            switch state.lowercased() {
            case "on", "1", "true", "high": enabled = true
            case "off", "0", "false", "low": enabled = false
            default:
                throw ValidationError("Invalid state '\(state)'. Use 'on' or 'off'.")
            }

            let client = try options.sessionClient
            let response = try client.send(["cmd": "set_rts", "enabled": enabled])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("RTS \(enabled ? "ON" : "OFF")")
            }
        }
    }
}
