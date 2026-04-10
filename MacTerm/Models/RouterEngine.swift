import Foundation
#if canImport(Combine)
import Combine
#endif

enum RouterState: Equatable {
    case idle
    case routing
    case paused
    case stopped
    case errorA(String)
    case errorB(String)
    case errorBoth(String, String)
}

struct RouterAlert: Identifiable, Equatable {
    let id = UUID()
    let level: AlertLevel
    let message: String

    enum AlertLevel: String {
        case info, warning, error
    }

    static func == (lhs: RouterAlert, rhs: RouterAlert) -> Bool {
        lhs.id == rhs.id
    }
}

extension Notification.Name {
    static let stopAllRouting = Notification.Name("stopAllRouting")
}

/// Core bidirectional forwarding engine that wires two SerialConnections together.
class RouterEngine: ObservableObject {
    @Published private(set) var state: RouterState = .idle
    @Published private(set) var bytesAtoB = 0
    @Published private(set) var bytesBtoA = 0
    @Published private(set) var droppedAtoB = 0
    @Published private(set) var droppedBtoA = 0
    @Published var alerts: [RouterAlert] = []

    private(set) var connectionA: SerialConnection?
    private(set) var connectionB: SerialConnection?

    var trafficStore: RouterTrafficStore?

    // Throttling
    private let highWaterMark = 8192
    private let hardLimit = 65536
    private var backlogAtoB = 0
    private var backlogBtoA = 0

    // Feedback loop detection
    private var throughputSamples: [Int] = []
    private var throughputTimer: Timer?

    // Emergency stop listener
    private var stopObserver: NSObjectProtocol?

    init() {
        stopObserver = NotificationCenter.default.addObserver(
            forName: .stopAllRouting,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.stopRouting()
        }
    }

    deinit {
        if let observer = stopObserver {
            NotificationCenter.default.removeObserver(observer)
        }
        throughputTimer?.invalidate()
    }

    // MARK: - Connection Setup

    func configure(connectionA: SerialConnection, connectionB: SerialConnection) {
        self.connectionA = connectionA
        self.connectionB = connectionB
    }

    func connectBoth() throws {
        guard let connA = connectionA, let connB = connectionB else { return }

        // Connect A
        try connA.connect()

        // Connect B
        do {
            try connB.connect()
        } catch {
            connA.disconnect()
            throw error
        }

        // Generate config mismatch warnings
        checkConfigMismatches()

        state = .idle
    }

    // MARK: - Routing Control

    func startRouting() {
        guard let connA = connectionA, let connB = connectionB else { return }
        guard state == .idle || state == .paused else { return }

        // Wire A→B forwarding
        connA.onDataReceived = { [weak self] data in
            self?.forwardAtoB(data)
        }

        // Wire B→A forwarding
        connB.onDataReceived = { [weak self] data in
            self?.forwardBtoA(data)
        }

        // Wire disconnect handlers
        connA.onDisconnected = { [weak self] error in
            self?.handleDisconnectA(error: error)
        }
        connB.onDisconnected = { [weak self] error in
            self?.handleDisconnectB(error: error)
        }

        state = .routing
        startThroughputMonitor()
    }

    func pauseRouting() {
        guard state == .routing else { return }
        state = .paused
    }

    func resumeRouting() {
        guard state == .paused else { return }
        state = .routing
    }

    func stopRouting() {
        connectionA?.onDataReceived = nil
        connectionB?.onDataReceived = nil
        connectionA?.onDisconnected = nil
        connectionB?.onDisconnected = nil
        throughputTimer?.invalidate()
        throughputTimer = nil
        if state != .stopped {
            state = .stopped
        }
    }

    func disconnectBoth() {
        stopRouting()
        connectionA?.disconnect()
        connectionB?.disconnect()
    }

    func reconnectA() throws {
        guard let connA = connectionA else { return }
        connA.disconnect()
        try connA.connect()

        // Re-check state
        if let connB = connectionB, connB.isConnected {
            state = .idle
            alerts.removeAll { alert in
                alert.message.contains("Port A")
            }
        }
    }

    func reconnectB() throws {
        guard let connB = connectionB else { return }
        connB.disconnect()
        try connB.connect()

        // Re-check state
        if let connA = connectionA, connA.isConnected {
            state = .idle
            alerts.removeAll { alert in
                alert.message.contains("Port B")
            }
        }
    }

