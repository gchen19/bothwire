import Foundation
import Combine

class SerialPortManager: ObservableObject {
    @Published var availablePorts: [String] = []

    static let defaultBaudRates = [
        300, 600, 1200, 1800, 2400, 3600, 4800, 7200, 9600,
        14400, 19200, 28800, 38400, 57600, 115200, 230400,
        460800, 921600
    ]

    private var timer: Timer?

    init() {
        refresh()
    }

    /// Scans /dev for serial port devices.
    func refresh() {
        let fm = FileManager.default
        do {
            let devContents = try fm.contentsOfDirectory(atPath: "/dev")
            availablePorts = devContents
                .filter { $0.hasPrefix("tty.") || $0.hasPrefix("cu.") }
                .sorted()
                .map { "/dev/\($0)" }
        } catch {
            availablePorts = []
        }
    }

    /// Starts polling for device changes every `interval` seconds.
    func startMonitoring(interval: TimeInterval = 3.0) {
        stopMonitoring()
        timer = Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { [weak self] _ in
            self?.refresh()
        }
    }

    func stopMonitoring() {
        timer?.invalidate()
        timer = nil
    }

    deinit {
        stopMonitoring()
    }
}
