import Foundation
#if canImport(Combine)
import Combine
#endif

/// A saved connection configuration that can be reused across sessions.
struct ConnectionProfile: Identifiable, Codable, Hashable {
    var id = UUID()
    var name: String
    var connectionType: String  // "Serial", "SSH", "Local Shell"
    var createdAt: Date = Date()
    var lastUsedAt: Date?

    // Serial settings
    var serialPort: String?
    var baudRate: Int?
    var dataBits: Int?
    var stopBits: String?
    var parity: String?
    var flowControl: String?  // legacy — kept for backward compat
    var flowControlCTS: Bool?
    var flowControlXON: Bool?

    // SSH settings
    var host: String?
    var port: Int?
    var username: String?
    var sshIdentityFile: String?

    // Router settings
    var routerPortA: String?
    var routerPortB: String?
    var routerBaudRateA: Int?
    var routerBaudRateB: Int?
    var routerDataBitsA: Int?
    var routerDataBitsB: Int?
    var routerStopBitsA: String?
    var routerStopBitsB: String?
    var routerParityA: String?
    var routerParityB: String?
    var routerFlowControlCTSA: Bool?
    var routerFlowControlXONA: Bool?
    var routerFlowControlCTSB: Bool?
    var routerFlowControlXONB: Bool?
    var routerAutoStart: Bool?

    // Modbus Client settings
    var modbusTransportType: String?
    var modbusSerialPort: String?
    var modbusBaudRate: Int?
    var modbusTcpHost: String?
    var modbusTcpPort: Int?
    var modbusUnitID: Int?
    var modbusTimeout: Double?
    var modbusRetries: Int?

    /// Creates a SessionConfig from this profile.
    func toSessionConfig() -> SessionConfig {
        let type: ConnectionType
        switch connectionType {
        case "Serial": type = .serial
        case "SSH": type = .ssh
        case "Router": type = .router
        case "Modbus Client": type = .modbusClient
        default: type = .shell
        }

        var config = SessionConfig(name: name, hasCustomName: true, connectionType: type)

        switch type {
        case .serial:
            config.serialPort = serialPort ?? ""
            config.baudRate = baudRate ?? 115200
            var portConfig = SerialPortConfig(
                baudRate: baudRate ?? 115200,
                dataBits: SerialPortConfig.DataBits(rawValue: dataBits ?? 8) ?? .eight,
                stopBits: SerialPortConfig.StopBits(rawValue: stopBits ?? "1") ?? .one,
                parity: SerialPortConfig.Parity(rawValue: parity ?? "None") ?? .none
            )
            // New boolean flow control fields; fall back to legacy enum
            if let cts = flowControlCTS {
                portConfig.flowControlCTS = cts
                portConfig.flowControlXON = flowControlXON ?? false
            } else if let legacy = flowControl {
                portConfig.flowControl = SerialPortConfig.FlowControl(rawValue: legacy) ?? .none
            }
            config.serialPortConfig = portConfig
        case .ssh:
            config.host = host ?? ""
            config.port = port ?? 22
            config.username = username ?? ""
            config.sshIdentityFile = sshIdentityFile
        case .shell:
            break
        case .router:
            var rc = RouterConfig()
            rc.portA = routerPortA ?? ""
            rc.portB = routerPortB ?? ""
            rc.autoStart = routerAutoStart ?? false
            var cfgA = SerialPortConfig(
                baudRate: routerBaudRateA ?? 115200,
                dataBits: SerialPortConfig.DataBits(rawValue: routerDataBitsA ?? 8) ?? .eight,
                stopBits: SerialPortConfig.StopBits(rawValue: routerStopBitsA ?? "1") ?? .one,
                parity: SerialPortConfig.Parity(rawValue: routerParityA ?? "None") ?? .none
            )
            cfgA.flowControlCTS = routerFlowControlCTSA ?? false
            cfgA.flowControlXON = routerFlowControlXONA ?? false
            rc.configA = cfgA
            var cfgB = SerialPortConfig(
                baudRate: routerBaudRateB ?? 115200,
                dataBits: SerialPortConfig.DataBits(rawValue: routerDataBitsB ?? 8) ?? .eight,
                stopBits: SerialPortConfig.StopBits(rawValue: routerStopBitsB ?? "1") ?? .one,
                parity: SerialPortConfig.Parity(rawValue: routerParityB ?? "None") ?? .none
            )
            cfgB.flowControlCTS = routerFlowControlCTSB ?? false
            cfgB.flowControlXON = routerFlowControlXONB ?? false
            rc.configB = cfgB
            config.routerConfig = rc
        case .modbusClient:
            var mc = ModbusClientConfig()
            mc.transportType = ModbusTransportType(rawValue: modbusTransportType ?? "Serial RTU") ?? .serialRTU
            mc.serialPort = modbusSerialPort ?? ""
            mc.serialConfig.baudRate = modbusBaudRate ?? 9600
            mc.tcpHost = modbusTcpHost ?? ""
            mc.tcpPort = UInt16(modbusTcpPort ?? 502)
            mc.unitID = UInt8(modbusUnitID ?? 1)
            mc.timeout = modbusTimeout ?? 1.0
            mc.retries = modbusRetries ?? 0
            config.modbusConfig = mc
        }

        return config
    }

