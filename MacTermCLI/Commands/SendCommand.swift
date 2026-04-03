import ArgumentParser
import Foundation

struct SendCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "send",
        abstract: "Send data to the active serial session"
    )

    @Argument(help: "Text to send (or hex bytes if --hex). Supports escape sequences: \\r \\n \\t \\0 \\\\ \\xNN")
    var data: String

    @Flag(name: .long, help: "Interpret data as space-separated hex bytes (e.g., \"FF 01 03\")")
    var hex = false

    @Flag(name: .long, help: "Send data literally without interpreting escape sequences")
    var raw = false

    @OptionGroup var options: GlobalOptions

    func run() throws {
        let client = try options.sessionClient

        let cmd: [String: Any]
        if hex {
            cmd = ["cmd": "send_hex", "data": data]
        } else {
            let text = raw ? data : SendCommand.interpretEscapes(data)
            cmd = ["cmd": "send", "data": text]
        }

        let response = try client.send(cmd)
        try validateResponse(response)

        let fmt = options.formatter
        if fmt.jsonMode {
            fmt.printResult(response)
        } else {
            // Silent on success for pipe-friendliness
        }
    }

    /// Interpret C-style escape sequences: \r \n \t \0 \\ \xNN
    static func interpretEscapes(_ input: String) -> String {
        var result = ""
        var iter = input.makeIterator()
        while let ch = iter.next() {
            if ch == "\\" {
                guard let next = iter.next() else {
                    result.append(ch)
                    break
                }
                switch next {
                case "r": result.append("\r")
                case "n": result.append("\n")
                case "t": result.append("\t")
                case "0": result.append("\0")
                case "\\": result.append("\\")
                case "x":
                    // Read exactly 2 hex digits
                    let h1 = iter.next()
                    let h2 = iter.next()
                    if let h1, let h2, let byte = UInt8(String([h1, h2]), radix: 16) {
                        result.append(Character(UnicodeScalar(byte)))
                    } else {
                        // Invalid \x sequence — emit literally including consumed chars
                        result.append("\\")
                        result.append("x")
                        if let h1 { result.append(h1) }
                        if let h2 { result.append(h2) }
                    }
                default:
                    // Unknown escape — emit literally
                    result.append("\\")
                    result.append(next)
                }
            } else {
                result.append(ch)
            }
        }
        return result
    }
}