    // MARK: - Forwarding

    private func forwardAtoB(_ data: Data) {
        guard state == .routing else { return }
        guard let connB = connectionB else { return }

        // Record traffic
        trafficStore?.append(data: data, direction: .aToB)
        bytesAtoB += data.count

        // Hard limit check
        if backlogAtoB > hardLimit {
            droppedAtoB += data.count
            return
        }

        backlogAtoB += data.count
        do {
            try connB.send(data)
            backlogAtoB = max(0, backlogAtoB - data.count)
        } catch {
            droppedAtoB += data.count
            backlogAtoB = max(0, backlogAtoB - data.count)
        }
    }

    private func forwardBtoA(_ data: Data) {
        guard state == .routing else { return }
        guard let connA = connectionA else { return }

        trafficStore?.append(data: data, direction: .bToA)
        bytesBtoA += data.count

        if backlogBtoA > hardLimit {
            droppedBtoA += data.count
            return
        }

        backlogBtoA += data.count
        do {
            try connA.send(data)
            backlogBtoA = max(0, backlogBtoA - data.count)
        } catch {
            droppedBtoA += data.count
            backlogBtoA = max(0, backlogBtoA - data.count)
        }
    }

    // MARK: - Disconnect Handling

    private func handleDisconnectA(error: Error?) {
        let msg = error?.localizedDescription ?? "Port A disconnected"
        switch state {
        case .errorB(let bMsg):
            state = .errorBoth(msg, bMsg)
        default:
            state = .errorA(msg)
        }
        addAlert(.error, "Port A disconnected: \(msg)")
    }

    private func handleDisconnectB(error: Error?) {
        let msg = error?.localizedDescription ?? "Port B disconnected"
        switch state {
        case .errorA(let aMsg):
            state = .errorBoth(aMsg, msg)
        default:
            state = .errorB(msg)
        }
        addAlert(.error, "Port B disconnected: \(msg)")
    }

    // MARK: - Config Validation

    func checkConfigMismatches() {
        guard let connA = connectionA, let connB = connectionB else { return }
        let cfgA = connA.config
        let cfgB = connB.config

        if cfgA.baudRate != cfgB.baudRate {
            addAlert(.warning, "Baud rate mismatch: A=\(cfgA.baudRate), B=\(cfgB.baudRate). Data may be garbled or throttled.")
        }
        if cfgA.dataBits != cfgB.dataBits || cfgA.parity != cfgB.parity {
            addAlert(.warning, "Data format mismatch: A=\(cfgA.dataBits.rawValue)\(cfgA.parity.rawValue.prefix(1))\(cfgA.stopBits.rawValue), B=\(cfgB.dataBits.rawValue)\(cfgB.parity.rawValue.prefix(1))\(cfgB.stopBits.rawValue)")
        }
        if !cfgA.flowControlCTS && !cfgA.flowControlXON && !cfgB.flowControlCTS && !cfgB.flowControlXON {
            addAlert(.info, "No flow control on either port. Data may be lost at high throughput.")
        }
    }

    // MARK: - Throughput Monitoring

    private func startThroughputMonitor() {
        throughputSamples.removeAll()
        throughputTimer?.invalidate()
        throughputTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            self?.sampleThroughput()
        }
    }

    private func sampleThroughput() {
        guard state == .routing else { return }
        let total = bytesAtoB + bytesBtoA
        throughputSamples.append(total)

        // Keep last 3 samples
        if throughputSamples.count > 3 {
            throughputSamples.removeFirst()
        }

        // Check for sustained >1MB/s over 2 consecutive intervals
        if throughputSamples.count >= 3 {
            let rate1 = throughputSamples[2] - throughputSamples[1]
            let rate0 = throughputSamples[1] - throughputSamples[0]
            if rate1 > 1_000_000 && rate0 > 1_000_000 && rate1 > rate0 {
                pauseRouting()
                addAlert(.error, "Possible feedback loop detected. Routing paused. Throughput: \(rate1) B/s and accelerating.")
            }
        }
    }

    // MARK: - Helpers

    private func addAlert(_ level: RouterAlert.AlertLevel, _ message: String) {
        let alert = RouterAlert(level: level, message: message)
        alerts.append(alert)
    }
}
