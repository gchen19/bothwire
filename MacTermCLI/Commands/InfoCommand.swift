import ArgumentParser
import Foundation

struct InfoCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "info",
        abstract: "Show session information"
    )

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let response = try client.send(["cmd": "session_info"])
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
            return
        }

        let name = response["name"] as? String ?? "Unknown"
        let type = response["type"] as? String ?? "Unknown"
        let id = response["id"] as? String ?? "Unknown"
        let connected = response["connected"] as? Bool ?? false
        let sent = response["bytes_sent"] as? Int ?? 0
        let received = response["bytes_received"] as? Int ?? 0

        print("Session: \(name)")
        print("Type:    \(type)")
        print("ID:      \(id)")
        print("Status:  \(connected ? "Connected" : "Disconnected")")
        print("TX:      \(formatBytes(sent))")
        print("RX:      \(formatBytes(received))")
    }

    private func formatBytes(_ count: Int) -> String {
        if count < 1024 { return "\(count) bytes" }
        if count < 1024 * 1024 { return String(format: "%.1f KB", Double(count) / 1024.0) }
        return String(format: "%.1f MB", Double(count) / (1024.0 * 1024.0))
    }
}
