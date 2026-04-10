import Foundation
#if os(Linux)
import Glibc
private let sysConnect = Glibc.connect
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
import Darwin
private let sysConnect = Darwin.connect
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

/// Connects to a MacTerm Unix domain socket, sends JSON commands, and reads responses.
struct SocketClient {
    let socketPath: String

    /// Sends a JSON command and returns the parsed response dictionary.
    func send(_ command: [String: Any]) throws -> [String: Any] {
        let fd = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        guard fd >= 0 else {
            throw CLIError.socketError("Failed to create socket: \(errnoMessage())")
        }
        defer { close(fd) }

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
            throw CLIError.connectionFailed(socketPath)
        }

        // Encode and send
        guard let jsonData = try? JSONSerialization.data(withJSONObject: command),
              let jsonStr = String(data: jsonData, encoding: .utf8) else {
            throw CLIError.socketError("Failed to encode command")
        }

        let line = jsonStr + "\n"
        let written = line.withCString { ptr in
            write(fd, ptr, line.utf8.count)
        }
        guard written > 0 else {
            throw CLIError.socketError("Failed to write to socket")
        }

        // Read response with timeout
        var tv = timeval(tv_sec: 30, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var buf = [UInt8](repeating: 0, count: 262144)
        let bytesRead = read(fd, &buf, buf.count)
        guard bytesRead > 0 else {
            throw CLIError.socketError("No response from server")
        }

        let responseStr = String(bytes: buf[0..<bytesRead], encoding: .utf8) ?? ""
        let trimmed = responseStr.trimmingCharacters(in: .whitespacesAndNewlines)

        guard let responseData = trimmed.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: responseData) as? [String: Any] else {
            throw CLIError.socketError("Invalid response: \(trimmed)")
        }

        return json
    }

    /// Checks if the socket file exists.
    var isAvailable: Bool {
        FileManager.default.fileExists(atPath: socketPath)
    }

    private func errnoMessage() -> String {
        String(cString: strerror(errno))
    }
}

// MARK: - Errors

enum CLIError: Error, CustomStringConvertible {
    case connectionFailed(String)
    case socketError(String)
    case serverError(String)
    case missingField(String)

    var description: String {
        switch self {
        case .connectionFailed(let path):
            return "Cannot connect to \(path). Is MacTerm running?"
        case .socketError(let msg):
            return "Socket error: \(msg)"
        case .serverError(let msg):
            return msg
        case .missingField(let field):
            return "Missing required field: \(field)"
        }
    }
}
