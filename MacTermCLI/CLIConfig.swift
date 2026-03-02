import Foundation

/// Persistent CLI configuration stored at `~/.config/macterm/cli.json`.
struct CLIConfig: Codable, Equatable {
    var defaultSession: String?
    var outputFormat: String?
    var appSocket: String?
    var defaultBaud: Int?

    // MARK: - Default paths

    static var defaultDirectoryURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config/macterm", isDirectory: true)
    }

    static var defaultFileURL: URL {
        defaultDirectoryURL.appendingPathComponent("cli.json")
    }

    // MARK: - Load

    static func load() -> CLIConfig {
        load(from: defaultFileURL)
    }

    static func load(from url: URL) -> CLIConfig {
        guard let data = try? Data(contentsOf: url),
              let config = try? JSONDecoder().decode(CLIConfig.self, from: data) else {
            return CLIConfig()
        }
        return config
    }

    // MARK: - Save

    func save() throws {
        try save(to: Self.defaultFileURL)
    }

    func save(to url: URL) throws {
        let dir = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(self)
        try data.write(to: url)
    }

    // MARK: - Coding Keys

    enum CodingKeys: String, CodingKey {
        case defaultSession = "default_session"
        case outputFormat = "output_format"
        case appSocket = "app_socket"
        case defaultBaud = "default_baud"
    }
}
