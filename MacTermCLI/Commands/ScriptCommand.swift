import ArgumentParser
import Foundation
#if os(Linux)
import Glibc
private let standardError = Glibc.stderr!
#else
import Darwin
private let standardError = Darwin.stderr
#endif

struct ScriptCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "script",
        abstract: "Run Python test scripts against a serial session",
        subcommands: [Run.self, Batch.self],
        defaultSubcommand: Run.self
    )

    // MARK: - Run (single script)

    struct Run: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Run a Python test script"
        )

        @Argument(help: "Path to the Python script")
        var script: String

        @Flag(name: .long, help: "Use a virtual serial port (PTY pair) instead of real hardware")
        var mock = false

        @Flag(name: .long, help: "Mock mode with loopback echo (TX data is echoed back as RX)")
        var mockEcho = false

        @Option(name: .long, help: "Mock mode with a Python responder script simulating a device")
        var mockResponder: String?

        @OptionGroup var options: GlobalOptions

        var isMockMode: Bool { mock || mockEcho || mockResponder != nil }

        func run() throws {
            let scriptURL = URL(fileURLWithPath: script)
            guard FileManager.default.fileExists(atPath: scriptURL.path) else {
                throw CLIError.serverError("Script not found: \(script)")
            }

            if let responder = mockResponder {
                guard FileManager.default.fileExists(atPath: responder) else {
                    throw CLIError.serverError("Responder script not found: \(responder)")
                }
            }

            if isMockMode {
                let exitCode = try ScriptRunner.runMock(
                    script: scriptURL,
                    echo: mockEcho,
                    responder: mockResponder.map { URL(fileURLWithPath: $0) },
                    json: options.effectiveJSON
                )
                throw ExitCode(exitCode)
            } else {
                let socketPath = try options.sessionSocketPath()
                let exitCode = ScriptRunner.runScript(at: scriptURL, socketPath: socketPath, json: options.effectiveJSON)
                throw ExitCode(exitCode)
            }
        }
    }

    // MARK: - Batch (multiple scripts)

    struct Batch: ParsableCommand {
        static let configuration = CommandConfiguration(
            abstract: "Run multiple Python test scripts sequentially"
        )

        @Argument(help: "Paths to Python scripts")
        var scripts: [String]

        @Flag(name: .long, help: "Stop on first failure (default: true)")
        var noStopOnFailure = false

        @Option(name: .long, help: "Delay between scripts in seconds (default: 2.0)")
        var delay: Double = 2.0

        @Flag(name: .long, help: "Use a virtual serial port (PTY pair) instead of real hardware")
        var mock = false

        @Flag(name: .long, help: "Mock mode with loopback echo (TX data is echoed back as RX)")
        var mockEcho = false

        @Option(name: .long, help: "Mock mode with a Python responder script simulating a device")
        var mockResponder: String?

        @OptionGroup var options: GlobalOptions

        var isMockMode: Bool { mock || mockEcho || mockResponder != nil }

        func run() throws {
            guard !scripts.isEmpty else {
                throw CLIError.serverError("No scripts specified")
            }

            var scriptURLs: [URL] = []
            for path in scripts {
                let url = URL(fileURLWithPath: path)
                guard FileManager.default.fileExists(atPath: url.path) else {
                    throw CLIError.serverError("Script not found: \(path)")
                }
                scriptURLs.append(url)
            }

            if let responder = mockResponder {
                guard FileManager.default.fileExists(atPath: responder) else {
                    throw CLIError.serverError("Responder script not found: \(responder)")
                }
            }

            let stopOnFailure = !noStopOnFailure

            if isMockMode {
                let exitCode = try ScriptRunner.runBatchMock(
                    scripts: scriptURLs,
                    echo: mockEcho,
                    responder: mockResponder.map { URL(fileURLWithPath: $0) },
                    stopOnFirstFailure: stopOnFailure,
                    interScriptDelay: delay,
                    json: options.effectiveJSON
                )
                throw ExitCode(exitCode)
            } else {
                let socketPath = try options.sessionSocketPath()
                let exitCode = ScriptRunner.runBatch(
                    scripts: scriptURLs,
                    socketPath: socketPath,
                    stopOnFirstFailure: stopOnFailure,
                    interScriptDelay: delay,
                    json: options.effectiveJSON
                )
                throw ExitCode(exitCode)
            }
        }
    }
}

// MARK: - Script Runner (shared execution logic)

enum ScriptRunner {
    /// Run a single Python script synchronously, printing stdout/stderr.
    /// Returns the exit code (0 = success).
    static func runScript(at url: URL, socketPath: String, json: Bool) -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = ["python3", url.path]
        process.environment = ProcessInfo.processInfo.environment
        process.environment?["MACTERM_SOCKET"] = socketPath

        // Auto-discover macterm Python package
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

