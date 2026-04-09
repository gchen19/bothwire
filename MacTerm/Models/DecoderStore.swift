import Foundation
#if canImport(Combine)
import Combine
#endif

// MARK: - Decoder Configuration

/// Per-decoder configuration (enabled state, ANSI injection toggle).
struct DecoderConfig: Identifiable, Codable, Hashable {
    var id: String  // matches decoder's decoderID
    var enabled: Bool
    var ansiInjectionEnabled: Bool

    init(id: String, enabled: Bool = true, ansiInjectionEnabled: Bool = false) {
        self.id = id
        self.enabled = enabled
        self.ansiInjectionEnabled = ansiInjectionEnabled
    }
}

// MARK: - Decoder Store

/// Registry of all decoders (built-in + user plugins).
/// Persists decoder configurations and user-defined frame formats.
/// Loads JSON decoder definitions from `~/Library/Application Support/MacTerm/decoders/`.
class DecoderStore: ObservableObject {
    @Published var configs: [DecoderConfig] = []
    @Published var frameFormats: [FrameFormat] = []
    @Published var jsonDefinitions: [JSONDecoderDefinition] = []
    @Published var protocolDictionaries: [ProtocolDictionaryDefinition] = []

    private let fileURL: URL
    private let decodersDir: URL

    init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let appDir = appSupport.appendingPathComponent("MacTerm", isDirectory: true)
        try? FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        self.fileURL = appDir.appendingPathComponent("decoders.json")
        self.decodersDir = appDir.appendingPathComponent("decoders", isDirectory: true)
        try? FileManager.default.createDirectory(at: decodersDir, withIntermediateDirectories: true)
        load()
    }

    /// Test-friendly initializer.
    init(fileURL: URL, decodersDir: URL) {
        self.fileURL = fileURL
        self.decodersDir = decodersDir
        try? FileManager.default.createDirectory(at: decodersDir, withIntermediateDirectories: true)
        load()
    }

    // MARK: - Built-in Decoder IDs

    static let builtInDecoderIDs = ["at-commands", "nmea-0183", "modbus-rtu", "modbus-ascii"]

    // MARK: - Configuration

    func config(for decoderID: String) -> DecoderConfig {
        if let existing = configs.first(where: { $0.id == decoderID }) {
            return existing
        }
        // Return default config
        return DecoderConfig(id: decoderID, enabled: false, ansiInjectionEnabled: false)
    }

    func updateConfig(_ config: DecoderConfig) {
        if let index = configs.firstIndex(where: { $0.id == config.id }) {
            configs[index] = config
        } else {
            configs.append(config)
        }
        persist()
    }

    // MARK: - Frame Formats

    func saveFrameFormat(_ format: FrameFormat) {
        if let index = frameFormats.firstIndex(where: { $0.id == format.id }) {
            frameFormats[index] = format
        } else {
            frameFormats.append(format)
        }
        persist()
    }

    func deleteFrameFormat(_ format: FrameFormat) {
        frameFormats.removeAll { $0.id == format.id }
        configs.removeAll { $0.id == "frame-\(format.id.uuidString)" }
        persist()
    }

    // MARK: - JSON Definitions

    func importJSONDecoder(from url: URL) throws {
        let definition = try JSONPluginDecoder.loadDefinition(from: url)

        // Copy file to decoders directory
        let destURL = decodersDir.appendingPathComponent(url.lastPathComponent)
        if FileManager.default.fileExists(atPath: destURL.path) {
            try FileManager.default.removeItem(at: destURL)
        }
        try FileManager.default.copyItem(at: url, to: destURL)

        // Add to list if not duplicate
        if !jsonDefinitions.contains(where: { $0.name == definition.name }) {
            jsonDefinitions.append(definition)
        }
        persist()
    }

    func deleteJSONDecoder(_ definition: JSONDecoderDefinition) {
        jsonDefinitions.removeAll { $0.id == definition.id }
        configs.removeAll { $0.id == "json-\(definition.id.uuidString)" }

        // Try to remove the file
        let files = (try? FileManager.default.contentsOfDirectory(at: decodersDir, includingPropertiesForKeys: nil)) ?? []
        for file in files {
            if let loaded = try? JSONPluginDecoder.loadDefinition(from: file), loaded.name == definition.name {
                try? FileManager.default.removeItem(at: file)
            }
        }
        persist()
    }

    /// Export a JSON decoder definition to a URL.
    func exportJSONDecoder(_ definition: JSONDecoderDefinition, to url: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(definition)
        try data.write(to: url, options: .atomic)
    }

    // MARK: - Protocol Dictionaries

    func importProtocolDictionary(from url: URL) throws {
        let definition = try ProtocolDictionaryDecoder.loadDefinition(from: url)

        // Copy file to decoders directory
        let destURL = decodersDir.appendingPathComponent(url.lastPathComponent)
        if FileManager.default.fileExists(atPath: destURL.path) {
            try FileManager.default.removeItem(at: destURL)
        }
        try FileManager.default.copyItem(at: url, to: destURL)

        // Add to list if not duplicate
        if !protocolDictionaries.contains(where: { $0.name == definition.name }) {
            protocolDictionaries.append(definition)
        }
        persist()
    }

    func deleteProtocolDictionary(_ definition: ProtocolDictionaryDefinition) {
        protocolDictionaries.removeAll { $0.id == definition.id }
        configs.removeAll { $0.id == "proto-dict-\(definition.id.uuidString)" }

        // Try to remove the file
        let files = (try? FileManager.default.contentsOfDirectory(at: decodersDir, includingPropertiesForKeys: nil)) ?? []
        for file in files {
            if let loaded = try? ProtocolDictionaryDecoder.loadDefinition(from: file), loaded.name == definition.name {
                try? FileManager.default.removeItem(at: file)
            }
        }
        persist()
    }

    /// Export a protocol dictionary definition to a URL.
    func exportProtocolDictionary(_ definition: ProtocolDictionaryDefinition, to url: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(definition)
        try data.write(to: url, options: .atomic)
    }

    // MARK: - Build All Decoders

    /// Creates all configured decoder instances (built-in + frame + JSON).
    func buildDecoders() -> [ProtocolDecoderType] {
        var decoders: [ProtocolDecoderType] = []

        // Built-in: AT Commands
        decoders.append(ATCommandDecoder())

        // Built-in: NMEA
        decoders.append(NMEADecoder())

        // Built-in: Modbus
        decoders.append(ModbusRTUDecoder())
        decoders.append(ModbusASCIIDecoder())

        // Frame decoders
        for format in frameFormats {
            decoders.append(FrameDecoder(format: format))
        }

        // JSON plugin decoders
        for definition in jsonDefinitions {
            decoders.append(JSONPluginDecoder(definition: definition))
        }

        // Protocol dictionary decoders
        for definition in protocolDictionaries {
            decoders.append(ProtocolDictionaryDecoder(definition: definition))
        }

        // Also load any .json files in the decoders directory not yet loaded
        loadJSONFiles()
        let knownJSONNames = Set(jsonDefinitions.map(\.name))
        let knownDictNames = Set(protocolDictionaries.map(\.name))
        let loadedFromDir = loadedJSONFromDirectory()
        for def in loadedFromDir where !knownJSONNames.contains(def.name) {
            decoders.append(JSONPluginDecoder(definition: def))
        }
        let loadedDictsFromDir = loadedProtocolDictionariesFromDirectory()
        for def in loadedDictsFromDir where !knownDictNames.contains(def.name) {
            decoders.append(ProtocolDictionaryDecoder(definition: def))
        }

        return decoders
    }

    // MARK: - Persistence

    private struct StoredData: Codable {
        var configs: [DecoderConfig]
        var frameFormats: [FrameFormat]
        var jsonDefinitions: [JSONDecoderDefinition]
        var protocolDictionaries: [ProtocolDictionaryDefinition]?
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            loadJSONFiles()
            return
        }
        do {
            let data = try Data(contentsOf: fileURL)
            let stored = try JSONDecoder().decode(StoredData.self, from: data)
            configs = stored.configs
            frameFormats = stored.frameFormats
            jsonDefinitions = stored.jsonDefinitions
            protocolDictionaries = stored.protocolDictionaries ?? []
        } catch {
            print("Failed to load decoder configs: \(error)")
        }
        loadJSONFiles()
    }

    private func persist() {
        do {
            let stored = StoredData(
                configs: configs,
                frameFormats: frameFormats,
                jsonDefinitions: jsonDefinitions,
                protocolDictionaries: protocolDictionaries
            )
            let data = try JSONEncoder().encode(stored)
            try data.write(to: fileURL, options: .atomic)
        } catch {
            print("Failed to save decoder configs: \(error)")
        }
    }

    private func loadJSONFiles() {
        guard let files = try? FileManager.default.contentsOfDirectory(at: decodersDir, includingPropertiesForKeys: nil) else { return }
        let jsonFiles = files.filter { $0.pathExtension == "json" }

        for file in jsonFiles {
            // Peek at the "type" field to route to the right loader
            if let data = try? Data(contentsOf: file),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let type = obj["type"] as? String,
               (type == "protocol-dictionary" || type == "at-dictionary") {
                if let def = try? ProtocolDictionaryDecoder.loadDefinition(from: file) {
                    if !protocolDictionaries.contains(where: { $0.name == def.name }) {
                        protocolDictionaries.append(def)
                    }
                }
            } else {
                if let def = try? JSONPluginDecoder.loadDefinition(from: file) {
                    if !jsonDefinitions.contains(where: { $0.name == def.name }) {
                        jsonDefinitions.append(def)
                    }
                }
            }
        }
    }

    private func loadedJSONFromDirectory() -> [JSONDecoderDefinition] {
        guard let files = try? FileManager.default.contentsOfDirectory(at: decodersDir, includingPropertiesForKeys: nil) else { return [] }
        return files
            .filter { $0.pathExtension == "json" }
            .filter { file in
                // Exclude protocol dictionary files
                guard let data = try? Data(contentsOf: file),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let type = obj["type"] as? String else { return true }
                return type != "protocol-dictionary" && type != "at-dictionary"
            }
            .compactMap { try? JSONPluginDecoder.loadDefinition(from: $0) }
    }

    private func loadedProtocolDictionariesFromDirectory() -> [ProtocolDictionaryDefinition] {
        guard let files = try? FileManager.default.contentsOfDirectory(at: decodersDir, includingPropertiesForKeys: nil) else { return [] }
        return files
            .filter { $0.pathExtension == "json" }
            .compactMap { try? ProtocolDictionaryDecoder.loadDefinition(from: $0) }
    }
}
