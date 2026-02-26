import Foundation
import SwiftUI

/// A single action in a macro sequence.
struct MacroAction: Identifiable, Codable, Hashable {
    var id = UUID()
    var text: String
    var delayMs: Int = 100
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
                if action.text.isEmpty {
                    issues.append("\(label), action #\(j + 1): text must not be empty")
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

// MARK: - FocusedValue for Session Send Function

/// FocusedValueKey that allows the active session to publish its send function.
/// Used by Cmd+1–9 macro shortcuts in the menu bar.
struct SendFunctionKey: FocusedValueKey {
    typealias Value = (Data) -> Void
}

extension FocusedValues {
    var sendFunction: SendFunctionKey.Value? {
        get { self[SendFunctionKey.self] }
        set { self[SendFunctionKey.self] = newValue }
    }
}

// MARK: - Macro Execution

/// Runs a macro by sending each action's text with delays between them.
func runMacro(_ macro: Macro, send: @escaping (Data) -> Void) {
    Task {
        for action in macro.actions {
            let text = action.text
                .replacingOccurrences(of: "\\r", with: "\r")
                .replacingOccurrences(of: "\\n", with: "\n")
                .replacingOccurrences(of: "\\t", with: "\t")
            if let data = text.data(using: .utf8) {
                send(data)
            }
            try? await Task.sleep(for: .milliseconds(action.delayMs))
        }
    }
}
