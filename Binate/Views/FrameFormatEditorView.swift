import SwiftUI

/// Sheet for creating/editing a FrameFormat definition.
struct FrameFormatEditorView: View {
    @Environment(\.dismiss) private var dismiss

    @Binding var format: FrameFormat
    var onSave: (FrameFormat) -> Void

    @State private var startBytesText: String = ""

    init(format: Binding<FrameFormat>, onSave: @escaping (FrameFormat) -> Void) {
        self._format = format
        self.onSave = onSave
        _startBytesText = State(initialValue: format.wrappedValue.startBytes.map { String(format: "%02X", $0) }.joined(separator: " "))
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(format.name.isEmpty ? "New Frame Format" : "Edit Frame Format")
                .font(.headline)
                .padding()

            Divider()

            Form {
                Section("General") {
                    TextField("Name", text: $format.name)
                        .textFieldStyle(.roundedBorder)
                }

                Section("Start Bytes") {
                    TextField("Hex bytes (e.g., AA 55)", text: $startBytesText)
                        .textFieldStyle(.roundedBorder)
                        .onChange(of: startBytesText) { newValue in
                            format.startBytes = parseHexBytes(newValue)
                        }

                    Text("Space-separated hex bytes that mark the start of a frame.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }

                Section("Length Field") {
                    HStack {
                        Text("Offset")
                        Stepper(value: $format.lengthFieldOffset, in: 0...255) {
                            Text("\(format.lengthFieldOffset)")
                                .monospacedDigit()
                        }
                    }

                    Picker("Size", selection: $format.lengthFieldSize) {
                        Text("1 byte").tag(1)
                        Text("2 bytes").tag(2)
                    }

                    Toggle("Length includes header", isOn: $format.lengthIncludesHeader)

                    if format.lengthFieldSize == 2 {
                        Toggle("Big endian", isOn: $format.bigEndian)
                    }
                }

                Section("Checksum") {
                    Picker("Type", selection: $format.checksumType) {
                        ForEach(FrameFormat.ChecksumType.allCases, id: \.self) { type in
                            Text(type.rawValue.uppercased()).tag(type)
                        }
                    }
                }

                // Preview
                Section("Preview") {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Start: \(format.startBytes.map { String(format: "0x%02X", $0) }.joined(separator: " "))")
                            .font(.caption.monospaced())
                        Text("Length at offset \(format.lengthFieldOffset), \(format.lengthFieldSize) byte(s), \(format.bigEndian ? "big" : "little") endian")
                            .font(.caption.monospaced())
                        Text("Checksum: \(format.checksumType.rawValue)")
                            .font(.caption.monospaced())
                    }
                    .foregroundStyle(.secondary)
                }
            }
            .padding()

            Divider()

            HStack {
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Save") {
                    onSave(format)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(format.name.isEmpty || format.startBytes.isEmpty)
            }
            .padding()
        }
        .frame(width: 420)
    }

    private func parseHexBytes(_ text: String) -> [UInt8] {
        text.split(separator: " ")
            .compactMap { UInt8(String($0), radix: 16) }
    }
}