        // Stream stdout to our stdout
        stdout.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            guard !data.isEmpty else { return }
            FileHandle.standardOutput.write(data)
        }

        // Stream stderr to our stderr
        stderr.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            guard !data.isEmpty else { return }
            FileHandle.standardError.write(data)
        }

        do {
            try process.run()
            process.waitUntilExit()
        } catch {
            fputs("Error: Failed to launch script: \(error.localizedDescription)\n", standardError)
            return 1
        }

        // Clean up handlers
        stdout.fileHandleForReading.readabilityHandler = nil
        stderr.fileHandleForReading.readabilityHandler = nil

        return process.terminationStatus
    }

    /// Run multiple scripts sequentially with pass/fail tracking.
    /// Returns 0 if all passed, 1 if any failed.
    static func runBatch(
        scripts: [URL],
        socketPath: String,
        stopOnFirstFailure: Bool,
        interScriptDelay: Double,
        json: Bool
    ) -> Int32 {
        var passed = 0
        var failed = 0
        var skipped = 0
        let total = scripts.count
        let startTime = Date()

        struct Result {
            let name: String
            let exitCode: Int32
            let duration: TimeInterval
        }
        var results: [Result] = []

        for (index, scriptURL) in scripts.enumerated() {
            let name = scriptURL.lastPathComponent
            let marker = "--- [\(index + 1)/\(total)] \(name) ---"

            if json {
                let entry: [String: Any] = ["event": "script_start", "index": index + 1, "total": total, "name": name]
                if let data = try? JSONSerialization.data(withJSONObject: entry),
                   let str = String(data: data, encoding: .utf8) {
                    print(str)
                }
            } else {
                print("\n\(marker)")
            }

            let scriptStart = Date()
            let exitCode = runScript(at: scriptURL, socketPath: socketPath, json: json)
            let duration = Date().timeIntervalSince(scriptStart)

            results.append(Result(name: name, exitCode: exitCode, duration: duration))

            if exitCode == 0 {
                passed += 1
                if !json { print("PASS: \(name) (\(String(format: "%.1f", duration))s)") }
            } else {
                failed += 1
                if !json { print("FAIL: \(name) (exit code \(exitCode), \(String(format: "%.1f", duration))s)") }
                if stopOnFirstFailure {
                    skipped = total - index - 1
                    if !json && skipped > 0 { print("Stopping: \(skipped) script(s) skipped") }
                    break
                }
            }

            // Inter-script delay (skip after last script)
            if index < scripts.count - 1 && interScriptDelay > 0 {
                Thread.sleep(forTimeInterval: interScriptDelay)
            }
        }

        let totalDuration = Date().timeIntervalSince(startTime)

        if json {
            let summary: [String: Any] = [
                "event": "batch_complete",
                "passed": passed,
                "failed": failed,
                "skipped": skipped,
                "total": total,
                "duration": totalDuration,
                "results": results.map { ["name": $0.name, "exit_code": $0.exitCode, "duration": $0.duration] }
            ]
            if let data = try? JSONSerialization.data(withJSONObject: summary),
               let str = String(data: data, encoding: .utf8) {
                print(str)
            }
        } else {
            print("\n=== Batch complete: \(passed) passed, \(failed) failed, \(skipped) skipped — \(String(format: "%.1f", totalDuration))s ===")
        }

        return failed > 0 ? 1 : 0
    }

    // MARK: - Mock Mode

    /// Run a script against a virtual serial port (PTY pair). No hardware needed.
    static func runMock(
        script: URL,
        echo: Bool,
        responder: URL?,
        json: Bool
    ) throws -> Int32 {
        let mock = try MockSerial()
        let session = try startMockSession(mock: mock, echo: echo, responder: responder, json: json)
        defer {
            session.stop()
            mock.stopEcho()
            mock.stopResponder()
        }

        return runScript(at: script, socketPath: session.socketPath, json: json)
    }

    /// Run a batch of scripts against a virtual serial port.
    static func runBatchMock(
        scripts: [URL],
        echo: Bool,
        responder: URL?,
        stopOnFirstFailure: Bool,
        interScriptDelay: Double,
        json: Bool
    ) throws -> Int32 {
        let mock = try MockSerial()
        let session = try startMockSession(mock: mock, echo: echo, responder: responder, json: json)
        defer {
            session.stop()
            mock.stopEcho()
            mock.stopResponder()
        }

        return runBatch(
            scripts: scripts,
            socketPath: session.socketPath,
            stopOnFirstFailure: stopOnFirstFailure,
            interScriptDelay: interScriptDelay,
            json: json
        )
    }

    /// Create a HeadlessSession on the mock PTY slave.
    private static func startMockSession(
        mock: MockSerial,
        echo: Bool,
        responder: URL?,
        json: Bool
    ) throws -> HeadlessSession {
        var config = SessionConfig(name: "Mock", connectionType: .serial)
        config.serialPort = mock.slavePath
        config.baudRate = 115200

        let session = HeadlessSession(config: config)
        try session.start()

        if echo {
            mock.startEcho()
            if !json { fputs("Mock: echo mode (loopback) on \(mock.slavePath)\n", standardError) }
        } else if let responderURL = responder {
            try mock.startResponder(at: responderURL)
            if !json { fputs("Mock: responder \(responderURL.lastPathComponent) on \(mock.slavePath)\n", standardError) }
        } else {
            if !json { fputs("Mock: virtual serial on \(mock.slavePath) (no echo)\n", standardError) }
        }

        // Give the session a moment to fully connect
        Thread.sleep(forTimeInterval: 0.2)

        return session
    }
}
