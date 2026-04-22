import SwiftUI

/// Side-by-side serial config fields for the Router tab in ConnectionSheet.
struct RouterConnectionFields: View {
    @ObservedObject var portManager: SerialPortManager
    @Binding var routerConfig: RouterConfig

    @State private var showAdvancedA = false
    @State private var showAdvancedB = false

    var body: some View {
        Group {
            if portManager.availablePorts.count < 2 {
                HStack {
                    Label("Router requires at least 2 serial ports. Connect devices and refresh.",
                          systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .font(.caption)
                    Spacer()
                    Button {
                        portManager.refresh()
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                    .help("Refresh ports")
                }
            } else {
                portFields

                // Mismatch warnings
                if routerConfig.configA.baudRate != routerConfig.configB.baudRate {
                    Label("Baud rate mismatch — data may be garbled or throttled",
                          systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                        .font(.caption)
                }

                if routerConfig.portA == routerConfig.portB && !routerConfig.portA.isEmpty {
                    Label("Ports must be different",
                          systemImage: "xmark.circle")
                        .foregroundStyle(.red)
                        .font(.caption)
                }

                Toggle("Start routing automatically on connect", isOn: $routerConfig.autoStart)
                    .font(.caption)
            }
        }
    }

    @ViewBuilder
    private var portFields: some View {
        // Port A
        Section {
            Picker("Port", selection: $routerConfig.portA) {
                Text("Select...").tag("")
                ForEach(portManager.availablePorts, id: \.self) { port in
                    Text(port).tag(port)
                }
            }

            baudRatePicker(selection: $routerConfig.configA.baudRate)

            if showAdvancedA {
                advancedFields(config: $routerConfig.configA)
            }
        } header: {
            HStack {
                Text("Port A")
                    .font(.headline)
                Spacer()
                Button {
                    withAnimation { showAdvancedA.toggle() }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: showAdvancedA ? "chevron.down" : "chevron.right")
                            .font(.caption2.weight(.bold))
                            .frame(width: 10)
                        Text("Advanced")
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }

        // Port B
        Section {
            Picker("Port", selection: $routerConfig.portB) {
                Text("Select...").tag("")
                ForEach(portManager.availablePorts, id: \.self) { port in
                    Text(port).tag(port)
                }
            }

            baudRatePicker(selection: $routerConfig.configB.baudRate)

            if showAdvancedB {
                advancedFields(config: $routerConfig.configB)
            }
        } header: {
            HStack {
                Text("Port B")
                    .font(.headline)
                Spacer()
                Button {
                    withAnimation { showAdvancedB.toggle() }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: showAdvancedB ? "chevron.down" : "chevron.right")
                            .font(.caption2.weight(.bold))
                            .frame(width: 10)
                        Text("Advanced")
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    // MARK: - Reusable Fields

    private func baudRatePicker(selection: Binding<Int>) -> some View {
        Picker("Baud Rate", selection: selection) {
            ForEach(SerialPortManager.defaultBaudRates, id: \.self) { rate in
                Text(String(rate)).tag(rate)
            }
        }
    }

    @ViewBuilder
    private func advancedFields(config: Binding<SerialPortConfig>) -> some View {
        Picker("Data Bits", selection: config.dataBits) {
            ForEach(SerialPortConfig.DataBits.allCases) { bits in
                Text("\(bits.rawValue)").tag(bits)
            }
        }

        Picker("Stop Bits", selection: config.stopBits) {
            ForEach(SerialPortConfig.StopBits.allCases) { bits in
                Text(bits.rawValue).tag(bits)
            }
        }

        Picker("Parity", selection: config.parity) {
            ForEach(SerialPortConfig.Parity.allCases) { p in
                Text(p.rawValue).tag(p)
            }
        }

        Toggle("CTS (Hardware)", isOn: config.flowControlCTS)
        Toggle("XON/XOFF (Software)", isOn: config.flowControlXON)
    }
}
