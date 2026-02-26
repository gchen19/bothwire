import Foundation

/// Configuration for a router session that bridges two serial connections.
struct RouterConfig: Hashable {
    var portA: String = ""
    var configA: SerialPortConfig = SerialPortConfig()
    var portB: String = ""
    var configB: SerialPortConfig = SerialPortConfig()
    var autoStart: Bool = false
}
