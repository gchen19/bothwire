import Foundation
#if canImport(Combine)
import Combine
#endif
#if os(Linux)
import Glibc
/// On Linux, termios c_cflag/c_iflag are tcflag_t (UInt32), not UInt.
/// These helpers bridge the type difference so the same code works on both platforms.
typealias TermFlag = tcflag_t
private func tFlag(_ v: Int32) -> TermFlag { TermFlag(bitPattern: v) }
#else
typealias TermFlag = UInt
private func tFlag(_ v: Int32) -> TermFlag { TermFlag(v) }
#endif

/// Configuration for serial port communication parameters.
struct SerialPortConfig: Hashable {
    var baudRate: Int = 115200
    var dataBits: DataBits = .eight
    var stopBits: StopBits = .one
    var parity: Parity = .none

    enum DataBits: Int, CaseIterable, Identifiable {
        case five = 5, six = 6, seven = 7, eight = 8
        var id: Int { rawValue }
        var cflag: TermFlag {
            switch self {
            case .five:  return tFlag(CS5)
            case .six:   return tFlag(CS6)
            case .seven: return tFlag(CS7)
            case .eight: return tFlag(CS8)
            }
        }
    }

    enum StopBits: String, CaseIterable, Identifiable {
        case one = "1"
        case onePointFive = "1.5"
        case two = "2"
        var id: String { rawValue }
    }

    enum Parity: String, CaseIterable, Identifiable {
        case none = "None"
        case odd = "Odd"
        case even = "Even"
        var id: String { rawValue }
    }

    var flowControlCTS: Bool = false
    var flowControlXON: Bool = false

    // Legacy enum kept for profile backward compatibility
    enum FlowControl: String, CaseIterable, Identifiable {
        case none = "None"
        case xonXoff = "XON/XOFF"
        case rtsCts = "RTS/CTS"
        var id: String { rawValue }
    }

    /// Legacy accessor — converts old enum to new booleans
    var flowControl: FlowControl {
        get {
            if flowControlCTS && flowControlXON { return .rtsCts } // prefer CTS label
            if flowControlCTS { return .rtsCts }
            if flowControlXON { return .xonXoff }
            return .none
        }
        set {
            switch newValue {
            case .none:
                flowControlCTS = false
                flowControlXON = false
            case .rtsCts:
                flowControlCTS = true
                flowControlXON = false
            case .xonXoff:
                flowControlCTS = false
                flowControlXON = true
            }
        }
    }
}

/// Manages a direct serial port connection using POSIX termios APIs.
///
/// This replaces the previous approach of wrapping /usr/bin/screen, giving
/// full control over serial parameters and raw byte access.
class SerialConnection: ObservableObject {
    @Published private(set) var isConnected = false
    @Published private(set) var bytesSent: Int = 0
    @Published private(set) var bytesReceived: Int = 0

    let portPath: String
    var config: SerialPortConfig

    private var fileDescriptor: Int32 = -1
    private var readThread: Thread?
    private var shouldRun = false

    /// Coalescing queue and buffer for batching read callbacks (~60fps)
    private let coalesceQueue = DispatchQueue(label: "SerialConnection.coalesce")
    private var pendingData = Data()
    private var coalesceScheduled = false
    private static let coalesceInterval: TimeInterval = 0.016  // ~60fps

    /// Called on the main queue when data is received from the serial port.
    var onDataReceived: ((Data) -> Void)?

    /// When set, incoming data is routed here instead of onDataReceived.
    /// Used by XMODEM to capture raw bytes during file transfer.
    var dataInterceptor: ((Data) -> Void)?

    /// Non-exclusive observers that receive data alongside onDataReceived.
    /// Used by scripting bridge to tap into received data without disrupting
    /// terminal view, hex view, or logging. NOT called when dataInterceptor
    /// is active (XMODEM owns the wire exclusively).
    var dataObservers: [(Data) -> Void] = []

    /// Called on the main queue when the connection is lost or closed.
    var onDisconnected: ((Error?) -> Void)?

    init(portPath: String, config: SerialPortConfig = SerialPortConfig()) {
        self.portPath = portPath
        self.config = config
    }

