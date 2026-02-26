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
    case validationFailed([String])

    var errorDescription: String? {
        switch self {
        case .fileUnreadable(let path):
            return "Cannot read file: \(path)"
        case .invalidJSON(let underlying):
            return "Invalid JSON: \(underlying)"
        case .invalidStructure(let detail):
            return "Invalid macro structure: \(detail)"
        case .validationFailed(let issues):
            return "Validation failed:\n" + issues.joined(separator: "\n")
        }
    }
}

struct MacroImportResult {
    let imported: [Macro]
    let skipped: [String]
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

    static func parseMacros(from data: Data) throws -> [Macro] {
        let decoder = JSONDecoder()
        var macros: [Macro]

        // Try array first, then single macro
        if let array = try? decoder.decode([Macro].self, from: data) {
            macros = array
        } else if let single = try? decoder.decode(Macro.self, from: data) {
            macros = [single]
        } else {
            // Determine if it's invalid JSON or wrong structure
            do {
                _ = try JSONSerialization.jsonObject(with: data)
                throw MacroImportError.invalidStructure("Expected a Macro object or array of Macros")
            } catch let error as MacroImportError {
                throw error
            } catch {
                throw MacroImportError.invalidJSON(underlying: error.localizedDescription)
            }
        }

        if macros.isEmpty {
            throw MacroImportError.validationFailed(["File contains an empty array — nothing to import"])
        }

        // Validate each macro
        var issues: [String] = []
        for (i, macro) in macros.enumerated() {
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
        }

        if !issues.isEmpty {
            throw MacroImportError.validationFailed(issues)
        }

        return macros
    }

    func importMacros(from url: URL) throws -> MacroImportResult {
        let data: Data
        do {
            data = try Data(contentsOf: url)
        } catch {
            throw MacroImportError.fileUnreadable(url.path)
        }

        let parsed = try Self.parseMacros(from: data)

        var imported: [Macro] = []
        var skipped: [String] = []

        for var macro in parsed {
            if macros.contains(where: { $0.name == macro.name }) {
                skipped.append("Skipped '\(macro.name)' — duplicate name")
            } else {
                macro.id = UUID()
                for i in macro.actions.indices {
                    macro.actions[i].id = UUID()
                }
                save(macro)
                imported.append(macro)
            }
        }

        return MacroImportResult(imported: imported, skipped: skipped)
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
