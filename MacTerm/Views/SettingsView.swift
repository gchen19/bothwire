import SwiftUI

struct SettingsView: View {
    @ObservedObject var appearance = TerminalAppearance.shared
    @StateObject private var keyManager = SSHKeyManager()
    @StateObject private var decoderStore = DecoderStore()
    @State private var selectedThemeID: String?
    @State private var showGenerateKeySheet = false
    @State private var showImportKeyPanel = false
    @State private var showFrameFormatEditor = false
    @State private var showImportJSONPanel = false
    @State private var showImportProtoDictPanel = false
    @State private var showExportProtoDictPanel = false
    @State private var exportingProtoDict: ProtocolDictionaryDefinition?
    @State private var editingFrameFormat = FrameFormat.defaultFormat
    @State private var keyError: String?
    @State private var decoderError: String?

    private let availableFonts: [String] = {
        NSFontManager.shared.availableFontFamilies
            .filter { name in
                guard let font = NSFont(name: name, size: 14) else { return false }
                return font.isFixedPitch
            }
            .sorted()
    }()

    var body: some View {
        TabView {
            appearanceTab
                .tabItem {
                    Label("Appearance", systemImage: "paintbrush")
                }

            terminalTab
                .tabItem {
                    Label("Terminal", systemImage: "terminal")
                }

            sshTab
                .tabItem {
                    Label("SSH", systemImage: "key")
                }

            decodersTab
                .tabItem {
                    Label("Decoders", systemImage: "waveform.badge.magnifyingglass")
                }
        }
        .frame(width: 520, height: 520)
    }

    // MARK: - Appearance Tab

