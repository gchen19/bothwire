import Foundation

/// Logs terminal session data to a file.
///
/// Supports two modes:
/// - `.raw`: Writes bytes exactly as received (for replay/analysis)
/// - `.timestamped`: Prepends ISO-8601 timestamps to each line
enum LogFormat: String, CaseIterable, Identifiable {
    case raw = "Raw"
    case timestamped = "Timestamped"
    var id: String { rawValue }
}

class SessionLogger {
    let fileURL: URL
    let format: LogFormat
    private var fileHandle: FileHandle?
    private var lineBuffer = Data()
    /// Maximum line buffer size before forcing a flush in timestamped mode.
    /// Prevents unbounded memory growth when logging binary data or very long lines.
    static let maxLineBufferSize = 16_384  // 16 KB
    private let dateFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    private let ioQueue = DispatchQueue(label: "SessionLogger.io")

    init(fileURL: URL, format: LogFormat = .raw) {
        self.fileURL = fileURL
        self.format = format
    }

    deinit {
        stop()
    }

    /// Starts logging. Creates the file if it doesn't exist.
    func start() throws {
        let fm = FileManager.default
        if !fm.fileExists(atPath: fileURL.path) {
            fm.createFile(atPath: fileURL.path, contents: nil)
        }
        fileHandle = try FileHandle(forWritingTo: fileURL)
        fileHandle?.seekToEndOfFile()

        if format == .timestamped {
            let header = "--- Session log started at \(dateFormatter.string(from: Date())) ---\n"
            if let data = header.data(using: .utf8) {
                fileHandle?.write(data)
            }
        }
    }

    /// Writes received data to the log.
    func log(_ data: Data) {
        guard fileHandle != nil else { return }
        ioQueue.async { [weak self] in
            self?.writeLog(data)
        }
    }

    /// Stops logging and closes the file.
    func stop() {
        ioQueue.sync { [self] in
            if format == .timestamped, let fh = fileHandle {
                // Flush remaining buffer
                if !lineBuffer.isEmpty {
                    let timestamp = dateFormatter.string(from: Date())
                    if let prefix = "[\(timestamp)] ".data(using: .utf8) {
                        fh.write(prefix)
                    }
                    fh.write(lineBuffer)
                    fh.write(Data([0x0A]))
                    lineBuffer.removeAll()
                }
                let footer = "--- Session log ended at \(dateFormatter.string(from: Date())) ---\n"
                if let data = footer.data(using: .utf8) {
                    fh.write(data)
                }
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

    // MARK: - Private

    private func writeLog(_ data: Data) {
        guard let fh = fileHandle else { return }

        switch format {
        case .raw:
            fh.write(data)
        case .timestamped:
            lineBuffer.append(data)
            while let newlineIndex = lineBuffer.firstIndex(of: 0x0A) {
                let lineData = lineBuffer[lineBuffer.startIndex...newlineIndex]
                let timestamp = dateFormatter.string(from: Date())
                if let prefix = "[\(timestamp)] ".data(using: .utf8) {
                    fh.write(prefix)
                }
                fh.write(lineData)
                lineBuffer.removeSubrange(lineBuffer.startIndex...newlineIndex)
            }
            if lineBuffer.count >= Self.maxLineBufferSize {
                let timestamp = dateFormatter.string(from: Date())
                if let prefix = "[\(timestamp)] ".data(using: .utf8) {
                    fh.write(prefix)
                }
                fh.write(lineBuffer)
                fh.write(Data([0x0A]))
                lineBuffer.removeAll()
            }
        }
    }
}
