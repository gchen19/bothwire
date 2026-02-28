import ArgumentParser
import Foundation

struct ConfigCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "config",
        abstract: "Serial port configuration",
        subcommands: [Get.self, Update.self],
        defaultSubcommand: Get.self
    )

    // MARK: - Get

    struct Get: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Show current serial port configuration")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            let response = try client.send(["cmd": "config_get"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            guard let config = response["config"] as? [String: Any] else {
                fmt.printError("No configuration data")
                return
            }

            let baud = config["baud_rate"] as? Int ?? 0
            let dataBits = config["data_bits"] as? Int ?? 8
            let stopBits = config["stop_bits"] as? String ?? "1"
            let parity = config["parity"] as? String ?? "None"
            let cts = config["flow_control_cts"] as? Bool ?? false
            let xon = config["flow_control_xon"] as? Bool ?? false

            let parityShort: String
            switch parity {
            case "None": parityShort = "N"
            case "Odd":  parityShort = "O"
            case "Even": parityShort = "E"
            default:     parityShort = parity
            }

            print("\(baud) \(dataBits)\(parityShort)\(stopBits)")

            // Flow control detail
            var flowParts: [String] = []
            if cts { flowParts.append("RTS/CTS") }
            if xon { flowParts.append("XON/XOFF") }
            if flowParts.isEmpty { flowParts.append("None") }
            print("Flow control: \(flowParts.joined(separator: " + "))")
        }
    }

    // MARK: - Update

    struct Update: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Update serial port configuration")

        @Option(name: .long, help: "Baud rate")
        var baud: Int?

        @Option(name: .long, help: "Data bits (5, 6, 7, 8)")
        var dataBits: Int?

        @Option(name: .long, help: "Stop bits (1, 1.5, 2)")
        var stopBits: String?

        @Option(name: .long, help: "Parity (None, Odd, Even)")
        var parity: String?

        @Flag(name: .long, help: "Enable RTS/CTS hardware flow control")
        var rtsCts = false

        @Flag(name: .long, help: "Enable XON/XOFF software flow control")
        var xonXoff = false

        @Flag(name: .long, help: "Disable all flow control")
        var noFlowControl = false

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let client = try options.sessionClient

            var cmd: [String: Any] = ["cmd": "config_update"]

            if let baud = baud {
                cmd["baud_rate"] = baud
            }
            if let dataBits = dataBits {
                cmd["data_bits"] = dataBits
            }
            if let stopBits = stopBits {
                cmd["stop_bits"] = stopBits
            }
            if let parity = parity {
                cmd["parity"] = parity
            }
            if noFlowControl {
                cmd["flow_control_cts"] = false
                cmd["flow_control_xon"] = false
            } else {
                if rtsCts {
                    cmd["flow_control_cts"] = true
                }
                if xonXoff {
                    cmd["flow_control_xon"] = true
                }
            }

            let response = try client.send(cmd)
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                print("Configuration updated.")
            }
        }
    }
}