    deinit {
        disconnect()
    }

    // MARK: - Connection

    /// Opens the serial port and configures it with the current settings.
    func connect() throws {
        guard !isConnected else { return }

        // Open port: O_RDWR for read/write, O_NOCTTY so we don't become controlling terminal,
        // O_NONBLOCK to prevent blocking on open (DCD line)
        fileDescriptor = open(portPath, O_RDWR | O_NOCTTY | O_NONBLOCK)
        guard fileDescriptor >= 0 else {
            throw SerialError.cannotOpen(portPath, errno)
        }

        // Clear non-blocking after open (we want blocking reads on the read thread)
        var flags = fcntl(fileDescriptor, F_GETFL, 0)
        flags &= ~O_NONBLOCK
        _ = fcntl(fileDescriptor, F_SETFL, flags)

        // Get exclusive access to the port
        if ioctl(fileDescriptor, UInt(TIOCEXCL)) == -1 {
            close(fileDescriptor)
            fileDescriptor = -1
            throw SerialError.cannotLock(portPath, errno)
        }

        do {
            try applyTermiosSettings()
        } catch {
            close(fileDescriptor)
            fileDescriptor = -1
            throw error
        }

        isConnected = true
        startReadThread()
    }

    /// Closes the serial port and stops the read thread.
    func disconnect() {
        shouldRun = false
        let fd = fileDescriptor
        fileDescriptor = -1
        isConnected = false

        // Discard any coalesced data pending delivery
        coalesceQueue.sync {
            pendingData.removeAll()
            coalesceScheduled = false
        }

        if fd >= 0 {
            // Discard any pending I/O so close() won't block draining output
            tcflush(fd, TCIOFLUSH)
            // Release exclusive access and close on background thread to avoid
            // blocking the main thread if the driver stalls during close.
            DispatchQueue.global(qos: .utility).async {
                _ = ioctl(fd, UInt(TIOCNXCL))
                close(fd)
            }
        }
    }

    // MARK: - Data Transfer

    /// Sends raw data to the serial port.
    func send(_ data: Data) throws {
        guard isConnected, fileDescriptor >= 0 else {
            throw SerialError.notConnected
        }
        let result = data.withUnsafeBytes { buffer -> Int in
            guard let baseAddress = buffer.baseAddress else { return -1 }
            return write(fileDescriptor, baseAddress, buffer.count)
        }
        if result < 0 {
            throw SerialError.writeFailed(errno)
        }
        bytesSent += result
    }

    /// Sends a string (UTF-8 encoded) to the serial port.
    func send(_ string: String) throws {
        guard let data = string.data(using: .utf8) else { return }
        try send(data)
    }

    /// Sends a break signal (traditionally 250ms of spacing).
    func sendBreak() {
        guard fileDescriptor >= 0 else { return }
        tcsendbreak(fileDescriptor, 0)
    }

    // MARK: - Configuration

