import Foundation
#if canImport(Combine)
import Combine
#endif

/// Accumulates incoming serial data for the scripting bridge.
///
/// Supports `waitFor` with pattern matching (literal or regex) and timeout.
/// Uses NSLock because `feed()` is called synchronously from the main queue
/// and must not be async.
class ScriptReceiveBuffer: ObservableObject {
    enum WaitResult {
        case matched(match: String, buffer: String)
        case timeout(buffer: String)
    }

    private let lock = NSLock()
    private var buffer = ""
    private var pendingContinuation: CheckedContinuation<WaitResult, Never>?
    private var pendingPattern: String?
    private var pendingIsRegex: Bool = false

    /// Called from data observer on main queue. Appends decoded text and
    /// checks if a pending waitFor pattern is now satisfied.
    func feed(_ data: Data) {
        guard let text = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .ascii) else { return }

        lock.lock()
        buffer.append(text)

        // Check if a pending wait is satisfied
        if let continuation = pendingContinuation,
           let pattern = pendingPattern {
            if let match = checkMatch(pattern: pattern, isRegex: pendingIsRegex) {
                let result = WaitResult.matched(match: match, buffer: buffer)
                pendingContinuation = nil
                pendingPattern = nil
                lock.unlock()
                continuation.resume(returning: result)
                return
            }
        }
        lock.unlock()
    }

    /// Blocks until the pattern is found in the buffer or timeout expires.
    func waitFor(pattern: String, isRegex: Bool = false, timeout: TimeInterval) async -> WaitResult {
        // Check if already in buffer
        lock.lock()
        if let match = checkMatch(pattern: pattern, isRegex: isRegex) {
            let result = WaitResult.matched(match: match, buffer: buffer)
            lock.unlock()
            return result
        }
        lock.unlock()

        // Wait with timeout
        return await withTaskGroup(of: WaitResult?.self) { group in
            group.addTask {
                await withCheckedContinuation { continuation in
                    self.lock.lock()
                    // Re-check after setting continuation to avoid missed wakeup
                    if let match = self.checkMatch(pattern: pattern, isRegex: isRegex) {
                        let result = WaitResult.matched(match: match, buffer: self.buffer)
                        self.lock.unlock()
                        continuation.resume(returning: result)
                        return
                    }
                    self.pendingContinuation = continuation
                    self.pendingPattern = pattern
                    self.pendingIsRegex = isRegex
                    self.lock.unlock()
                }
            }

            group.addTask {
                try? await Task.sleep(for: .seconds(timeout))
                return nil  // signals timeout
            }

            if let result = await group.next() {
                group.cancelAll()
                if result == nil {
                    // Timeout — cancel the pending continuation
                    self.lock.lock()
                    if let cont = self.pendingContinuation {
                        let timeoutResult = WaitResult.timeout(buffer: self.buffer)
                        self.pendingContinuation = nil
                        self.pendingPattern = nil
                        self.lock.unlock()
                        cont.resume(returning: timeoutResult)
                    } else {
                        self.lock.unlock()
                    }
                    return WaitResult.timeout(buffer: self.buffer)
                }
                return result!
            }

            return WaitResult.timeout(buffer: self.buffer)
        }
    }

    /// Read (and optionally drain) the buffer.
    func getBuffer(clear: Bool = false) -> String {
        lock.lock()
        let contents = buffer
        if clear { buffer = "" }
        lock.unlock()
        return contents
    }

    /// Clear the buffer.
    func clear() {
        lock.lock()
        buffer = ""
        lock.unlock()
    }

    /// Cancel any pending `waitFor` by resuming its continuation with a timeout result.
    /// Called when a script is stopped to unblock the server's handleClient loop.
    func cancelPendingWait() {
        lock.lock()
        if let cont = pendingContinuation {
            let result = WaitResult.timeout(buffer: buffer)
            pendingContinuation = nil
            pendingPattern = nil
            lock.unlock()
            cont.resume(returning: result)
        } else {
            lock.unlock()
        }
    }

    // MARK: - Private

    /// Check if pattern matches in the buffer. Must be called with lock held.
    private func checkMatch(pattern: String, isRegex: Bool) -> String? {
        if isRegex {
            guard let regex = try? NSRegularExpression(pattern: pattern) else { return nil }
            let range = NSRange(buffer.startIndex..., in: buffer)
            if let match = regex.firstMatch(in: buffer, range: range) {
                return String(buffer[Range(match.range, in: buffer)!])
            }
            return nil
        } else {
            if buffer.contains(pattern) {
                return pattern
            }
            return nil
        }
    }
}
