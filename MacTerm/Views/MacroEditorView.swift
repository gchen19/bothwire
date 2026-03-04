import SwiftUI

/// Sheet for creating or editing a macro.
struct MacroEditorView: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var macroStore: MacroStore

    @State private var name: String
    @State private var actions: [MacroAction]
    @State private var shortcutNumber: Int  // 0 = none, 1–9
    @State private var hexToggleActionID: UUID?  // which action is showing hex view
    @State private var showDeleteConfirmation = false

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

    private var isSaveEnabled: Bool {
        guard !name.isEmpty else { return false }
        return actions.contains { action in
            switch action.type {
            case .text: return !action.text.isEmpty
            case .file: return !(action.filePath ?? "").isEmpty
            }
        }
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
                            Text("⌃\(n)").tag(n)
                        }
                    }
                }

                Section("Actions") {
                    ForEach($actions) { $action in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Picker("", selection: $action.type) {
                                    Text("Text").tag(MacroActionType.text)
                                    Text("File").tag(MacroActionType.file)
                                }
                                .pickerStyle(.segmented)
                                .frame(width: 120)

                                Spacer()

                                Stepper("Delay: \(action.delayMs)ms", value: $action.delayMs, in: 0...10000, step: 50)
                                    .frame(width: 180)
                            }

                            if action.type == .text {
                                HStack {
                                    if hexToggleActionID == action.id {
                                        // Hex view: show processed bytes
                                        Text(hexString(for: action.text))
                                            .font(.system(.body, design: .monospaced))
                                            .foregroundStyle(.secondary)
                                            .frame(maxWidth: .infinity, alignment: .leading)
                                            .padding(4)
                                            .background(.quaternary)
                                            .cornerRadius(4)
                                    } else {
                                        TextField("Text to send", text: $action.text)
                                            .textFieldStyle(.roundedBorder)
                                            .font(.system(.body, design: .monospaced))
                                    }
                                    Button {
                                        if hexToggleActionID == action.id {
                                            hexToggleActionID = nil
                                        } else {
                                            hexToggleActionID = action.id
                                        }
                                    } label: {
                                        Image(systemName: "number")
                                    }
                                    .buttonStyle(.borderless)
                                    .help("Toggle hex view")
                                }
                            } else {
                                // File mode
                                HStack {
                                    if let path = action.filePath, !path.isEmpty {
                                        Text(URL(fileURLWithPath: path).lastPathComponent)
                                            .font(.system(.body, design: .monospaced))
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                    } else {
                                        Text("No file selected")
                                            .foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Button("Choose File...") {
                                        let panel = NSOpenPanel()
                                        panel.allowsMultipleSelection = false
                                        panel.canChooseDirectories = false
                                        guard panel.runModal() == .OK, let url = panel.url else { return }
                                        action.filePath = url.path
                                        action.fileBookmark = try? url.bookmarkData(
                                            options: .withSecurityScope,
                                            includingResourceValuesForKeys: nil,
                                            relativeTo: nil
                                        )
                                    }
                                    .controlSize(.small)
                                }
                            }
                        }
                        .padding(.vertical, 2)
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

                Section {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Escape sequences:")
                            .font(.caption)
                            .fontWeight(.medium)
                        Group {
                            Text("\\r  →  Carriage Return (0x0D)")
                            Text("\\n  →  Line Feed (0x0A)")
                            Text("\\t  →  Tab (0x09)")
                            Text("\\\\  →  Literal backslash")
                            Text("\\xNN  →  Hex byte (e.g. \\x1B for ESC)")
                        }
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    }
                }
            }
            .padding()

            Divider()

            HStack {
                if editingID != nil {
                    Button("Delete Macro", role: .destructive) {
                        showDeleteConfirmation = true
                    }
                    .foregroundStyle(.red)
                }
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("Save") { save() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!isSaveEnabled)
            }
            .padding()
        }
        .frame(width: 540, height: 500)
        .alert("Delete Macro", isPresented: $showDeleteConfirmation) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) {
                if let id = editingID, let macro = macroStore.macros.first(where: { $0.id == id }) {
                    macroStore.delete(macro)
                }
                dismiss()
            }
        } message: {
            Text("Are you sure you want to delete \"\(name)\"?")
        }
    }

    private func hexString(for text: String) -> String {
        let data = processEscapes(text)
        if data.isEmpty { return "(empty)" }
        return data.map { String(format: "%02X", $0) }.joined(separator: " ")
    }

    private func save() {
        // Filter out empty actions based on type
        let nonEmpty = actions.filter { action in
            switch action.type {
            case .text: return !action.text.isEmpty
            case .file: return !(action.filePath ?? "").isEmpty
            }
        }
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
