import Foundation

/// Formats command output as either human-readable text or JSON.
struct OutputFormatter {
    let jsonMode: Bool

    func printResult(_ response: [String: Any]) {
        if jsonMode {
            printJSON(response)
        }
    }

    func printJSON(_ dict: [String: Any]) {
        if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.prettyPrinted, .sortedKeys]),
           let str = String(data: data, encoding: .utf8) {
            print(str)
        }
    }

    func printError(_ message: String) {
        if jsonMode {
            printJSON(["ok": false, "error": message])
        } else {
            FileHandle.standardError.write(Data("Error: \(message)\n".utf8))
        }
    }

    func printSuccess(_ message: String) {
        if jsonMode {
            printJSON(["ok": true, "message": message])
        } else {
            print(message)
        }
    }

    // MARK: - Table Formatting

    func printTable(headers: [String], rows: [[String]]) {
        guard !rows.isEmpty else { return }

        // Calculate column widths
        var widths = headers.map { $0.count }
        for row in rows {
            for (i, cell) in row.enumerated() where i < widths.count {
                widths[i] = max(widths[i], cell.count)
            }
        }

        // Print header
        let headerLine = zip(headers, widths).map { $0.padding(toLength: $1, withPad: " ", startingAt: 0) }.joined(separator: "  ")
        print(headerLine)
        print(String(repeating: "─", count: headerLine.count))

        // Print rows
        for row in rows {
            let line = zip(row, widths).map { $0.padding(toLength: $1, withPad: " ", startingAt: 0) }.joined(separator: "  ")
            print(line)
        }
    }
}

// MARK: - Response Helpers

/// Validates a server response, throwing on errors.
func validateResponse(_ response: [String: Any]) throws {
    if response["ok"] as? Bool != true {
        let error = response["error"] as? String ?? "Unknown error"
        throw CLIError.serverError(error)
    }
}
