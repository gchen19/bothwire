import ArgumentParser
import Foundation

struct CLISettingsCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "settings",
        abstract: "Manage CLI configuration",
        subcommands: [Show.self, Set.self, Reset.self, Path.self],
        defaultSubcommand: Show.self
    )

    // MARK: - Show

    struct Show: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Print current CLI configuration"
        )

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let url = CLIConfig.defaultFileURL
            let config = CLIConfig.load(from: url)
            let formatter = options.formatter

            if formatter.jsonMode {
                var dict: [String: Any] = [:]
                if let v = config.defaultSession { dict["default_session"] = v }
                if let v = config.outputFormat { dict["output_format"] = v }
                if let v = config.appSocket { dict["app_socket"] = v }
                if let v = config.defaultBaud { dict["default_baud"] = v }
                formatter.printJSON(dict)
            } else {
                if !FileManager.default.fileExists(atPath: url.path) {
                    print("No config file. Using defaults.")
                    print("Run 'macterm settings set <key> <value>' to configure.")
                    return
                }
                print("Config: \(url.path)")
                if let v = config.defaultSession { print("  default_session: \(v)") }
                if let v = config.outputFormat { print("  output_format:   \(v)") }
                if let v = config.appSocket { print("  app_socket:      \(v)") }
                if let v = config.defaultBaud { print("  default_baud:    \(v)") }
                if config.defaultSession == nil && config.outputFormat == nil
                    && config.appSocket == nil && config.defaultBaud == nil {
                    print("  (all defaults)")
                }
            }
        }
    }

    // MARK: - Set

    struct Set: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Set a CLI configuration value"
        )

        @Argument(help: "Config key: default_session, output_format, app_socket, default_baud")
        var key: String

        @Argument(help: "Value to set")
        var value: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let url = CLIConfig.defaultFileURL
            var config = CLIConfig.load(from: url)

            switch key {
            case "default_session":
                config.defaultSession = value
            case "output_format":
                guard value == "text" || value == "json" else {
                    throw ValidationError("output_format must be 'text' or 'json'")
                }
                config.outputFormat = value
            case "app_socket":
                config.appSocket = value
            case "default_baud":
                guard let baud = Int(value), baud > 0 else {
                    throw ValidationError("default_baud must be a positive integer")
                }
                config.defaultBaud = baud
            default:
                throw ValidationError("Unknown key '\(key)'. Valid keys: default_session, output_format, app_socket, default_baud")
            }

            try config.save(to: url)
            let formatter = options.formatter
            formatter.printSuccess("Set \(key) = \(value)")
        }
    }

    // MARK: - Reset

    struct Reset: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Delete CLI config file (restore defaults)"
        )

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let url = CLIConfig.defaultFileURL
            let formatter = options.formatter

            if FileManager.default.fileExists(atPath: url.path) {
                try FileManager.default.removeItem(at: url)
                formatter.printSuccess("Config removed. Using defaults.")
            } else {
                formatter.printSuccess("No config file to remove.")
            }
        }
    }

    // MARK: - Path

    struct Path: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Print config file path"
        )

        func run() throws {
            print(CLIConfig.defaultFileURL.path)
        }
    }
}
