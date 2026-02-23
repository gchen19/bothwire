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
