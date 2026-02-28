import Foundation

/// A simple text-line logger for companion log files (decoder, hex, traffic).
/// Unlike `SessionLogger` (which handles raw bytes and line buffering),
/// this writes pre-formatted text lines.
class CompanionLogger {
    let fileURL: URL
    private var fileHandle: FileHandle?

    private static let timestampFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private static let timeOnlyFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()

    init(fileURL: URL) {
        self.fileURL = fileURL
    }

    deinit {
        if isActive {
            stop()
        }
    }

    /// Create file and write header line.
    func start(header: String) throws {
        let fm = FileManager.default
        if !fm.fileExists(atPath: fileURL.path) {
            fm.createFile(atPath: fileURL.path, contents: nil)
        }
        fileHandle = try FileHandle(forWritingTo: fileURL)
        fileHandle?.seekToEndOfFile()
        writeLine(header)
    }

    /// Append one line (adds trailing newline).
    func log(_ line: String) {
        writeLine(line)
    }

    /// Write footer, close file handle.
    func stop(footer: String = "") {
        if !footer.isEmpty {
            writeLine(footer)
        }
        fileHandle?.closeFile()
        fileHandle = nil
    }

    var isActive: Bool {
        fileHandle != nil
    }

    private func writeLine(_ text: String) {
        guard let fh = fileHandle,
              let data = (text + "\n").data(using: .utf8) else { return }
        fh.write(data)
    }

    // MARK: - Companion URL Helper

    /// Derives a companion file URL by inserting a suffix before the extension.
    /// Example: `/path/MySession.log` + `"decoder"` → `/path/MySession.decoder.log`
    static func companionURL(_ base: URL, suffix: String) -> URL {
        let name = base.deletingPathExtension().lastPathComponent
        let ext = base.pathExtension
        return base.deletingLastPathComponent()
            .appendingPathComponent("\(name).\(suffix).\(ext)")
    }

    // MARK: - Formatting Helpers

    /// Format a `DecodedMessage` for the decoder companion log.
    static func formatDecoderMessage(_ msg: DecodedMessage) -> String {
        let time = timeOnlyFormatter.string(from: msg.timestamp)
        var line = "[\(time)] \(msg.direction.rawValue) [\(msg.decoderName)] \(msg.summary)"
        for field in msg.fields {
            line += "\n  \(field.name): \(field.value)"
        }
        return line
    }

    /// Format a `TrafficEntry` for the traffic companion log.
    static func formatTrafficEntry(_ entry: TrafficEntry) -> String {
        let time = entry.timestampString
        let dir = entry.directionLabel
        let hex = entry.data.map { String(format: "%02X", $0) }.joined(separator: " ")
        let ascii = entry.asciiString
        return "[\(time)] \(dir)  \(hex)  \(ascii)"
    }

    // MARK: - Header/Footer Helpers

    static func makeHeader(_ kind: String) -> String {
        "--- \(kind) log started at \(timestampFormatter.string(from: Date())) ---"
    }

    static func makeFooter(_ kind: String) -> String {
        "--- \(kind) log ended at \(timestampFormatter.string(from: Date())) ---"
    }
}
