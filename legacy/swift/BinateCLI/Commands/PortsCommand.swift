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

            // Local scan: list serial port devices directly
            let fm = FileManager.default
            let devContents = (try? fm.contentsOfDirectory(atPath: "/dev")) ?? []
            #if os(Linux)
            let prefixes = ["ttyUSB", "ttyACM", "ttyAMA", "rfcomm"]
            var ports = devContents.filter { name in
                prefixes.contains(where: { name.hasPrefix($0) })
            }.map { "/dev/\($0)" }
            // Include ttyS* only if they have real hardware (type > 0 in sysfs)
            let ttySPorts = devContents.filter { $0.hasPrefix("ttyS") }.filter { name in
                let typePath = "/sys/class/tty/\(name)/type"
                guard let typeStr = try? String(contentsOfFile: typePath, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines),
                      let typeVal = Int(typeStr) else { return false }
                return typeVal > 0
            }.map { "/dev/\($0)" }
            ports.append(contentsOf: ttySPorts)
            ports.sort()
            #else
            let ports = devContents.filter {
                $0.hasPrefix("cu.") && !$0.hasPrefix("cu.Bluetooth") && !$0.hasPrefix("cu.wlan")
            }.map { "/dev/\($0)" }.sorted()
            #endif

            if fmt.jsonMode {
                #if os(Linux)
                let portDetails: [[String: Any]] = ports.map { path in
                    var entry: [String: Any] = ["path": path]
                    let info = Self.linuxPortInfo(path)
                    if let desc = info["description"] { entry["description"] = desc }
                    if let vendor = info["manufacturer"] { entry["manufacturer"] = vendor }
                    if let vid = info["vendor_id"] { entry["vendor_id"] = vid }
                    if let pid = info["product_id"] { entry["product_id"] = pid }
                    if let driver = info["driver"] { entry["driver"] = driver }
                    return entry
                }
                fmt.printJSON(["ok": true, "ports": portDetails])
                #else
                fmt.printJSON(["ok": true, "ports": ports])
                #endif
                return
            }

            if ports.isEmpty {
                print("No serial ports found.")
                return
            }

            for port in ports {
                #if os(Linux)
                let info = Self.linuxPortInfo(port)
                if let desc = info["description"] {
                    print("\(port)  \(desc)")
                } else {
                    print(port)
                }
                #else
                print(port)
                #endif
            }
        }

        #if os(Linux)
        /// Reads USB device info from sysfs for a Linux serial port.
        static func linuxPortInfo(_ portPath: String) -> [String: String] {
            var info: [String: String] = [:]
            let portName = (portPath as NSString).lastPathComponent

            // Read driver name from sysfs symlink
            let driverLink = "/sys/class/tty/\(portName)/device/driver"
            if let resolved = try? FileManager.default.destinationOfSymbolicLink(atPath: driverLink) {
                info["driver"] = (resolved as NSString).lastPathComponent
            }

            // Walk up to USB device parent for manufacturer/product info
            // sysfs layout: /sys/class/tty/ttyUSB0/device/../../{manufacturer,product,idVendor,idProduct}
            let usbParent = "/sys/class/tty/\(portName)/device/../.."
            let manufacturer = (try? String(contentsOfFile: "\(usbParent)/manufacturer", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
            let product = (try? String(contentsOfFile: "\(usbParent)/product", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
            let idVendor = (try? String(contentsOfFile: "\(usbParent)/idVendor", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
            let idProduct = (try? String(contentsOfFile: "\(usbParent)/idProduct", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)

            if let m = manufacturer { info["manufacturer"] = m }
            if let p = product { info["product"] = p }
            if let v = idVendor { info["vendor_id"] = v }
            if let p = idProduct { info["product_id"] = p }

            // Build a human-readable description
            if let p = product, let m = manufacturer {
                info["description"] = "\(m) \(p)"
            } else if let p = product {
                info["description"] = p
            } else if let d = info["driver"] {
                info["description"] = d
            }

            return info
        }
        #endif
    }
}

