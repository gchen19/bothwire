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

    /// Shortcuts used by other macros (not the one being edited).
    private var usedShortcuts: [Int: String] {
        var map: [Int: String] = [:]
        for m in macroStore.macros {
            if m.id == editingID { continue }
            if let n = m.shortcutNumber {
                map[n] = m.name
            }
        }
        return map
    }

    private var shortcutPicker: some View {
        let used = usedShortcuts
        let available = (1...9).filter { used[$0] == nil }
        let inUse = (1...9).filter { used[$0] != nil }

        return Picker("", selection: $shortcutNumber) {
            Text("None").tag(0)
            if !available.isEmpty {
                Section("Available") {
                    ForEach(available, id: \.self) { n in
                        Text("⌃\(n)").tag(n)
                    }
                }
            }
            if !inUse.isEmpty {
                Section("In Use (will reassign)") {
                    ForEach(inUse, id: \.self) { n in
                        Text("⌃\(n) — \(used[n]!)").tag(n)
                    }
                }
            }
        }
        .labelsHidden()
        .fixedSize()
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(editingID == nil ? "New Macro" : "Edit Macro")
                .font(.headline)
                .padding(.vertical, 10)

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    // Name + Shortcut
                    Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 8) {
                        GridRow {
                            Text("Name")
                                .gridColumnAlignment(.trailing)
                            TextField("", text: $name)
                                .textFieldStyle(.roundedBorder)
                        }
                        GridRow {
                            Text("Shortcut")
                                .gridColumnAlignment(.trailing)
                            shortcutPicker
                        }
                    }

                    Divider()

                    // Actions header
                    Text("Actions")
                        .font(.headline)

                    // Action rows
                    VStack(spacing: 8) {
                        ForEach(actions.indices, id: \.self) { index in
                            actionRow(index: index)
                            if index < actions.count - 1 {
                                Divider()
                            }
                        }
                    }

                    Button("Add Action") {
                        actions.append(MacroAction(text: "", delayMs: 100))
                    }

                    Divider()

                    // Escape help
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Escape sequences:")
                            .font(.caption).fontWeight(.medium)
                        Text("\\r CR   \\n LF   \\t Tab   \\\\ Backslash   \\xNN Hex byte")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(16)
            }

            Divider()

            // Bottom bar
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
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
        }
        .frame(width: 520, height: 440)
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
            // Top bar: type picker, delay, delete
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
                    .fixedSize()

                Button {
                    withAnimation { _ = actions.remove(at: index) }
                } label: {
                    Image(systemName: "minus.circle.fill")
                        .foregroundStyle(.red)
                }
                .buttonStyle(.borderless)
                .help("Remove action")
                .disabled(actions.count <= 1)
            }

            // Content
            if action.type == .text {
                HStack(spacing: 4) {
                    if hexToggleActionID == action.id {
                        Text(hexString(for: action.text))
                            .font(.system(.body, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(5)
                            .background(.quaternary)
                            .cornerRadius(4)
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
    }

    private func hexString(for text: String) -> String {
        let data = processEscapes(text)
        if data.isEmpty { return "(empty)" }
        return data.map { String(format: "%02X", $0) }.joined(separator: " ")
    }

    private func save() {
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
