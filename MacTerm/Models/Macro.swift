import Foundation
#if canImport(Combine)
import Combine
#endif

/// The type of data a macro action sends.
enum MacroActionType: String, Codable, Hashable {
    case text
    case file
}

/// A single action in a macro sequence.
struct MacroAction: Identifiable, Hashable {
    var id = UUID()
    var text: String
    var delayMs: Int = 100
    var type: MacroActionType = .text
    var filePath: String?
    var fileBookmark: Data?
}

extension MacroAction: Codable {
    private enum CodingKeys: String, CodingKey {
        case id, text, delayMs, type, filePath, fileBookmark
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(UUID.self, forKey: .id)
        text = try c.decode(String.self, forKey: .text)
        delayMs = try c.decodeIfPresent(Int.self, forKey: .delayMs) ?? 100
        type = try c.decodeIfPresent(MacroActionType.self, forKey: .type) ?? .text
        filePath = try c.decodeIfPresent(String.self, forKey: .filePath)
        fileBookmark = try c.decodeIfPresent(Data.self, forKey: .fileBookmark)
    }
}

/// A named sequence of actions that can be executed against a session.
struct Macro: Identifiable, Codable, Hashable {
    var id = UUID()
    var name: String
    var actions: [MacroAction]
    var shortcutNumber: Int?  // 1–9 for Cmd+1–9, nil for no shortcut
}

// MARK: - Import/Export

enum MacroImportError: LocalizedError {
    case fileUnreadable(String)
    case invalidJSON(underlying: String)
    case invalidStructure(String)
    case noValidMacros([String])

    var errorDescription: String? {
        switch self {
        case .fileUnreadable(let path):
            return "Cannot read file: \(path)"
        case .invalidJSON(let underlying):
            return "Invalid JSON: \(underlying)"
        case .invalidStructure(let detail):
            return "Invalid macro structure: \(detail)"
        case .noValidMacros(let issues):
            return "No valid macros found:\n" + issues.joined(separator: "\n")
        }
    }
}

struct MacroParseResult {
    let macros: [Macro]
    let warnings: [String]
}

enum MacroImportMode {
    case skip
    case replace
    case replaceAll
}

struct MacroImportResult {
    let imported: [Macro]
    let replaced: [String]
    let skipped: [String]
    let warnings: [String]
}

/// Persists macros to disk as JSON. Same pattern as ProfileStore.
class MacroStore: ObservableObject {
    @Published var macros: [Macro] = []

    private let fileURL: URL

    init() {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        let appDir = appSupport.appendingPathComponent("MacTerm", isDirectory: true)
        try? FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        self.fileURL = appDir.appendingPathComponent("macros.json")
        load()
    }

    init(fileURL: URL) {
        self.fileURL = fileURL
        load()
    }

    func save(_ macro: Macro) {
        // Clear any conflicting shortcut assignment
        if let num = macro.shortcutNumber {
            for i in macros.indices where macros[i].id != macro.id && macros[i].shortcutNumber == num {
                macros[i].shortcutNumber = nil
            }
        }

        if let index = macros.firstIndex(where: { $0.id == macro.id }) {
            macros[index] = macro
        } else {
            macros.append(macro)
        }
        persist()
    }

    func delete(_ macro: Macro) {
        macros.removeAll { $0.id == macro.id }
        persist()
    }

    func macroForShortcut(_ number: Int) -> Macro? {
        macros.first { $0.shortcutNumber == number }
    }

    // MARK: - Import/Export

    /// Parse macros from JSON data, gracefully skipping individual invalid entries.
    /// Throws only for completely invalid JSON, wrong structure, or if zero macros are valid.
    static func parseMacros(from data: Data) throws -> MacroParseResult {
        let jsonObject: Any
        do {
            jsonObject = try JSONSerialization.jsonObject(with: data)
        } catch {
            throw MacroImportError.invalidJSON(underlying: error.localizedDescription)
        }

        let rawElements: [[String: Any]]
        if let array = jsonObject as? [[String: Any]] {
            rawElements = array
        } else if let single = jsonObject as? [String: Any] {
            rawElements = [single]
        } else {
            throw MacroImportError.invalidStructure("Expected a Macro object or array of Macros")
        }

        if rawElements.isEmpty {
            throw MacroImportError.noValidMacros(["File contains an empty array — nothing to import"])
        }

        let decoder = JSONDecoder()
        var validMacros: [Macro] = []
        var warnings: [String] = []

        for (i, element) in rawElements.enumerated() {
            let elementData: Data
            do {
                elementData = try JSONSerialization.data(withJSONObject: element)
            } catch {
                warnings.append("Macro #\(i + 1): failed to serialize — \(error.localizedDescription)")
                continue
            }

            let macro: Macro
            do {
                macro = try decoder.decode(Macro.self, from: elementData)
            } catch {
                warnings.append("Macro #\(i + 1): failed to parse — \(error.localizedDescription)")
                continue
            }

            // Validate
            var issues: [String] = []
            let label = macro.name.isEmpty ? "Macro #\(i + 1)" : "'\(macro.name)'"
            if macro.name.trimmingCharacters(in: .whitespaces).isEmpty {
                issues.append("\(label): name must not be empty")
            }
            if macro.actions.isEmpty {
                issues.append("\(label): must have at least one action")
            }
            for (j, action) in macro.actions.enumerated() {
                switch action.type {
                case .text:
                    if action.text.isEmpty {
                        issues.append("\(label), action #\(j + 1): text must not be empty")
                    }
                case .file:
                    if (action.filePath ?? "").isEmpty {
                        issues.append("\(label), action #\(j + 1): filePath must not be empty for file action")
                    }
                }
                if action.delayMs < 0 {
                    issues.append("\(label), action #\(j + 1): delayMs must be >= 0")
                }
            }
            if let num = macro.shortcutNumber, !(1...9).contains(num) {
                issues.append("\(label): shortcutNumber must be 1–9, got \(num)")
            }

            if issues.isEmpty {
                validMacros.append(macro)
            } else {
                warnings.append(contentsOf: issues)
            }
        }

        if validMacros.isEmpty {
            throw MacroImportError.noValidMacros(warnings)
        }

        return MacroParseResult(macros: validMacros, warnings: warnings)
    }