    /// Applies the current serial port configuration via termios.
    func applyTermiosSettings() throws {
        guard fileDescriptor >= 0 else {
            throw SerialError.notConnected
        }

        var tty = termios()
        guard tcgetattr(fileDescriptor, &tty) == 0 else {
            throw SerialError.configFailed(errno)
        }

        // Raw mode — disable all line processing
        cfmakeraw(&tty)

        // Baud rate — use standard POSIX speed if available, otherwise set after tcsetattr
        let useCustomBaud: Bool
        if let speed = baudRateToSpeed(config.baudRate) {
            cfsetispeed(&tty, speed)
            cfsetospeed(&tty, speed)
            useCustomBaud = false
        } else {
            // Set a placeholder; we'll override with IOSSIOSPEED after tcsetattr
            cfsetispeed(&tty, speed_t(B9600))
            cfsetospeed(&tty, speed_t(B9600))
            useCustomBaud = true
        }

        // Data bits
        tty.c_cflag &= ~TermFlag(CSIZE)
        tty.c_cflag |= config.dataBits.cflag

        // Stop bits (1.5 uses CSTOPB — standard for 5-bit data mode)
        switch config.stopBits {
        case .one:
            tty.c_cflag &= ~TermFlag(CSTOPB)
        case .onePointFive, .two:
            tty.c_cflag |= TermFlag(CSTOPB)
        }

        // Parity
        switch config.parity {
        case .none:
            tty.c_cflag &= ~TermFlag(PARENB)
        case .odd:
            tty.c_cflag |= TermFlag(PARENB | PARODD)
        case .even:
            tty.c_cflag |= TermFlag(PARENB)
            tty.c_cflag &= ~TermFlag(PARODD)
        }

        // Flow control — CTS (hardware) and XON/XOFF (software) can be combined
        if config.flowControlCTS {
            tty.c_cflag |= TermFlag(CRTSCTS)
        } else {
            tty.c_cflag &= ~TermFlag(CRTSCTS)
        }
        if config.flowControlXON {
            tty.c_iflag |= TermFlag(IXON | IXOFF)
        } else {
            tty.c_iflag &= ~TermFlag(IXON | IXOFF | IXANY)
        }

        // Enable receiver, local mode
        tty.c_cflag |= TermFlag(CLOCAL | CREAD)

        // Read timeout: VMIN=1 (block until at least 1 byte), VTIME=1 (100ms inter-byte timeout)
        tty.c_cc.4 = 1    // VMIN
        tty.c_cc.5 = 1    // VTIME

        guard tcsetattr(fileDescriptor, TCSANOW, &tty) == 0 else {
            throw SerialError.configFailed(errno)
        }

        // Apply custom baud rate via macOS IOSSIOSPEED ioctl if needed
        if useCustomBaud {
            guard setCustomBaudRate(config.baudRate) else {
                throw SerialError.configFailed(errno)
            }
        }

        // Flush any stale data in the buffers
        tcflush(fileDescriptor, TCIOFLUSH)
    }

    /// Updates configuration and re-applies if connected.
    func updateConfig(_ newConfig: SerialPortConfig) throws {
        config = newConfig
        if isConnected {
            try applyTermiosSettings()
        }
    }

    // MARK: - DTR/RTS Signal Control

    func setDTR(_ enabled: Bool) {
        guard fileDescriptor >= 0 else { return }
        var bits: Int32 = TIOCM_DTR
        _ = ioctl(fileDescriptor, UInt(enabled ? TIOCMBIS : TIOCMBIC), &bits)
    }

    func setRTS(_ enabled: Bool) {
        guard fileDescriptor >= 0 else { return }
        var bits: Int32 = TIOCM_RTS
        _ = ioctl(fileDescriptor, UInt(enabled ? TIOCMBIS : TIOCMBIC), &bits)
    }

    /// Reads the modem status lines (CTS, DSR, DCD, RI).
    func modemStatus() -> ModemStatus {
        guard fileDescriptor >= 0 else { return ModemStatus() }
        var bits: Int32 = 0
        _ = ioctl(fileDescriptor, UInt(TIOCMGET), &bits)
        return ModemStatus(
            cts: bits & TIOCM_CTS != 0,
            dsr: bits & TIOCM_DSR != 0,
            dcd: bits & TIOCM_CD != 0,
            ri: bits & TIOCM_RI != 0
        )
    }

    struct ModemStatus {
        var cts: Bool = false
        var dsr: Bool = false
        var dcd: Bool = false
        var ri: Bool = false
    }

    // MARK: - Private

    private func startReadThread() {
        shouldRun = true
        readThread = Thread { [weak self] in
            self?.readLoop()
        }
        readThread?.name = "SerialConnection.readThread"
        readThread?.qualityOfService = .userInteractive
        readThread?.start()
    }

