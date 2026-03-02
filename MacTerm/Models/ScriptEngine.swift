import Foundation
import Combine

/// Manages the lifecycle of a Python script process for the scripting bridge.
///
/// Launches `python3 <script.py>` with the `MACTERM_SOCKET` environment variable
/// pointing to the per-session Unix domain socket. Captures stdout/stderr via
/// pipes for display in the script output panel.
class ScriptEngine: ObservableObject {
    enum State: Equatable {
        case idle
        case running
        case finished(Int32)  // exit code
        case failed(String)
    }

    @Published var state: State = .idle
    @Published var outputLines: [String] = []
    @Published var scriptName: String = ""
    @Published var scriptSource: String = ""
    @Published var scriptURL: URL?

    private var process: Process?
    private var stdoutPipe: Pipe?
    private var stderrPipe: Pipe?
    private weak var scriptServer: ScriptServer?

    init(scriptServer: ScriptServer) {
        self.scriptServer = scriptServer
    }

    /// Launches a Python script at the given file URL.
    func runScript(at url: URL, socketPath: String) {
        guard case .idle = state else { return }

        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = ["python3", url.path]
        process.environment = ProcessInfo.processInfo.environment
        process.environment?["MACTERM_SOCKET"] = socketPath

        // Auto-discover the macterm Python package so scripts work without
        // a separate `pip install` step. Search upward from the script's
        // directory for a `python/macterm/__init__.py` file — this handles
        // scripts in `python/examples/`, `python/`, or the repo root.
        let scriptDir = url.deletingLastPathComponent()
        var searchDir = scriptDir
        for _ in 0..<5 {
            let candidate = searchDir.appendingPathComponent("python/macterm/__init__.py")
            if FileManager.default.fileExists(atPath: candidate.path) {
                let pythonDir = searchDir.appendingPathComponent("python").path
                let existing = process.environment?["PYTHONPATH"] ?? ""
                process.environment?["PYTHONPATH"] = existing.isEmpty
                    ? pythonDir
                    : pythonDir + ":" + existing
                break
            }
            let parent = searchDir.deletingLastPathComponent()
            if parent == searchDir { break }
            searchDir = parent
        }

        let stdout = Pipe()
        let stderr = Pipe()
        process.standardOutput = stdout
        process.standardError = stderr

        self.stdoutPipe = stdout
        self.stderrPipe = stderr
        self.process = process

        // Read stdout
        stdout.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard !data.isEmpty, let text = String(data: data, encoding: .utf8) else { return }
            let lines = text.components(separatedBy: .newlines).filter { !$0.isEmpty }
            DispatchQueue.main.async {
                self?.outputLines.append(contentsOf: lines)
                for line in lines {
                    self?.scriptServer?.addLog(line, level: .stdout)
                }
            }
        }

        // Read stderr
        stderr.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard !data.isEmpty, let text = String(data: data, encoding: .utf8) else { return }
            let lines = text.components(separatedBy: .newlines).filter { !$0.isEmpty }
            DispatchQueue.main.async {
                self?.outputLines.append(contentsOf: lines)
                for line in lines {
                    self?.scriptServer?.addLog(line, level: .stderr)
                }
            }
        }

        // Termination handler — drain remaining pipe data before updating state
        // so Python tracebacks are fully captured.
        process.terminationHandler = { [weak self] proc in
            // Stop readability handlers (runs on background thread)
            self?.stdoutPipe?.fileHandleForReading.readabilityHandler = nil
            self?.stderrPipe?.fileHandleForReading.readabilityHandler = nil

            // Drain any remaining data (safe — process has exited, EOF is available)
            let remainingOut = self?.stdoutPipe?.fileHandleForReading.readDataToEndOfFile()
            let remainingErr = self?.stderrPipe?.fileHandleForReading.readDataToEndOfFile()

            DispatchQueue.main.async {
                if let data = remainingOut, !data.isEmpty,
                   let text = String(data: data, encoding: .utf8) {
                    let lines = text.components(separatedBy: .newlines).filter { !$0.isEmpty }
                    self?.outputLines.append(contentsOf: lines)
                    for line in lines {
                        self?.scriptServer?.addLog(line, level: .stdout)
                    }
                }
                if let data = remainingErr, !data.isEmpty,
                   let text = String(data: data, encoding: .utf8) {
                    let lines = text.components(separatedBy: .newlines).filter { !$0.isEmpty }
                    self?.outputLines.append(contentsOf: lines)
                    for line in lines {
                        self?.scriptServer?.addLog(line, level: .stderr)
                    }
                }
                self?.state = .finished(proc.terminationStatus)
                self?.scriptServer?.addLog(
                    "Script exited with code \(proc.terminationStatus)",
                    level: proc.terminationStatus == 0 ? .info : .error
                )
            }
        }

        // Load script source for display
        scriptName = url.lastPathComponent
        scriptSource = (try? String(contentsOf: url, encoding: .utf8)) ?? ""
        scriptURL = url

        do {
            try process.run()
            state = .running
            scriptServer?.addLog("Script started: \(url.lastPathComponent)", level: .info)
        } catch {
            state = .failed(error.localizedDescription)
            scriptServer?.addLog("Failed to launch script: \(error.localizedDescription)", level: .error)
        }
    }

    /// Launches a script from in-memory source code by writing to a temp file.
    /// Used when the editor has unsaved changes that should be run.
    func runScriptFromSource(_ source: String, originalURL: URL, socketPath: String) {
        let tempDir = FileManager.default.temporaryDirectory
        let tempFile = tempDir.appendingPathComponent("macterm-\(UUID().uuidString).py")
        do {
            try source.write(to: tempFile, atomically: true, encoding: .utf8)
        } catch {
            state = .failed("Failed to write temp file: \(error.localizedDescription)")
            scriptServer?.addLog("Failed to write temp file: \(error.localizedDescription)", level: .error)
            return
        }
        scriptURL = originalURL
        runScript(at: tempFile, socketPath: socketPath)
    }

    /// Terminates the running Python process.
    func stop() {
        guard let process = process, process.isRunning else { return }
        process.terminate()
        scriptServer?.scriptState = .stopped
        // Give it a moment, then force kill if still running
        DispatchQueue.global().asyncAfter(deadline: .now() + 2) { [weak process] in
            if let p = process, p.isRunning {
                kill(p.processIdentifier, SIGKILL)
            }
        }
    }

    /// Pauses script execution (pauses at the server command gate).
    func pause() {
        scriptServer?.pause()
    }

    /// Resumes script execution.
    func resume() {
        scriptServer?.resume()
    }

    /// Executes one command then re-pauses.
    func step() {
        scriptServer?.step()
    }

    /// Resets to idle state for running another script.
    func reset() {
        process = nil
        stdoutPipe = nil
        stderrPipe = nil
        state = .idle
        outputLines.removeAll()
        scriptName = ""
        scriptSource = ""
        scriptURL = nil
    }
}
