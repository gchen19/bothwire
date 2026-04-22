import ArgumentParser
import Foundation

struct ProfilesCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "profiles",
        abstract: "Manage connection profiles",
        subcommands: [List.self, Connect.self],
        defaultSubcommand: List.self
    )

    // MARK: - List

    struct List: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "List saved profiles")

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let response = try options.appClient.send(["cmd": "list_profiles"])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
                return
            }

            guard let profiles = response["profiles"] as? [[String: Any]] else { return }
            if profiles.isEmpty {
                print("No saved profiles.")
                return
            }

            var rows: [[String]] = []
            for p in profiles {
                let id = String((p["id"] as? String ?? "").prefix(8))
                let name = p["name"] as? String ?? ""
                let type = p["type"] as? String ?? ""
                let lastUsed = p["last_used"] as? String ?? "never"
                rows.append([id, type, name, lastUsed])
            }
            fmt.printTable(headers: ["ID", "TYPE", "NAME", "LAST USED"], rows: rows)
        }
    }

    // MARK: - Connect

    struct Connect: ParsableCommand {
        static let configuration = CommandConfiguration(abstract: "Connect using a saved profile")

        @Argument(help: "Profile name")
        var name: String

        @OptionGroup var options: GlobalOptions

        func run() throws {
            let response = try options.appClient.send([
                "cmd": "connect_profile",
                "name": name,
            ])
            try validateResponse(response)

            let fmt = options.formatter
            if fmt.jsonMode {
                fmt.printResult(response)
            } else {
                let id = response["session_id"] as? String ?? ""
                print("Connected: \(String(id.prefix(8)))")
                if let sp = response["socket_path"] as? String {
                    print("Socket: \(sp)")
                }
            }
        }
    }
}