    private var appearanceTab: some View {
        Form {
            // Theme presets
            Section("Theme") {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 12) {
                        ForEach(TerminalAppearance.themes) { theme in
                            themePreview(theme)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }

            // Custom colors
            Section("Colors") {
                ColorPicker("Background", selection: $appearance.backgroundColor, supportsOpacity: false)
                ColorPicker("Default Text", selection: $appearance.defaultTextColor, supportsOpacity: false)
                ColorPicker("Cursor", selection: $appearance.cursorColor, supportsOpacity: false)
                ColorPicker("Selection", selection: $appearance.selectionColor, supportsOpacity: false)

                Text("ANSI color sequences from connected devices are always displayed correctly regardless of these settings.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            // Font
            Section("Font") {
                Picker("Family", selection: $appearance.fontName) {
                    ForEach(availableFonts, id: \.self) { name in
                        Text(name).tag(name)
                    }
                }

                HStack {
                    Text("Size")
                    Slider(value: $appearance.fontSize, in: 8...32, step: 1)
                    Text("\(Int(appearance.fontSize)) pt")
                        .monospacedDigit()
                        .frame(width: 44, alignment: .trailing)
                }
            }

            // Preview
            Section("Preview") {
                preview
            }
        }
        .formStyle(.grouped)
        .padding()
    }

    // MARK: - Terminal Tab

    private var terminalTab: some View {
        Form {
            Section("Input") {
                Toggle("Local Echo", isOn: $appearance.localEcho)
                Text("When enabled, typed characters are displayed locally in addition to being sent. Useful for serial connections that don't echo back.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Section("Serial") {
                Picker("Line Ending", selection: $appearance.serialLineEnding) {
                    ForEach(TerminalAppearance.LineEnding.allCases) { ending in
                        Text(ending.rawValue).tag(ending)
                    }
                }
                Text("Line ending sent when you press Return in a serial session.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Section("Scrollback") {
                TextField("Lines", value: $appearance.scrollbackLines, format: .number)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 120)
                Text("Number of lines kept in the terminal scrollback buffer (default 10000).")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .padding()
    }

    // MARK: - SSH Tab

    private var sshTab: some View {
        Form {
            Section("SSH Keys (~/.ssh/)") {
                if keyManager.keys.isEmpty {
                    Text("No SSH keys found in ~/.ssh/")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(keyManager.keys) { key in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(key.filename)
                                    .fontWeight(.medium)
                                Text("\(key.type) \(key.bits)-bit")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                Text(key.fingerprint)
                                    .font(.caption2)
                                    .foregroundStyle(.tertiary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            Spacer()
                        }
                        .contextMenu {
                            Button("Delete Key", role: .destructive) {
                                keyManager.deleteKey(key)
                            }
                        }
                    }
                }
            }

            Section {
                HStack {
                    Button("Generate New Key...") {
                        showGenerateKeySheet = true
                    }
                    Button("Import Key...") {
                        showImportKeyPanel = true
                    }
                    Spacer()
                    Button("Refresh") {
                        keyManager.refresh()
                    }
                }
            }
        }
        .formStyle(.grouped)
        .padding()
        .sheet(isPresented: $showGenerateKeySheet) {
            GenerateKeySheet(keyManager: keyManager, errorMessage: $keyError)
        }
        .fileImporter(isPresented: $showImportKeyPanel, allowedContentTypes: [.data]) { result in
            if case .success(let url) = result {
                do {
                    try keyManager.importKey(from: url)
                } catch {
                    keyError = error.localizedDescription
                }
            }
        }
        .alert("SSH Key Error", isPresented: .init(
            get: { keyError != nil },
            set: { if !$0 { keyError = nil } }
        )) {
            Button("OK") { keyError = nil }
        } message: {
            Text(keyError ?? "")
        }
    }

    // MARK: - Decoders Tab

    private var decodersTab: some View {
        Form {
            Section("Built-in Decoders") {
                decoderRow(id: "at-commands", name: "AT Commands",
                          description: "Classifies modem AT commands, OK/ERROR responses, and URCs")
                decoderRow(id: "nmea-0183", name: "NMEA 0183",
                          description: "Parses GPS NMEA sentences with checksum validation")
                decoderRow(id: "modbus-rtu", name: "Modbus RTU",
                          description: "Passive decoding of binary Modbus RTU frames with CRC16 validation")
                decoderRow(id: "modbus-ascii", name: "Modbus ASCII",
                          description: "Passive decoding of text Modbus ASCII frames with LRC validation")
            }

            Section("Frame Decoders") {
                if decoderStore.frameFormats.isEmpty {
                    Text("No frame formats defined")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(decoderStore.frameFormats) { format in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(format.name).fontWeight(.medium)
                                Text("Start: \(format.startBytes.map { String(format: "0x%02X", $0) }.joined(separator: " ")), \(format.checksumType.rawValue) checksum")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        .contextMenu {
                            Button("Edit") {
                                editingFrameFormat = format
                                showFrameFormatEditor = true
                            }
                            Button("Delete", role: .destructive) {
                                decoderStore.deleteFrameFormat(format)
                            }
                        }
                    }
                }

                Button("Add Frame Format...") {
                    editingFrameFormat = FrameFormat(name: "", startBytes: [], lengthFieldOffset: 2,
                                                     lengthFieldSize: 1, lengthIncludesHeader: false,
                                                     bigEndian: true, checksumType: .none)
                    showFrameFormatEditor = true
                }
            }

            Section("JSON Plugin Decoders") {
                if decoderStore.jsonDefinitions.isEmpty {
                    Text("No JSON decoders loaded")
                        .foregroundStyle(.secondary)
                    Text("Place .json decoder files in ~/Library/Application Support/MacTerm/decoders/")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(decoderStore.jsonDefinitions) { definition in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(definition.name).fontWeight(.medium)
                                Text("\(definition.rules.count) rules")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        .contextMenu {
                            Button("Delete", role: .destructive) {
                                decoderStore.deleteJSONDecoder(definition)
                            }
                        }
                    }
                }

                Button("Import JSON Decoder...") {
                    showImportJSONPanel = true
                }
            }

            Section("Protocol Dictionaries") {
                if decoderStore.protocolDictionaries.isEmpty {
                    Text("No protocol dictionaries loaded")
                        .foregroundStyle(.secondary)
                    Text("Import JSON dictionary files with protocol-specific message definitions.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(decoderStore.protocolDictionaries) { definition in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(definition.name).fontWeight(.medium)
                                HStack(spacing: 8) {
                                    Text("\(definition.messageTypes.count) message types")
                                    if let vendor = definition.vendor {
                                        Text(vendor)
                                            .foregroundStyle(.tertiary)
                                    }
                                }
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        .contextMenu {
                            Button("Export...") {
                                exportingProtoDict = definition
                                showExportProtoDictPanel = true
                            }
                            Button("Delete", role: .destructive) {
                                decoderStore.deleteProtocolDictionary(definition)
                            }
                        }
                    }
                }

                Button("Import Protocol Dictionary...") {
                    showImportProtoDictPanel = true
                }
            }
        }
        .formStyle(.grouped)
        .padding()
        .sheet(isPresented: $showFrameFormatEditor) {
            FrameFormatEditorView(format: $editingFrameFormat) { format in
                decoderStore.saveFrameFormat(format)
            }
        }
        .fileImporter(isPresented: $showImportJSONPanel, allowedContentTypes: [.json]) { result in
            if case .success(let url) = result {
                do {
                    try decoderStore.importJSONDecoder(from: url)
                } catch {
                    decoderError = error.localizedDescription
                }
            }
        }
        .fileImporter(isPresented: $showImportProtoDictPanel, allowedContentTypes: [.json]) { result in
            if case .success(let url) = result {
                do {
                    try decoderStore.importProtocolDictionary(from: url)
                } catch {
                    decoderError = error.localizedDescription
                }
            }
        }
        .fileExporter(isPresented: $showExportProtoDictPanel,
                      document: exportingProtoDict.map { ProtocolDictionaryDocument(definition: $0) },
                      contentType: .json,
                      defaultFilename: exportingProtoDict?.name.replacingOccurrences(of: " ", with: "-").lowercased().appending(".json")) { result in
            if case .failure(let error) = result {
                decoderError = error.localizedDescription
            }
            exportingProtoDict = nil
        }
        .alert("Decoder Error", isPresented: .init(
            get: { decoderError != nil },
            set: { if !$0 { decoderError = nil } }
        )) {
            Button("OK") { decoderError = nil }
        } message: {
            Text(decoderError ?? "")
        }
    }

    private func decoderRow(id: String, name: String, description: String) -> some View {
        let config = decoderStore.config(for: id)
        return VStack(alignment: .leading, spacing: 4) {
            Toggle(name, isOn: Binding(
                get: { config.enabled },
                set: { newValue in
                    var updated = config
                    updated.enabled = newValue
                    decoderStore.updateConfig(updated)
                }
            ))
            Text(description)
                .font(.caption)
                .foregroundStyle(.secondary)
            if config.enabled {
                Toggle("ANSI Color Injection", isOn: Binding(
                    get: { config.ansiInjectionEnabled },
                    set: { newValue in
                        var updated = config
                        updated.ansiInjectionEnabled = newValue
                        decoderStore.updateConfig(updated)
                    }
                ))
                .font(.caption)
                .padding(.leading, 16)
            }
        }
    }

    // MARK: - Theme Preview Tile

    private func themePreview(_ theme: TerminalAppearance.Theme) -> some View {
        Button {
            appearance.applyTheme(theme)
            selectedThemeID = theme.id
        } label: {
            VStack(spacing: 4) {
                RoundedRectangle(cornerRadius: 6)
                    .fill(theme.background)
                    .frame(width: 80, height: 50)
                    .overlay {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("$ ls")
                                .foregroundStyle(theme.foreground)
                            Text("file.txt")
                                .foregroundStyle(theme.cursor)
                        }
                        .font(.system(size: 10, design: .monospaced))
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(selectedThemeID == theme.id ? Color.accentColor : .clear, lineWidth: 2)
                    )
                Text(theme.name)
                    .font(.caption2)
            }
        }
        .buttonStyle(.plain)
    }

    // MARK: - Live Preview

    private var preview: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 6)
                .fill(appearance.backgroundColor)
            VStack(alignment: .leading, spacing: 3) {
                Text("$ echo \"Hello, MacTerm!\"")
                    .foregroundStyle(appearance.defaultTextColor)
                Text("Hello, MacTerm!")
                    .foregroundStyle(appearance.defaultTextColor)
                HStack(spacing: 0) {
                    Text("$ ")
                        .foregroundStyle(appearance.defaultTextColor)
                    RoundedRectangle(cornerRadius: 1)
                        .fill(appearance.cursorColor)
                        .frame(width: appearance.fontSize * 0.6, height: appearance.fontSize * 1.2)
                }
            }
            .font(.custom(appearance.fontName, size: appearance.fontSize, relativeTo: .body))
            .padding(10)
        }
        .frame(height: 90)
    }
}

// MARK: - Generate Key Sheet

struct GenerateKeySheet: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var keyManager: SSHKeyManager
    @Binding var errorMessage: String?

    @State private var keyType = "ed25519"
    @State private var filename = ""
    @State private var comment = ""
    @State private var passphrase = ""

    private let keyTypes = ["ed25519", "rsa", "ecdsa"]

    var body: some View {
        VStack(spacing: 0) {
            Text("Generate SSH Key")
                .font(.headline)
                .padding()

            Divider()

            Form {
                Picker("Type", selection: $keyType) {
                    ForEach(keyTypes, id: \.self) { type in
                        Text(type.uppercased()).tag(type)
                    }
                }

                TextField("Filename", text: $filename, prompt: Text("e.g., id_ed25519_mykey"))
                    .textFieldStyle(.roundedBorder)

                TextField("Comment", text: $comment, prompt: Text("optional"))
                    .textFieldStyle(.roundedBorder)

                SecureField("Passphrase", text: $passphrase, prompt: Text("optional"))
                    .textFieldStyle(.roundedBorder)
            }
            .padding()

            Divider()

            HStack {
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Generate") { generate() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(filename.isEmpty)
            }
            .padding()
        }
        .frame(width: 380)
    }

    private func generate() {
        do {
            try keyManager.generateKey(
                type: keyType,
                filename: filename,
                comment: comment,
                passphrase: passphrase
            )
            dismiss()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}

// MARK: - Protocol Dictionary Document (for export)

import UniformTypeIdentifiers

struct ProtocolDictionaryDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.json] }

    let definition: ProtocolDictionaryDefinition

    init(definition: ProtocolDictionaryDefinition) {
        self.definition = definition
    }

    init(configuration: ReadConfiguration) throws {
        guard let data = configuration.file.regularFileContents else {
            throw CocoaError(.fileReadCorruptFile)
        }
        self.definition = try JSONDecoder().decode(ProtocolDictionaryDefinition.self, from: data)
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(definition)
        return FileWrapper(regularFileWithContents: data)
    }
}
