import Foundation
#if canImport(Combine)
import Combine
#endif
import IOKit
import IOKit.serial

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

    // MARK: - Port Info via IOKit

    struct PortInfo {
        var inputDriverName: String?
        var outputDriverName: String?
        var ratedSpeed: Int?
        var maximumSpeed: Int?
    }

    /// Queries IOKit for serial port properties (driver name, rated/max speed).
    static func portInfo(for portPath: String) -> PortInfo? {
        var info = PortInfo()

        // Find matching IOKit serial service
        let matchingDict = IOServiceMatching(kIOSerialBSDServiceValue) as NSMutableDictionary
        matchingDict[kIOSerialBSDTypeKey as String] = kIOSerialBSDAllTypes

        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, matchingDict, &iterator) == KERN_SUCCESS else {
            return nil
        }
        defer { IOObjectRelease(iterator) }

        var service = IOIteratorNext(iterator)
        while service != 0 {
            defer {
                IOObjectRelease(service)
                service = IOIteratorNext(iterator)
            }

            // Check if this service matches our port path
            let calloutPath = IORegistryEntryCreateCFProperty(service, kIOCalloutDeviceKey as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? String
            let dialinPath = IORegistryEntryCreateCFProperty(service, kIODialinDeviceKey as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? String

            guard calloutPath == portPath || dialinPath == portPath else {
                continue
            }

            // Walk this service and its parents, collecting all properties
            var current = service
            IOObjectRetain(current)

            for _ in 0..<8 {
                var propsRef: Unmanaged<CFMutableDictionary>?
                if IORegistryEntryCreateCFProperties(current, &propsRef, kCFAllocatorDefault, 0) == KERN_SUCCESS,
                   let props = propsRef?.takeRetainedValue() as? [String: Any] {

                    if info.inputDriverName == nil, let name = props["IOTTYBaseName"] as? String {
                        info.inputDriverName = name
                    }
                    if info.inputDriverName == nil, let name = props["IOTTYDevice"] as? String {
                        info.inputDriverName = name
                    }
                    if info.maximumSpeed == nil, let speed = props["IOMaximumSpeed"] as? Int {
                        info.maximumSpeed = speed
                    }
                    // Some USB serial drivers use different keys
                    if info.maximumSpeed == nil, let speed = props["MaxSpeed"] as? Int {
                        info.maximumSpeed = speed
                    }
                }

                var parent: io_registry_entry_t = 0
                if IORegistryEntryGetParentEntry(current, kIOServicePlane, &parent) == KERN_SUCCESS {
                    IOObjectRelease(current)
                    current = parent
                } else {
                    break
                }
            }
            IOObjectRelease(current)

            // Use termios to get the port's current configured speed as "rated speed"
            let fd = open(portPath, O_RDWR | O_NOCTTY | O_NONBLOCK)
            if fd >= 0 {
                var tty = termios()
                if tcgetattr(fd, &tty) == 0 {
                    let currentSpeed = cfgetospeed(&tty)
                    if currentSpeed > 0 {
                        info.ratedSpeed = Int(currentSpeed)
                    }
                }
                close(fd)
            }

            info.outputDriverName = info.inputDriverName
            return info
        }

        return nil
    }
}