    /// Creates a profile from a SessionConfig.
    static func from(_ config: SessionConfig) -> ConnectionProfile {
        var profile = ConnectionProfile(
            name: config.name,
            connectionType: config.connectionType.rawValue
        )

        switch config.connectionType {
        case .serial:
            profile.serialPort = config.serialPort
            profile.baudRate = config.baudRate
            profile.dataBits = config.serialPortConfig.dataBits.rawValue
            profile.stopBits = config.serialPortConfig.stopBits.rawValue
            profile.parity = config.serialPortConfig.parity.rawValue
            profile.flowControlCTS = config.serialPortConfig.flowControlCTS
            profile.flowControlXON = config.serialPortConfig.flowControlXON
        case .ssh:
            profile.host = config.host
            profile.port = config.port
            profile.username = config.username
            profile.sshIdentityFile = config.sshIdentityFile
        case .shell:
            break
        case .router:
            if let rc = config.routerConfig {
                profile.routerPortA = rc.portA
                profile.routerPortB = rc.portB
                profile.routerBaudRateA = rc.configA.baudRate
                profile.routerBaudRateB = rc.configB.baudRate
                profile.routerDataBitsA = rc.configA.dataBits.rawValue
                profile.routerDataBitsB = rc.configB.dataBits.rawValue
                profile.routerStopBitsA = rc.configA.stopBits.rawValue
                profile.routerStopBitsB = rc.configB.stopBits.rawValue
                profile.routerParityA = rc.configA.parity.rawValue
                profile.routerParityB = rc.configB.parity.rawValue
                profile.routerFlowControlCTSA = rc.configA.flowControlCTS
                profile.routerFlowControlXONA = rc.configA.flowControlXON
                profile.routerFlowControlCTSB = rc.configB.flowControlCTS
                profile.routerFlowControlXONB = rc.configB.flowControlXON
                profile.routerAutoStart = rc.autoStart
            }
        case .modbusClient:
            if let mc = config.modbusConfig {
                profile.modbusTransportType = mc.transportType.rawValue
                profile.modbusSerialPort = mc.serialPort
                profile.modbusBaudRate = mc.serialConfig.baudRate
                profile.modbusTcpHost = mc.tcpHost
                profile.modbusTcpPort = Int(mc.tcpPort)
                profile.modbusUnitID = Int(mc.unitID)
                profile.modbusTimeout = mc.timeout
                profile.modbusRetries = mc.retries
            }
        }

        return profile
    }
}

/// Persists connection profiles to disk as JSON.
class ProfileStore: ObservableObject {
    @Published var profiles: [ConnectionProfile] = []

    private let fileURL: URL

    init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let appDir = appSupport.appendingPathComponent("MacTerm", isDirectory: true)
        try? FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        self.fileURL = appDir.appendingPathComponent("profiles.json")
        load()
    }

    init(fileURL: URL) {
        self.fileURL = fileURL
        load()
    }

    func save(_ profile: ConnectionProfile) {
        if let index = profiles.firstIndex(where: { $0.id == profile.id }) {
            profiles[index] = profile
        } else {
            profiles.append(profile)
        }
        persist()
    }

    func delete(_ profile: ConnectionProfile) {
        profiles.removeAll { $0.id == profile.id }
        persist()
    }

    func markUsed(_ profile: ConnectionProfile) {
        if let index = profiles.firstIndex(where: { $0.id == profile.id }) {
            profiles[index].lastUsedAt = Date()
            persist()
        }
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            profiles = try JSONDecoder().decode([ConnectionProfile].self, from: data)
        } catch {
            print("Failed to load profiles: \(error)")
        }
    }

    private func persist() {
        do {
            let data = try JSONEncoder().encode(profiles)
            try data.write(to: fileURL, options: .atomic)
        } catch {
            print("Failed to save profiles: \(error)")
        }
    }
}
