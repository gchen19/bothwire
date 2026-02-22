import Foundation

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
    var flowControl: String?

    // SSH settings
    var host: String?
    var port: Int?
    var username: String?

    /// Creates a SessionConfig from this profile.
    func toSessionConfig() -> SessionConfig {
        let type: ConnectionType
        switch connectionType {
        case "Serial": type = .serial
        case "SSH": type = .ssh
        default: type = .shell
        }

        var config = SessionConfig(name: name, connectionType: type)

        switch type {
        case .serial:
            config.serialPort = serialPort ?? ""
            config.baudRate = baudRate ?? 115200
            config.serialPortConfig = SerialPortConfig(
                baudRate: baudRate ?? 115200,
                dataBits: SerialPortConfig.DataBits(rawValue: dataBits ?? 8) ?? .eight,
                stopBits: SerialPortConfig.StopBits(rawValue: stopBits ?? "1") ?? .one,
                parity: SerialPortConfig.Parity(rawValue: parity ?? "None") ?? .none,
                flowControl: SerialPortConfig.FlowControl(rawValue: flowControl ?? "None") ?? .none
            )
        case .ssh:
            config.host = host ?? ""
            config.port = port ?? 22
            config.username = username ?? ""
        case .shell:
            break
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
            profile.flowControl = config.serialPortConfig.flowControl.rawValue
        case .ssh:
            profile.host = config.host
            profile.port = config.port
            profile.username = config.username
        case .shell:
            break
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