    private func readLoop() {
        var buffer = [UInt8](repeating: 0, count: 4096)

        while shouldRun {
            let bytesRead = read(fileDescriptor, &buffer, buffer.count)
            if bytesRead > 0 {
                let data = Data(buffer[0..<bytesRead])

                // Bypass coalescing when dataInterceptor is set (XMODEM needs low latency)
                if dataInterceptor != nil {
                    DispatchQueue.main.async { [weak self] in
                        self?.bytesReceived += bytesRead
                        if let interceptor = self?.dataInterceptor {
                            interceptor(data)
                        } else {
                            self?.onDataReceived?(data)
                            self?.dataObservers.forEach { $0(data) }
                        }
                    }
                } else {
                    // Coalesce: accumulate data and dispatch at ~60fps
                    coalesceQueue.async { [weak self] in
                        guard let self = self else { return }
                        self.pendingData.append(data)
                        if !self.coalesceScheduled {
                            self.coalesceScheduled = true
                            self.coalesceQueue.asyncAfter(deadline: .now() + Self.coalesceInterval) { [weak self] in
                                self?.drainCoalesced()
                            }
                        }
                    }
                }
            } else if bytesRead == 0 {
                // EOF — port closed; only notify if not explicitly disconnected
                if shouldRun {
                    drainCoalescedSync()
                    DispatchQueue.main.async { [weak self] in
                        self?.isConnected = false
                        self?.onDisconnected?(nil)
                    }
                }
                break
            } else {
                let err = errno
                if err == EINTR { continue }  // interrupted, retry
                if err == EAGAIN { continue } // would block, retry
                // Real error — only notify if not explicitly disconnected
                if shouldRun {
                    drainCoalescedSync()
                    DispatchQueue.main.async { [weak self] in
                        self?.isConnected = false
                        self?.onDisconnected?(SerialError.readFailed(err))
                    }
                }
                break
            }
        }
    }

    /// Drain coalesced data to main queue (called on coalesceQueue).
    private func drainCoalesced() {
        let data = pendingData
        pendingData = Data()
        coalesceScheduled = false
        guard !data.isEmpty else { return }
        DispatchQueue.main.async { [weak self] in
            self?.bytesReceived += data.count
            self?.onDataReceived?(data)
            self?.dataObservers.forEach { $0(data) }
        }
    }

    /// Synchronously drain any buffered data (called on disconnect/error).
    private func drainCoalescedSync() {
        coalesceQueue.sync {
            drainCoalesced()
        }
    }

    private func baudRateToSpeed(_ rate: Int) -> speed_t? {
        switch rate {
        case 300:    return speed_t(B300)
        case 600:    return speed_t(B600)
        case 1200:   return speed_t(B1200)
        case 1800:   return speed_t(B1800)
        case 2400:   return speed_t(B2400)
        case 4800:   return speed_t(B4800)
        case 9600:   return speed_t(B9600)
        case 19200:  return speed_t(B19200)
        case 38400:  return speed_t(B38400)
        case 57600:  return speed_t(B57600)
        case 115200: return speed_t(B115200)
        case 230400: return speed_t(B230400)
        default:     return nil  // custom rate — use IOSSIOSPEED
        }
    }

    /// Sets an arbitrary baud rate using platform-specific ioctl.
    private func setCustomBaudRate(_ rate: Int) -> Bool {
        guard fileDescriptor >= 0 else { return false }
        #if os(Linux)
        // Linux: use BOTHER via termios2 (not yet implemented — fall back to nearest standard rate)
        // TODO: Implement termios2 BOTHER for custom baud rates on Linux
        return false
        #else
        // macOS: IOSSIOSPEED ioctl
        var speed = speed_t(rate)
        return ioctl(fileDescriptor, 0x80045402 /* IOSSIOSPEED */, &speed) == 0
        #endif
    }
}

// MARK: - Errors

enum SerialError: LocalizedError {
    case cannotOpen(String, Int32)
    case cannotLock(String, Int32)
    case notConnected
    case configFailed(Int32)
    case writeFailed(Int32)
    case readFailed(Int32)

    var errorDescription: String? {
        switch self {
        case .cannotOpen(let path, let err):
            return "Cannot open \(path): \(String(cString: strerror(err)))"
        case .cannotLock(let path, let err):
            return "Cannot get exclusive access to \(path): \(String(cString: strerror(err)))"
        case .notConnected:
            return "Not connected to serial port"
        case .configFailed(let err):
            return "Failed to configure port: \(String(cString: strerror(err)))"
        case .writeFailed(let err):
            return "Write failed: \(String(cString: strerror(err)))"
        case .readFailed(let err):
            return "Read failed: \(String(cString: strerror(err)))"
        }
    }
}
