import SwiftUI

/// Identifiable wrapper for presenting the simulator sheet.
private struct SimulatorTarget: Identifiable {
    let id: String      // decoder ID
    let name: String    // decoder display name
}

/// Popover/sheet for per-session decoder configuration.
/// Enable/disable each decoder, toggle ANSI injection per decoder.
struct DecoderSettingsView: View {
    @ObservedObject var store: DecoderStore
    var onChanged: (() -> Void)?

    @State private var simulatorTarget: SimulatorTarget?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Protocol Decoders")
                .font(.headline)

            // Built-in decoders
            Section {
                decoderToggle(id: "at-commands", name: "AT Commands", description: "Modem AT command/response classification")
                decoderToggle(id: "nmea-0183", name: "NMEA 0183", description: "GPS NMEA sentence parsing")
                decoderToggle(id: "modbus-rtu", name: "Modbus RTU", description: "Binary Modbus RTU frame decoding with CRC16")
                decoderToggle(id: "modbus-ascii", name: "Modbus ASCII", description: "Text-mode Modbus ASCII frame decoding with LRC")
            } header: {
                Text("Built-in")
                    .font(.subheadline.bold())
                    .foregroundStyle(.secondary)
            }

            // Frame decoders
            if !store.frameFormats.isEmpty {
                Section {
                    ForEach(store.frameFormats) { format in
                        decoderToggle(
                            id: "frame-\(format.id.uuidString)",
                            name: "Frame: \(format.name)",
                            description: "Start: \(format.startBytes.map { String(format: "0x%02X", $0) }.joined(separator: " "))"
                        )
                    }
                } header: {
                    Text("Frame Decoders")
                        .font(.subheadline.bold())
                        .foregroundStyle(.secondary)
                }
            }

            // JSON plugin decoders
            if !store.jsonDefinitions.isEmpty {
                Section {
                    ForEach(store.jsonDefinitions) { definition in
                        decoderToggle(
                            id: "json-\(definition.id.uuidString)",
                            name: definition.name,
                            description: definition.description ?? "User-defined decoder"
                        )
                    }
                } header: {
                    Text("JSON Plugins")
                        .font(.subheadline.bold())
                        .foregroundStyle(.secondary)
                }
            }

            // Protocol dictionary decoders
            if !store.protocolDictionaries.isEmpty {
                Section {
                    ForEach(store.protocolDictionaries) { definition in
                        decoderToggle(
                            id: "proto-dict-\(definition.id.uuidString)",
                            name: definition.name,
                            description: {
                                var desc = definition.description ?? "Protocol dictionary"
                                if let vendor = definition.vendor {
                                    desc += " (\(vendor))"
                                }
                                return desc
                            }()
                        )
                    }
                } header: {
                    Text("Protocol Dictionaries")
                        .font(.subheadline.bold())
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding()
        .frame(width: 350)
        .sheet(item: $simulatorTarget) { target in
            DecoderSimulatorView(
                decoderID: target.id,
                decoderName: target.name,
                store: store
            )
        }
    }

    private func decoderToggle(id: String, name: String, description: String) -> some View {
        let config = store.config(for: id)

        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Toggle(name, isOn: Binding(
                    get: { config.enabled },
                    set: { newValue in
                        var updated = config
                        updated.enabled = newValue
                        store.updateConfig(updated)
                        onChanged?()
                    }
                ))
                .toggleStyle(.checkbox)

                Spacer()

                Button("Try It") {
                    simulatorTarget = SimulatorTarget(id: id, name: name)
                }
                .controlSize(.small)
            }

            Text(description)
                .font(.caption)
                .foregroundStyle(.secondary)

            if config.enabled {
                Toggle("ANSI Color Injection", isOn: Binding(
                    get: { config.ansiInjectionEnabled },
                    set: { newValue in
                        var updated = config
                        updated.ansiInjectionEnabled = newValue
                        store.updateConfig(updated)
                        onChanged?()
                    }
                ))
                .toggleStyle(.checkbox)
                .font(.caption)
                .padding(.leading, 16)
            }
        }
        .padding(.vertical, 2)
    }
}
