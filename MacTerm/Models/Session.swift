import Foundation

enum ConnectionType: String, CaseIterable, Identifiable {
    case serial = "Serial"
    case ssh = "SSH"
    case shell = "Local Shell"
    case router = "Router"
    case modbusMaster = "Modbus Master"

    var id: String { rawValue }

    var systemImage: String {
        switch self {
        case .serial: return "cable.connector"
        case .ssh: return "network"
        case .shell: return "terminal"
        case .router: return "arrow.left.arrow.right"
        case .modbusMaster: return "gauge.with.dots.needle.33percent"
        }
    }
}

struct SessionConfig: Identifiable, Hashable {
    let id = UUID()
    var name: String
    var hasCustomName: Bool = false
    var connectionType: ConnectionType

    // Serial
    var serialPort: String = ""
    var baudRate: Int = 115200
    var serialPortConfig: SerialPortConfig = SerialPortConfig()

    // SSH
    var host: String = ""
    var port: Int = 22
    var username: String = ""
    var sshIdentityFile: String?

    // Router
    var routerConfig: RouterConfig?

    // Modbus Master
    var modbusConfig: ModbusMasterConfig?

    /// Returns the executable path and arguments for process-based sessions (SSH, Shell).
    /// Serial connections use SerialConnection directly and don't need this.
    var processInfo: (executable: String, args: [String]) {
        switch connectionType {
        case .serial:
            fatalError("Serial connections use SerialConnection, not process wrapping")
        case .router:
            fatalError("Router sessions use two SerialConnections, not process wrapping")
        case .modbusMaster:
            fatalError("Modbus Master sessions use SerialConnection or TCP, not process wrapping")
        case .ssh:
            var args = ["-p", String(port)]
            if let identityFile = sshIdentityFile, !identityFile.isEmpty {
                args.append(contentsOf: ["-i", identityFile])
            }
            if !username.isEmpty {
                args.append("\(username)@\(host)")
            } else {
                args.append(host)
            }
            return ("/usr/bin/ssh", args)
        case .shell:
            let shell = ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh"
            return (shell, ["--login"])
        }
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    static func == (lhs: SessionConfig, rhs: SessionConfig) -> Bool {
        lhs.id == rhs.id
    }
}
