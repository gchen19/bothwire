import Foundation
#if os(Linux)
import Glibc
#else
import Darwin
#endif

/// Creates a virtual serial port using a PTY pair for testing without hardware.
///
/// The slave side is opened by `HeadlessSession` as if it were a real serial port.
/// The master side can echo data back (loopback) or be driven by a responder script.
class MockSerial {
    let masterFD: Int32
    let slavePath: String

    private var echoSource: DispatchSourceRead?
    private var responderProcess: Process?

    /// Creates a PTY pair. The slave path can be used as a serial port path.
    init() throws {
        var master: Int32 = 0
        var slave: Int32 = 0
        var name = [CChar](repeating: 0, count: 128)
        guard openpty(&master, &slave, &name, nil, nil) == 0 else {
            throw MockSerialError.ptyFailed(String(cString: strerror(errno)))
        }
        masterFD = master
        slavePath = String(cString: name)

        // Close slave — SerialConnection will open it
        close(slave)

        // Put master in raw mode
        var tty = termios()
        tcgetattr(masterFD, &tty)
        cfmakeraw(&tty)
        tcsetattr(masterFD, TCSANOW, &tty)
    }

    deinit {
        stopEcho()
        stopResponder()
        if masterFD >= 0 { close(masterFD) }
    }

    /// Start echoing all received data back (loopback simulation).
    func startEcho() {
        let source = DispatchSource.makeReadSource(fileDescriptor: masterFD, queue: .global())
        source.setEventHandler { [masterFD] in
            var buf = [UInt8](repeating: 0, count: 4096)
            let n = read(masterFD, &buf, buf.count)
            if n > 0 {
                _ = write(masterFD, buf, n)
            }
        }
        source.resume()
        echoSource = source
    }

    /// Stop the echo loop.
    func stopEcho() {
        echoSource?.cancel()
        echoSource = nil
    }

    /// Launch a Python responder script that simulates a device.
    ///
    /// The responder receives data on stdin (from the serial TX) and writes
    /// responses to stdout (which becomes serial RX). Environment variable
    /// `MOCK_SERIAL_MASTER` is set to the master fd path for advanced usage.
    ///
    /// - Parameter scriptURL: Path to the responder Python script.
    func startResponder(at scriptURL: URL) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        process.arguments = ["python3", scriptURL.path]
        process.environment = ProcessInfo.processInfo.environment

        // Connect stdin/stdout to the PTY master
        let masterHandle = FileHandle(fileDescriptor: masterFD, closeOnDealloc: false)
        process.standardInput = masterHandle
        process.standardOutput = masterHandle
        // stderr goes to our stderr for debugging
        process.standardError = FileHandle.standardError

        try process.run()
        responderProcess = process
    }

    /// Stop the responder script.
    func stopResponder() {
        guard let process = responderProcess, process.isRunning else { return }
        process.terminate()
        DispatchQueue.global().asyncAfter(deadline: .now() + 1) { [weak process] in
            if let p = process, p.isRunning { kill(p.processIdentifier, SIGKILL) }
        }
        responderProcess = nil
    }

    /// Wait for the responder to finish (for short-lived scripts).
    func waitForResponder() {
        responderProcess?.waitUntilExit()
    }
}

enum MockSerialError: Error, CustomStringConvertible {
    case ptyFailed(String)

    var description: String {
        switch self {
        case .ptyFailed(let msg): return "Failed to create PTY pair: \(msg)"
        }
    }
}