    func importMacros(from url: URL, mode: MacroImportMode = .skip) throws -> MacroImportResult {
        let data: Data
        do {
            data = try Data(contentsOf: url)
        } catch {
            throw MacroImportError.fileUnreadable(url.path)
        }

        let parsed = try Self.parseMacros(from: data)

        if mode == .replaceAll {
            macros.removeAll()
            persist()
        }

        var imported: [Macro] = []
        var replaced: [String] = []
        var skipped: [String] = []

        for var macro in parsed.macros {
            macro.id = UUID()
            for i in macro.actions.indices {
                macro.actions[i].id = UUID()
            }

            if let existingIndex = macros.firstIndex(where: { $0.name == macro.name }) {
                switch mode {
                case .skip:
                    skipped.append("Skipped '\(macro.name)' — duplicate name")
                case .replace, .replaceAll:
                    macros.remove(at: existingIndex)
                    save(macro)
                    imported.append(macro)
                    replaced.append("Replaced '\(macro.name)'")
                }
            } else {
                save(macro)
                imported.append(macro)
            }
        }

        return MacroImportResult(
            imported: imported,
            replaced: replaced,
            skipped: skipped,
            warnings: parsed.warnings
        )
    }

    func exportMacros(_ macros: [Macro], to url: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(macros)
        try data.write(to: url, options: .atomic)
    }

    private func load() {
        guard FileManager.default.fileExists(atPath: fileURL.path) else { return }
        do {
            let data = try Data(contentsOf: fileURL)
            macros = try JSONDecoder().decode([Macro].self, from: data)
        } catch {
            print("Failed to load macros: \(error)")
        }
    }

    private func persist() {
        do {
            let data = try JSONEncoder().encode(macros)
            try data.write(to: fileURL, options: .atomic)
        } catch {
            print("Failed to save macros: \(error)")
        }
    }
}

// MARK: - Escape Processing

/// Process escape sequences in a string, returning raw bytes.
/// Supports: \r (CR), \n (LF), \t (TAB), \\ (literal backslash), \xNN (hex byte).
func processEscapes(_ input: String) -> Data {
    var result = Data()
    var iter = input.unicodeScalars.makeIterator()

    while let scalar = iter.next() {
        if scalar == "\\" {
            guard let next = iter.next() else {
                // Trailing backslash — emit literal
                result.append(contentsOf: [UInt8(ascii: "\\")])
                break
            }
            switch next {
            case "r":
                result.append(0x0D)
            case "n":
                result.append(0x0A)
            case "t":
                result.append(0x09)
            case "\\":
                result.append(UInt8(ascii: "\\"))
            case "x", "X":
                // Expect exactly 2 hex digits
                guard let h1 = iter.next() else {
                    // Trailing \x — emit literal
                    result.append(UInt8(ascii: "\\"))
                    result.append(contentsOf: String(next).utf8)
                    continue
                }
                guard let h2 = iter.next() else {
                    // Only 1 char after \x — emit literal
                    result.append(UInt8(ascii: "\\"))
                    result.append(contentsOf: String(next).utf8)
                    result.append(contentsOf: String(h1).utf8)
                    continue
                }
                guard let byte = UInt8(String(h1) + String(h2), radix: 16) else {
                    // Invalid hex digits — emit literal
                    result.append(UInt8(ascii: "\\"))
                    result.append(contentsOf: String(next).utf8)
                    result.append(contentsOf: String(h1).utf8)
                    result.append(contentsOf: String(h2).utf8)
                    continue
                }
                result.append(byte)
            default:
                // Unknown escape — emit literal backslash + char
                result.append(UInt8(ascii: "\\"))
                result.append(contentsOf: String(next).utf8)
            }
        } else {
            result.append(contentsOf: String(scalar).utf8)
        }
    }

    return result
}

// MARK: - Macro Execution

/// Resolve file data from a macro action, trying bookmark first then filePath.
private func resolveFileData(for action: MacroAction) -> Data? {
    // Try security-scoped bookmark first (macOS sandbox API)
    #if os(macOS)
    if let bookmark = action.fileBookmark {
        var isStale = false
        if let url = try? URL(resolvingBookmarkData: bookmark, options: .withSecurityScope, relativeTo: nil, bookmarkDataIsStale: &isStale),
           url.startAccessingSecurityScopedResource() {
            defer { url.stopAccessingSecurityScopedResource() }
            return try? Data(contentsOf: url)
        }
    }
    #endif
    // Fall back to filePath
    if let path = action.filePath, !path.isEmpty {
        return try? Data(contentsOf: URL(fileURLWithPath: path))
    }
    return nil
}

/// Runs a macro by sending each action's data with delays between them.
func runMacro(_ macro: Macro, send: @escaping (Data) -> Void) {
    Task {
        for action in macro.actions {
            switch action.type {
            case .text:
                let data = processEscapes(action.text)
                if !data.isEmpty {
                    send(data)
                }
            case .file:
                if let data = resolveFileData(for: action), !data.isEmpty {
                    send(data)
                }
            }
            try? await Task.sleep(for: .milliseconds(action.delayMs))
        }
    }
}
