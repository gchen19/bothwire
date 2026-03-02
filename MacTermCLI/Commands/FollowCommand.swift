import ArgumentParser
import Foundation

struct FollowCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "follow",
        abstract: "Stream live data from a serial session (like tail -f)"
    )

    @Flag(name: .long, help: "Stream hex dump lines")
    var hex = false

    @Flag(name: .long, help: "Stream decoded protocol messages")
    var decoder = false

    @Flag(name: .long, help: "Stream raw received data")
    var rx = false

    @OptionGroup var options: GlobalOptions

    func run() throws {
        // Default to all channels if none specified
        var channels: [String] = []
        if hex { channels.append("hex") }
        if decoder { channels.append("decoder") }
        if rx { channels.append("rx") }
        if channels.isEmpty {
            channels = ["hex", "decoder", "rx"]
        }

        let socketPath = try options.sessionSocketPath()
        let client = StreamingSocketClient(socketPath: socketPath)

        let jsonMode = options.json

        client.onEvent = { event in
            guard let eventType = event["event"] as? String,
                  let data = event["data"] as? [String: Any] else { return }

            if jsonMode {
                if let jsonData = try? JSONSerialization.data(withJSONObject: event, options: [.sortedKeys]),
                   let str = String(data: jsonData, encoding: .utf8) {
                    print(str)
                }
                fflush(stdout)
                return
            }

            switch eventType {
            case "hex":
                let dir = data["direction"] as? String ?? "??"
                let offset = data["offset"] as? Int ?? 0
                let hexStr = data["hex"] as? String ?? ""
                let ascii = data["ascii"] as? String ?? ""
                print(String(format: "%@ %08X  %@  %@", dir, offset, hexStr, ascii))

            case "decoder":
                let timestamp = data["timestamp"] as? String ?? ""
                let direction = data["direction"] as? String ?? ""
                let decoderName = data["decoder"] as? String ?? ""
                let summary = data["summary"] as? String ?? ""

                let timePart: String
                if let tIndex = timestamp.firstIndex(of: "T"),
                   let dotIndex = timestamp.firstIndex(of: ".") ?? timestamp.firstIndex(of: "Z") {
                    timePart = String(timestamp[timestamp.index(after: tIndex)..<dotIndex])
                } else {
                    timePart = timestamp
                }

                print("[\(timePart)] \(direction) [\(decoderName)] \(summary)")

                if let fields = data["fields"] as? [[String: String]] {
                    for field in fields {
                        print("  \(field["name"] ?? ""): \(field["value"] ?? "")")
                    }
                }

            case "rx":
                let text = data["text"] as? String ?? ""
                if !text.isEmpty {
                    print(text, terminator: "")
                    fflush(stdout)
                }

            default:
                break
            }
        }

        client.onResponse = { response in
            // Print responses only in JSON mode
            if jsonMode {
                if let jsonData = try? JSONSerialization.data(withJSONObject: response, options: [.sortedKeys]),
                   let str = String(data: jsonData, encoding: .utf8) {
                    print(str)
                }
            }
        }

        client.onDisconnect = {
            FileHandle.standardError.write("Connection lost.\n".data(using: .utf8)!)
            _Exit(1)
        }

        // Connect
        try client.connect()

        // Subscribe
        client.subscribe(channels: channels)

        if !jsonMode {
            let desc = channels.joined(separator: ", ")
            FileHandle.standardError.write("Streaming \(desc)... Press Ctrl+C to stop.\n".data(using: .utf8)!)
        }

        // Trap SIGINT for clean disconnect
        let sigintSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
        signal(SIGINT, SIG_IGN)
        sigintSource.setEventHandler {
            client.unsubscribe()
            client.disconnect()
            if !jsonMode {
                FileHandle.standardError.write("\nDisconnected.\n".data(using: .utf8)!)
            }
            _Exit(0)
        }
        sigintSource.resume()

        dispatchMain()
    }
}
