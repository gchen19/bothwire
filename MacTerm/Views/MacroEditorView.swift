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
                    ForEach(actions.indices, id: \.self) { index in
                        actionRow(index: index)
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
                            Text("\\r  →  CR (0x0D)    \\n  →  LF (0x0A)    \\t  →  Tab (0x09)")
                            Text("\\\\  →  Literal backslash    \\xNN  →  Hex byte (e.g. \\x1B for ESC)")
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
        .frame(width: 560, height: 520)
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

    // MARK: - Action Row

    @ViewBuilder
    private func actionRow(index: Int) -> some View {
        let action = actions[index]
        VStack(alignment: .leading, spacing: 6) {
            // Top bar: type picker, delay, delete button
            HStack(spacing: 8) {
                Picker("", selection: $actions[index].type) {
                    Text("Text").tag(MacroActionType.text)
                    Text("File").tag(MacroActionType.file)
                }
                .pickerStyle(.segmented)
                .frame(width: 120)
                .labelsHidden()

                Spacer()

                Stepper("Delay: \(action.delayMs)ms", value: $actions[index].delayMs, in: 0...10000, step: 50)
                    .frame(width: 180)

                Button {
                    withAnimation {
                        _ = actions.remove(at: index)
                    }
                } label: {
                    Image(systemName: "minus.circle.fill")
                        .foregroundStyle(.red)
                }
                .buttonStyle(.borderless)
                .help("Remove action")
                .disabled(actions.count <= 1)
            }

            // Content row
            if action.type == .text {
                HStack(spacing: 4) {
                    if hexToggleActionID == action.id {
                        Text(hexString(for: action.text))
                            .font(.system(.body, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(5)
                            .background(.quaternary)
                            .cornerRadius(5)
                    } else {
                        TextField("Text to send", text: $actions[index].text)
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
                    .help("Toggle hex preview")
                }
            } else {
                // File mode
                HStack(spacing: 8) {
                    if let path = action.filePath, !path.isEmpty {
                        Text(URL(fileURLWithPath: path).lastPathComponent)
                            .font(.system(.body, design: .monospaced))
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        Text("No file selected")
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    Button("Choose File...") {
                        let panel = NSOpenPanel()
                        panel.allowsMultipleSelection = false
                        panel.canChooseDirectories = false
                        guard panel.runModal() == .OK, let url = panel.url else { return }
                        actions[index].filePath = url.path
                        actions[index].fileBookmark = try? url.bookmarkData(
                            options: .withSecurityScope,
                            includingResourceValuesForKeys: nil,
                            relativeTo: nil
                        )
                    }
                    .controlSize(.small)
                }
            }
        }
        .padding(.vertical, 4)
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
