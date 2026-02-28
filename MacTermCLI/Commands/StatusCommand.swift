import ArgumentParser
import Foundation

struct StatusCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "status",
        abstract: "Show MacTerm app status"
    )

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let response = try options.appClient.send(["cmd": "app_status"])
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
            return
        }

        let version = response["version"] as? String ?? "unknown"
        let sessions = response["session_count"] as? Int ?? 0
        let profiles = response["profile_count"] as? Int ?? 0
        let clients = response["connected_clients"] as? Int ?? 0

        print("MacTerm v\(version)")
        print("Sessions: \(sessions)")
        print("Profiles: \(profiles)")
        print("Connected CLI clients: \(clients)")
    }
}
