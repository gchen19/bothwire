import Foundation
#if os(Linux)
import Glibc
private let sysClose = Glibc.close
private let sysConnect = Glibc.connect
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
import Darwin
private let sysClose = Darwin.close
private let sysConnect = Darwin.connect
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

/// Persistent socket client that keeps the connection open and reads events via DispatchSource.
///
/// Unlike `SocketClient` (one-shot request/response), this client stays connected and
/// receives both command responses and pushed streaming events (newline-delimited JSON).
/// Events have an `"event"` key; responses have an `"ok"` key.
class StreamingSocketClient {
    /// Called when a streaming event is received (has `"event"` key).
    var onEvent: (([String: Any]) -> Void)?
    /// Called when a command response is received (has `"ok"` key).
    var onResponse: (([String: Any]) -> Void)?
    /// Called when the connection is lost.
    var onDisconnect: (() -> Void)?

    private let socketPath: String
    private var fd: Int32 = -1
    private var readSource: DispatchSourceRead?
    private var lineBuffer = Data()

    init(socketPath: String) {
        self.socketPath = socketPath
    }

    deinit {
        disconnect()
    }

    /// Connect to the Unix domain socket and start reading events.
    func connect() throws {
        fd = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard fd >= 0 else {
            throw CLIError.socketError("Failed to create socket: \(errnoMessage())")
        }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                sysConnect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connectResult == 0 else {
            sysClose(fd)
            fd = -1
            throw CLIError.connectionFailed(socketPath)
        }

        // Set non-blocking
        let flags = fcntl(fd, F_GETFL)
        fcntl(fd, F_SETFL, flags | O_NONBLOCK)

        // Start DispatchSource read loop
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        source.setEventHandler { [weak self] in
            self?.handleReadEvent()
        }
        source.setCancelHandler { [weak self] in
            if let fd = self?.fd, fd >= 0 {
                sysClose(fd)
                self?.fd = -1
            }
        }
        readSource = source
        source.resume()
    }

    /// Send a JSON command (fire-and-forget; response comes via onResponse).
    func send(_ command: [String: Any]) {
        guard fd >= 0 else { return }
        guard let jsonData = try? JSONSerialization.data(withJSONObject: command),
              let jsonStr = String(data: jsonData, encoding: .utf8) else { return }

        let line = jsonStr + "\n"
        _ = line.withCString { ptr in
            // Temporarily set blocking for send
            let flags = fcntl(fd, F_GETFL)
            fcntl(fd, F_SETFL, flags & ~O_NONBLOCK)
            let written = write(fd, ptr, line.utf8.count)
            fcntl(fd, F_SETFL, flags)
            return written
        }
    }

    /// Convenience: send a subscribe command.
    func subscribe(channels: [String]) {
        send(["cmd": "subscribe", "channels": channels])
    }

    /// Convenience: send an unsubscribe command.
    func unsubscribe() {
        send(["cmd": "unsubscribe"])
    }

    /// Disconnect and clean up.
    func disconnect() {
        readSource?.cancel()
        readSource = nil
        if fd >= 0 {
            sysClose(fd)
            fd = -1
        }
    }

    // MARK: - Private

    private func handleReadEvent() {
        var buf = [UInt8](repeating: 0, count: 65536)
        let bytesRead = read(fd, &buf, buf.count)

        if bytesRead <= 0 {
            // Connection closed or error
            disconnect()
            onDisconnect?()
            return
        }

        lineBuffer.append(contentsOf: buf[0..<bytesRead])

        // Process complete lines
        while let newlineIndex = lineBuffer.firstIndex(of: UInt8(ascii: "\n")) {
            let lineData = lineBuffer[lineBuffer.startIndex..<newlineIndex]
            lineBuffer = Data(lineBuffer[(newlineIndex + 1)...])

            guard let line = String(data: lineData, encoding: .utf8),
                  !line.isEmpty,
                  let jsonData = line.data(using: .utf8),
                  let json = try? JSONSerialization.jsonObject(with: jsonData) as? [String: Any] else {
                continue
            }

            // Route: events have "event" key, responses have "ok" key
            if json["event"] != nil {
                onEvent?(json)
            } else {
                onResponse?(json)
            }
        }
    }

    private func errnoMessage() -> String {
        String(cString: strerror(errno))
    }
}
