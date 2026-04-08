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
            let fmt = options.formatter

            // Try app server first; fall back to local scan
            if options.appClient.isAvailable {
                do {
                    let response = try options.appClient.send(["cmd": "list_ports"])
                    try validateResponse(response)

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
                    return
                } catch {
                    // App socket not responding — fall through to local scan
                }
            }

            // Local scan: list /dev/cu.* devices directly
            let fm = FileManager.default
            let ports = (try? fm.contentsOfDirectory(atPath: "/dev"))?.filter {
                $0.hasPrefix("cu.") && !$0.hasPrefix("cu.Bluetooth") && !$0.hasPrefix("cu.wlan")
            }.map { "/dev/\($0)" }.sorted() ?? []

            if fmt.jsonMode {
                fmt.printJSON(["ok": true, "ports": ports])
                return
            }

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
