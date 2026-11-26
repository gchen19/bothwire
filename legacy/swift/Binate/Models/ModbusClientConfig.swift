import Foundation

/// Transport type for Modbus Client connections.
enum ModbusTransportType: String, CaseIterable, Identifiable, Codable {
    case serialRTU = "Serial RTU"
    case serialASCII = "Serial ASCII"
    case tcp = "Modbus TCP"

    var id: String { rawValue }

    var systemImage: String {
        switch self {
        case .serialRTU, .serialASCII: return "cable.connector"
        case .tcp: return "network"
        }
    }
}

/// Configuration for a Modbus Client session.
struct ModbusClientConfig: Hashable {
    var transportType: ModbusTransportType = .serialRTU

    // Serial settings (for RTU and ASCII)
    var serialPort: String = ""
    var serialConfig: SerialPortConfig = SerialPortConfig()

    // TCP settings
    var tcpHost: String = ""
    var tcpPort: UInt16 = 502

    // Modbus settings
    var unitID: UInt8 = 1
    var timeout: TimeInterval = 1.0
    var retries: Int = 0
}
