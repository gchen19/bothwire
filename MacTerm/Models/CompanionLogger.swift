import Foundation

/// A simple text-line logger for companion log files (decoder, hex, traffic).
/// Unlike `SessionLogger` (which handles raw bytes and line buffering),
/// this writes pre-formatted text lines.
class CompanionLogger {
    let fileURL: URL
    private var fileHandle: FileHandle?
    private let ioQueue = DispatchQueue(label: "CompanionLogger.io")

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
        writeLineSync(header)
    }

    /// Append one line (adds trailing newline).
    func log(_ line: String) {
        guard fileHandle != nil,
              let data = (line + "\n").data(using: .utf8) else { return }
        ioQueue.async { [weak self] in
            self?.fileHandle?.write(data)
        }
    }

    /// Append raw text without trailing newline (for incremental/chunk-based logging).
    func logRaw(_ text: String) {
        guard fileHandle != nil,
              let data = text.data(using: .utf8) else { return }
        ioQueue.async { [weak self] in
            self?.fileHandle?.write(data)
        }
    }

    /// Write footer, close file handle.
    func stop(footer: String = "") {
        ioQueue.sync { [self] in
            if !footer.isEmpty {
                writeLineSync(footer)
            }
            fileHandle?.closeFile()
            fileHandle = nil
        }
    }

    var isActive: Bool {
        fileHandle != nil
    }

    /// Ensures all pending writes have completed. For testing only.
    func _flushForTesting() {
        ioQueue.sync {}
    }

    private func writeLineSync(_ text: String) {
        guard let fh = fileHandle,
              let data = (text + "\n").data(using: .utf8) else { return }
        fh.write(data)
    }

    // MARK: - Companion URL Helper

    /// Derives a companion file URL by inserting a suffix before the extension.
    /// Example: `/path/MySession.log` + `"decoder"` → `/path/MySession.decoder.log`
    /// Pass `ext:` to override the file extension (e.g. `ext: "html"` → `.decoder.html`).
    static func companionURL(_ base: URL, suffix: String, ext: String? = nil) -> URL {
        let name = base.deletingPathExtension().lastPathComponent
        let fileExt = ext ?? base.pathExtension
        return base.deletingLastPathComponent()
            .appendingPathComponent("\(name).\(suffix).\(fileExt)")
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

    /// Format a `ScriptServer.LogMessage` for the script companion log.
    static func formatScriptLogMessage(_ msg: ScriptServer.LogMessage) -> String {
        let time = timeOnlyFormatter.string(from: msg.timestamp)
        let prefix = scriptLevelPrefix(msg.level)
        return "[\(time)] [\(prefix)] \(msg.text)"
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

    // MARK: - HTML Formatting

    /// Shared `@media print` CSS block for all HTML exports.
    /// Overrides dark terminal colors with paper-safe variants.
    static func printMediaCSS() -> String {
        """
        @media print {
        body { background: #fff; color: #222; }
        pre { font-size: 10px; }
        .tx { color: #cc6600; }
        .rx { color: #0077aa; }
        .dec-tx { color: #0055aa; }
        .dec-rx { color: #cc6600; }
        .atob { color: #0055aa; }
        .btoa { color: #008800; }
        .offset { color: #666; }
        .ascii { color: #008800; }
        .byte-print { color: #0077aa; }
        .byte-ctrl { color: #cc0000; }
        .byte-high { color: #886600; }
        .c-red { color: #cc0000; }
        .c-green { color: #008800; }
        .c-yellow { color: #886600; }
        .c-cyan { color: #0077aa; }
        .c-magenta { color: #880088; }
        .c-white { color: #222; }
        .c-gray { color: #666; }
        .field { color: #666; }
        .meta { color: #6633aa; }
        .header { color: #666; }
        .s-info { color: #0055aa; }
        .s-warning { color: #886600; }
        .s-error { color: #cc0000; }
        .s-pass { color: #008800; }
        .s-fail { color: #cc0000; }
        .s-stdout { color: #666; }
        .s-stderr { color: #cc6600; }
        .ansi-fg0 { color: #000; }
        .ansi-fg1 { color: #aa0000; }
        .ansi-fg2 { color: #007700; }
        .ansi-fg3 { color: #886600; }
        .ansi-fg4 { color: #0000aa; }
        .ansi-fg5 { color: #880088; }
        .ansi-fg6 { color: #007777; }
        .ansi-fg7 { color: #444; }
        .ansi-fg8 { color: #555; }
        .ansi-fg9 { color: #cc0000; }
        .ansi-fg10 { color: #008800; }
        .ansi-fg11 { color: #886600; }
        .ansi-fg12 { color: #0000cc; }
        .ansi-fg13 { color: #880088; }
        .ansi-fg14 { color: #007777; }
        .ansi-fg15 { color: #222; }
        }
        """
    }

    /// HTML document header with embedded CSS for dark terminal styling.
    /// Colors are sourced from `LogPalette` so both SwiftUI views and HTML stay in sync.
    static func htmlHeader(_ title: String) -> String {
        """
        <!DOCTYPE html>
        <html>
        <head>
        <meta charset="utf-8">
        <title>\(escapeHTML(title)) Log</title>
        <style>
        body { background: #1e1e1e; color: #d4d4d4; margin: 16px; }
        pre { font-family: 'SF Mono', Menlo, monospace; font-size: 12px; line-height: 1.4; }
        .tx { color: \(LogPalette.hexTX.hex); }
        .rx { color: \(LogPalette.hexRX.hex); }
        .dec-tx { color: \(LogPalette.decoderTX.hex); }
        .dec-rx { color: \(LogPalette.decoderRX.hex); }
        .atob { color: \(LogPalette.trafficAtoB.hex); }
        .btoa { color: \(LogPalette.trafficBtoA.hex); }
        .offset { color: \(LogPalette.offset.hex); }
        .ascii { color: \(LogPalette.ascii.hex); }
        .byte-print { color: \(LogPalette.bytePrint.hex); }
        .byte-ctrl { color: \(LogPalette.byteCtrl.hex); }
        .byte-high { color: \(LogPalette.byteHigh.hex); }
        .c-red { color: \(LogPalette.highlightRed.hex); }
        .c-green { color: \(LogPalette.highlightGreen.hex); }
        .c-yellow { color: \(LogPalette.highlightYellow.hex); }
        .c-cyan { color: \(LogPalette.highlightCyan.hex); }
        .c-magenta { color: \(LogPalette.highlightMagenta.hex); }
        .c-white { color: \(LogPalette.highlightWhite.hex); }
        .c-gray { color: \(LogPalette.highlightGray.hex); }
        .field { color: \(LogPalette.field.hex); }
        .meta { color: \(LogPalette.meta.hex); }
        .s-info { color: \(LogPalette.scriptInfo.hex); }
        .s-warning { color: \(LogPalette.scriptWarning.hex); }
        .s-error { color: \(LogPalette.scriptError.hex); }
        .s-pass { color: \(LogPalette.scriptPass.hex); }
        .s-fail { color: \(LogPalette.scriptFail.hex); }
        .s-stdout { color: \(LogPalette.scriptStdout.hex); }
        .s-stderr { color: \(LogPalette.scriptStderr.hex); }
        .header { color: \(LogPalette.offset.hex); font-style: italic; }
        \(printMediaCSS())
        </style>
        </head>
        <body>
        <pre>
        <span class="header">\(escapeHTML(makeHeader(title)))</span>
        """
    }

    /// HTML document footer.
    static func htmlFooter(_ kind: String) -> String {
        """
        <span class="header">\(escapeHTML(makeFooter(kind)))</span>
        </pre>
        </body>
        </html>
        """
    }

    /// Format a `DecodedMessage` as an HTML line with colored spans.
    static func formatDecoderMessageHTML(_ msg: DecodedMessage) -> String {
        let time = timeOnlyFormatter.string(from: msg.timestamp)
        let dirClass = msg.direction == .tx ? "dec-tx" : "dec-rx"
        let colorClass = cssClass(for: msg.color)

        var html = "<span class=\"\(dirClass)\">\(msg.direction.rawValue)</span>"
        html += " <span class=\"meta\">[\(escapeHTML(time))]</span>"
        html += " <span class=\"meta\">[\(escapeHTML(msg.decoderName))]</span>"
        html += " \(escapeHTML(msg.summary))"

        for field in msg.fields {
            let fieldColorClass = field.color.map { cssClass(for: $0) } ?? "field"
            html += "\n  <span class=\"\(fieldColorClass)\">\(escapeHTML(field.name)): \(escapeHTML(field.value))</span>"
        }
        return html
    }

    /// Format a `HexLine` as an HTML line with per-byte coloring.
    static func formatHexLineHTML(_ line: HexLine) -> String {
        let dirClass = line.direction == .tx ? "tx" : "rx"
        let dir = line.direction == .tx ? "TX" : "RX"

        var html = "<span class=\"\(dirClass)\">\(dir)</span>"
        html += " <span class=\"offset\">\(line.offsetString)</span>  "

        // Hex bytes with per-byte coloring
        for i in 0..<16 {
            if i == 8 { html += " " }
            if i < line.bytes.count {
                let byte = line.bytes[i]
                let byteClass = htmlByteClass(byte)
                html += "<span class=\"\(byteClass)\">\(String(format: "%02X", byte))</span> "
            } else {
                html += "   "
            }
        }

        // ASCII
        html += " <span class=\"ascii\">"
        html += "|"
        for byte in line.bytes {
            html += (0x20...0x7E).contains(byte) ? escapeHTML(String(UnicodeScalar(byte))) : "."
        }
        html += String(repeating: " ", count: max(0, 16 - line.bytes.count))
        html += "|</span>"
        return html
    }

    /// Format a `TrafficEntry` as an HTML line with direction and byte coloring.
    static func formatTrafficEntryHTML(_ entry: TrafficEntry) -> String {
        let dirClass = entry.direction == .aToB ? "atob" : "btoa"

        var html = "<span class=\"\(dirClass)\">[\(escapeHTML(entry.timestampString))] \(escapeHTML(entry.directionLabel))</span>  "

        // Hex bytes with per-byte coloring
        for byte in entry.data {
            let byteClass = htmlByteClass(byte)
            html += "<span class=\"\(byteClass)\">\(String(format: "%02X", byte))</span> "
        }

        // ASCII
        html += " <span class=\"ascii\">\(escapeHTML(entry.asciiString))</span>"
        return html
    }

    /// Format a `ScriptServer.LogMessage` as an HTML line with colored spans.
    static func formatScriptLogMessageHTML(_ msg: ScriptServer.LogMessage) -> String {
        let time = timeOnlyFormatter.string(from: msg.timestamp)
        let prefix = scriptLevelPrefix(msg.level)
        let cls = scriptCSSClass(msg.level)
        return "<span class=\"\(cls)\">[\(escapeHTML(time))] [\(prefix)]</span> \(escapeHTML(msg.text))"
    }

    /// HTML document header for script logs, adds script-specific CSS classes.
    static func scriptHtmlHeader(_ title: String) -> String {
        """
        <!DOCTYPE html>
        <html>
        <head>
        <meta charset="utf-8">
        <title>\(escapeHTML(title)) Script Log</title>
        <style>
        body { background: #1e1e1e; color: #d4d4d4; margin: 16px; }
        pre { font-family: 'SF Mono', Menlo, monospace; font-size: 12px; line-height: 1.4; }
        .s-info { color: \(LogPalette.scriptInfo.hex); }
        .s-warning { color: \(LogPalette.scriptWarning.hex); }
        .s-error { color: \(LogPalette.scriptError.hex); }
        .s-pass { color: \(LogPalette.scriptPass.hex); }
        .s-fail { color: \(LogPalette.scriptFail.hex); }
        .s-stdout { color: \(LogPalette.scriptStdout.hex); }
        .s-stderr { color: \(LogPalette.scriptStderr.hex); }
        .header { color: \(LogPalette.offset.hex); font-style: italic; }
        \(printMediaCSS())
        </style>
        </head>
        <body>
        <pre>
        <span class="header">\(escapeHTML(makeHeader(title)))</span>
        """
    }

    /// HTML document header for session logs with ANSI color classes.
    static func sessionHtmlHeader(_ title: String) -> String {
        """
        <!DOCTYPE html>
        <html>
        <head>
        <meta charset="utf-8">
        <title>\(escapeHTML(title)) Session Log</title>
        <style>
        body { background: #1e1e1e; color: #d4d4d4; margin: 16px; }
        pre { font-family: 'SF Mono', Menlo, monospace; font-size: 12px; line-height: 1.4; white-space: pre-wrap; word-wrap: break-word; }
        .ansi-fg0 { color: #000; }
        .ansi-fg1 { color: #aa0000; }
        .ansi-fg2 { color: #00aa00; }
        .ansi-fg3 { color: #aa5500; }
        .ansi-fg4 { color: #0000aa; }
        .ansi-fg5 { color: #aa00aa; }
        .ansi-fg6 { color: #00aaaa; }
        .ansi-fg7 { color: #aaaaaa; }
        .ansi-fg8 { color: #555555; }
        .ansi-fg9 { color: #ff5555; }
        .ansi-fg10 { color: #55ff55; }
        .ansi-fg11 { color: #ffff55; }
        .ansi-fg12 { color: #5555ff; }
        .ansi-fg13 { color: #ff55ff; }
        .ansi-fg14 { color: #55ffff; }
        .ansi-fg15 { color: #ffffff; }
        .ansi-bg0 { background: #000; }
        .ansi-bg1 { background: #aa0000; }
        .ansi-bg2 { background: #00aa00; }
        .ansi-bg3 { background: #aa5500; }
        .ansi-bg4 { background: #0000aa; }
        .ansi-bg5 { background: #aa00aa; }
        .ansi-bg6 { background: #00aaaa; }
        .ansi-bg7 { background: #aaaaaa; }
        .ansi-bg8 { background: #555555; }
        .ansi-bg9 { background: #ff5555; }
        .ansi-bg10 { background: #55ff55; }
        .ansi-bg11 { background: #ffff55; }
        .ansi-bg12 { background: #5555ff; }
        .ansi-bg13 { background: #ff55ff; }
        .ansi-bg14 { background: #55ffff; }
        .ansi-bg15 { background: #ffffff; }
        .header { color: #888888; font-style: italic; }
        \(printMediaCSS())
        </style>
        </head>
        <body>
        <pre>
        <span class="header">\(escapeHTML(makeHeader(title)))</span>
        """
    }

    /// Map `ANSIHighlight` to a CSS class name.
    static func cssClass(for highlight: ANSIHighlight) -> String {
        switch highlight {
        case .red:     return "c-red"
        case .green:   return "c-green"
        case .yellow:  return "c-yellow"
        case .cyan:    return "c-cyan"
        case .magenta: return "c-magenta"
        case .white:   return "c-white"
        case .gray:    return "c-gray"
        }
    }

    /// CSS class for a byte value based on its type (printable/control/high).
    private static func htmlByteClass(_ byte: UInt8) -> String {
        if (0x20...0x7E).contains(byte) {
            return "byte-print"
        } else if byte < 0x20 || byte == 0x7F {
            return "byte-ctrl"
        } else {
            return "byte-high"
        }
    }

    /// Map a script log level to a plain text prefix string.
    static func scriptLevelPrefix(_ level: ScriptServer.LogLevel) -> String {
        switch level {
        case .info:    return "INFO"
        case .warning: return "WARN"
        case .error:   return "ERROR"
        case .pass:    return "PASS"
        case .fail:    return "FAIL"
        case .stdout:  return "OUT"
        case .stderr:  return "ERR"
        }
    }

    /// Map a script log level to a CSS class name.
    static func scriptCSSClass(_ level: ScriptServer.LogLevel) -> String {
        switch level {
        case .info:    return "s-info"
        case .warning: return "s-warning"
        case .error:   return "s-error"
        case .pass:    return "s-pass"
        case .fail:    return "s-fail"
        case .stdout:  return "s-stdout"
        case .stderr:  return "s-stderr"
        }
    }

    /// Escape HTML special characters.
    static func escapeHTML(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
            .replacingOccurrences(of: "\"", with: "&quot;")
    }
}
