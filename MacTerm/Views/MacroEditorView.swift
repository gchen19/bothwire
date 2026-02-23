import SwiftUI

/// Sheet for creating or editing a macro.
struct MacroEditorView: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var macroStore: MacroStore

    @State private var name: String
    @State private var actions: [MacroAction]
    @State private var shortcutNumber: Int  // 0 = none, 1–9

    private let editingID: UUID?

    /// Initialize for creating a new macro.
    init(macroStore: MacroStore) {
        self.macroStore = macroStore
        self.editingID = nil
        _name = State(initialValue: "")
        _actions = State(initialValue: [MacroAction(text: "", delayMs: 100)])
        _shortcutNumber = State(initialValue: 0)
    }

    /// Initialize for editing an existing macro.
    init(macroStore: MacroStore, macro: Macro) {
        self.macroStore = macroStore
        self.editingID = macro.id
        _name = State(initialValue: macro.name)
        _actions = State(initialValue: macro.actions)
        _shortcutNumber = State(initialValue: macro.shortcutNumber ?? 0)
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(editingID == nil ? "New Macro" : "Edit Macro")
                .font(.headline)
                .padding()

            Divider()

            Form {
                Section {
                    TextField("Name", text: $name)
                        .textFieldStyle(.roundedBorder)

                    Picker("Keyboard Shortcut", selection: $shortcutNumber) {
                        Text("None").tag(0)
                        ForEach(1...9, id: \.self) { n in
                            Text("⌘\(n)").tag(n)
                        }
                    }
                }

                Section("Actions") {
                    ForEach($actions) { $action in
                        HStack {
                            TextField("Text to send", text: $action.text)
                                .textFieldStyle(.roundedBorder)
                                .font(.system(.body, design: .monospaced))

                            Stepper("Delay: \(action.delayMs)ms", value: $action.delayMs, in: 0...10000, step: 50)
                                .frame(width: 180)
                        }
                    }
                    .onDelete { indices in
                        actions.remove(atOffsets: indices)
                    }
                    .onMove { from, to in
                        actions.move(fromOffsets: from, toOffset: to)
                    }

                    Button("Add Action") {
                        actions.append(MacroAction(text: "", delayMs: 100))
                    }
                }

                Text("Use \\r for Return, \\n for newline, \\t for tab.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding()

            Divider()

            HStack {
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Save") { save() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.isEmpty || actions.allSatisfy { $0.text.isEmpty })
            }
            .padding()
        }
        .frame(width: 500, height: 400)
    }

    private func save() {
        // Filter out empty actions
        let nonEmpty = actions.filter { !$0.text.isEmpty }
        guard !nonEmpty.isEmpty else { return }

        var macro = Macro(
            name: name,
            actions: nonEmpty,
            shortcutNumber: shortcutNumber == 0 ? nil : shortcutNumber
        )

        if let existingID = editingID {
            macro.id = existingID
        }

        macroStore.save(macro)
        dismiss()
    }
}
