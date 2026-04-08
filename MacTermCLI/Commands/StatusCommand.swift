import ArgumentParser
import Foundation

struct StatusCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "status",
        abstract: "Show MacTerm app status"
    )

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let fmt = options.formatter

        // Try app server first
        if options.appClient.isAvailable {
            do {
                let response = try options.appClient.send(["cmd": "app_status"])
                try validateResponse(response)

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
                return
            } catch {
                // Fall through to headless status
            }
        }

        // Headless status
        let sockets = GlobalOptions.discoverSessionSockets()

        if fmt.jsonMode {
            fmt.printJSON(["ok": true, "mode": "headless", "session_count": sockets.count])
        } else {
            print("MacTerm app: not running")
            print("Headless sessions: \(sockets.count)")
        }
    }
}
