import Foundation
#if canImport(Combine)
import Combine
#endif

/// Orchestrates sequential execution of multiple Python scripts, tracking
/// per-script pass/fail status and aggregate results.
class BatchScriptRunner: ObservableObject {
    enum BatchState: Equatable {
        case idle
        case running
        case completed
        case stopped
    }

    enum ScriptStatus: Equatable {
        case pending
        case running
        case passed(exitCode: Int32, duration: TimeInterval)
        case failed(exitCode: Int32, duration: TimeInterval)
        case skipped
    }

    struct ScriptEntry: Identifiable {
        let id = UUID()
        let script: ScriptReference
        var status: ScriptStatus = .pending
    }

    struct BatchOptions {
        var stopOnFirstFailure: Bool = true
        var clearLogBetweenScripts: Bool = false
        var interScriptDelay: TimeInterval = 2.0
    }

    // MARK: - Published State

    @Published var state: BatchState = .idle
    @Published var entries: [ScriptEntry] = []
    @Published var currentIndex: Int = 0
    @Published var startTime: Date?
    @Published var endTime: Date?

    var options = BatchOptions()

    // MARK: - Computed Properties

    var passedCount: Int {
        entries.filter { if case .passed = $0.status { return true }; return false }.count
    }

    var failedCount: Int {
        entries.filter { if case .failed = $0.status { return true }; return false }.count
    }

    var skippedCount: Int {
        entries.filter { if case .skipped = $0.status { return true }; return false }.count
    }

    var progress: Double {
        guard !entries.isEmpty else { return 0 }
        let completed = entries.filter {
            switch $0.status {
            case .passed, .failed, .skipped: return true
            default: return false
            }
        }.count
        return Double(completed) / Double(entries.count)
    }

    var totalDuration: TimeInterval {
        guard let start = startTime else { return 0 }
        let end = endTime ?? Date()
        return end.timeIntervalSince(start)
    }

    // MARK: - Dependencies

    private weak var engine: ScriptEngine?
    private weak var server: ScriptServer?
    private weak var receiveBuffer: ScriptReceiveBuffer?
    private var runTask: Task<Void, Never>?
    #if canImport(Combine)
    private var cancellables = Set<AnyCancellable>()
    #endif

    /// Wire dependencies from the parent view. Call before `start()`.
    func wire(engine: ScriptEngine, server: ScriptServer, receiveBuffer: ScriptReceiveBuffer) {
        self.engine = engine
        self.server = server
        self.receiveBuffer = receiveBuffer
    }

    /// Set up the batch queue from selected scripts.
    func configure(scripts: [ScriptReference]) {
        entries = scripts.map { ScriptEntry(script: $0) }
        currentIndex = 0
        state = .idle
        startTime = nil
        endTime = nil
    }

    /// Start batch execution. Runs each script sequentially on @MainActor.
    @MainActor
    func start() {
        guard state != .running else { return }
        guard let engine, let server else { return }

        state = .running
        startTime = Date()
        endTime = nil

        runTask = Task { [weak self] in
            guard let self else { return }

            for i in 0..<self.entries.count {
                guard !Task.isCancelled, self.state == .running else { break }

                self.currentIndex = i
                self.entries[i].status = .running

                // Optionally clear log between scripts
                if self.options.clearLogBetweenScripts {
                    server.clearLog()
                }

                // Clear receive buffer
                self.receiveBuffer?.clear()

                // Reset engine and run script
                engine.reset()

                let scriptURL = self.entries[i].script.url
                #if os(macOS)
                _ = scriptURL.startAccessingSecurityScopedResource()
                #endif
                let scriptStart = Date()

                server.addLog("--- Batch [\(i + 1)/\(self.entries.count)]: \(self.entries[i].script.name).py ---", level: .info)
                engine.runScript(at: scriptURL, socketPath: server.socketPath)

                // Await completion via engine state publisher
                #if canImport(Combine)
                let exitCode = await withCheckedContinuation { (continuation: CheckedContinuation<Int32?, Never>) in
                    var sub: AnyCancellable?
                    sub = engine.$state
                        .dropFirst()
                        .sink { engineState in
                            switch engineState {
                            case .finished(let code):
                                sub?.cancel()
                                continuation.resume(returning: code)
                            case .failed:
                                sub?.cancel()
                                continuation.resume(returning: nil)
                            default:
                                break
                            }
                        }
                    // Store to keep alive
                    if let sub { self.cancellables.insert(sub) }
                }
                #else
                // Linux fallback: poll engine state
                let exitCode: Int32? = await withCheckedContinuation { continuation in
                    Task.detached {
                        while true {
                            let state = await engine.state
                            switch state {
                            case .finished(let code):
                                continuation.resume(returning: code)
                                return
                            case .failed:
                                continuation.resume(returning: nil)
                                return
                            default:
                                try? await Task.sleep(nanoseconds: 100_000_000)
                            }
                        }
                    }
                }
                #endif

                #if os(macOS)
                scriptURL.stopAccessingSecurityScopedResource()
                #endif
                let duration = Date().timeIntervalSince(scriptStart)

                // Check if we were stopped while waiting
                guard self.state == .running else {
                    self.entries[i].status = .failed(exitCode: exitCode ?? -1, duration: duration)
                    break
                }

                // Record result
                if let code = exitCode, code == 0 {
                    self.entries[i].status = .passed(exitCode: code, duration: duration)
                } else {
                    let code = exitCode ?? -1
                    self.entries[i].status = .failed(exitCode: code, duration: duration)

                    if self.options.stopOnFirstFailure {
                        // Mark remaining as skipped
                        for j in (i + 1)..<self.entries.count {
                            self.entries[j].status = .skipped
                        }
                        break
                    }
                }

                // Inter-script delay (skip after last script)
                if i < self.entries.count - 1 && self.state == .running {
                    try? await Task.sleep(for: .seconds(self.options.interScriptDelay))
                }
            }

            // Final state
            if self.state == .running {
                self.state = .completed
            }
            self.endTime = Date()

            server.addLog(
                "Batch complete: \(self.passedCount) passed, \(self.failedCount) failed, \(self.skippedCount) skipped — \(String(format: "%.1f", self.totalDuration))s",
                level: self.failedCount > 0 ? .fail : .pass
            )
        }
    }

    /// Stop the batch, terminate current script, mark remaining as skipped.
    @MainActor
    func stopAll() {
        guard state == .running else { return }
        state = .stopped
        runTask?.cancel()
        engine?.stop()

        // Mark current as failed if still running
        if currentIndex < entries.count {
            if case .running = entries[currentIndex].status {
                entries[currentIndex].status = .failed(exitCode: -1, duration: 0)
            }
        }

        // Mark remaining as skipped
        for i in (currentIndex + 1)..<entries.count {
            if case .pending = entries[i].status {
                entries[i].status = .skipped
            }
        }

        endTime = Date()
    }

    /// Reset all state back to idle.
    func reset() {
        runTask?.cancel()
        entries.removeAll()
        currentIndex = 0
        state = .idle
        startTime = nil
        endTime = nil
        #if canImport(Combine)
        cancellables.removeAll()
        #endif
    }
}
