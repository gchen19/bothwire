import SwiftUI
import UniformTypeIdentifiers

/// Popover listing macros with run, edit, and delete actions.
struct MacroListView: View {
    @ObservedObject var macroStore: MacroStore
    var onRun: (Macro) -> Void

    @State private var showEditor = false
    @State private var editingMacro: Macro?
    @State private var alertMessage = ""
    @State private var showAlert = false
    @State private var importURL: URL?
    @State private var showImportModeDialog = false
    @State private var macroToDelete: Macro?
    @State private var showDeleteConfirmation = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if macroStore.macros.isEmpty {
                Text("No macros defined.")
                    .foregroundStyle(.secondary)
                    .padding()
            } else {
                List {
                    ForEach(macroStore.macros) { macro in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(macro.name)
                                    .fontWeight(.medium)
                                Text("\(macro.actions.count) action\(macro.actions.count == 1 ? "" : "s")")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            if let num = macro.shortcutNumber {
                                Text("⌃\(num)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(.quaternary)
                                    .cornerRadius(4)
                            }
                            Button {
                                editingMacro = macro
                            } label: {
                                Image(systemName: "pencil")
                            }
                            .buttonStyle(.borderless)
                            .help("Edit")
                            Button {
                                macroToDelete = macro
                                showDeleteConfirmation = true
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                            .help("Delete")
                            Button("Run") {
                                onRun(macro)
                            }
                            .controlSize(.small)
                        }
                        .contextMenu {
                            Button("Edit") {
                                editingMacro = macro
                            }
                            Divider()
                            Button("Delete", role: .destructive) {
                                macroToDelete = macro
                                showDeleteConfirmation = true
                            }
                        }
                    }
                }
                .listStyle(.plain)
            }

            Divider()

            HStack {
                Button("New Macro...") {
                    editingMacro = nil
                    showEditor = true
                }

                Spacer()

                Button("Import...") {
                    let panel = NSOpenPanel()
                    panel.allowedContentTypes = [.json]
                    panel.allowsMultipleSelection = false
                    guard panel.runModal() == .OK, let url = panel.url else { return }
                    importURL = url
                    showImportModeDialog = true
                }

                Button("Export...") {
                    let panel = NSSavePanel()
                    panel.allowedContentTypes = [.json]
                    panel.nameFieldStringValue = "macros.json"
                    guard panel.runModal() == .OK, let url = panel.url else { return }
                    do {
                        try macroStore.exportMacros(macroStore.macros, to: url)
                        alertMessage = "Exported \(macroStore.macros.count) macro(s)."
                        showAlert = true
                    } catch {
                        alertMessage = "Export failed: \(error.localizedDescription)"
                        showAlert = true
                    }
                }
                .disabled(macroStore.macros.isEmpty)
            }
            .padding(8)
        }
        .frame(width: 300, height: 300)
        .sheet(isPresented: $showEditor) {
            MacroEditorView(macroStore: macroStore)
        }
        .sheet(item: $editingMacro) { macro in
            MacroEditorView(macroStore: macroStore, macro: macro)
        }
        .alert("Macros", isPresented: $showAlert) {
            Button("OK") {}
        } message: {
            Text(alertMessage)
        }
        .alert("Delete Macro", isPresented: $showDeleteConfirmation) {
            Button("Cancel", role: .cancel) {
                macroToDelete = nil
            }
            Button("Delete", role: .destructive) {
                if let macro = macroToDelete {
                    macroStore.delete(macro)
                }
                macroToDelete = nil
            }
        } message: {
            Text("Are you sure you want to delete \"\(macroToDelete?.name ?? "")\"?")
        }
        .confirmationDialog("Import Macros", isPresented: $showImportModeDialog) {
            Button("Skip Duplicates") {
                performImport(mode: .skip)
            }
            Button("Replace Duplicates") {
                performImport(mode: .replace)
            }
            Button("Replace All Macros", role: .destructive) {
                performImport(mode: .replaceAll)
            }
            Button("Cancel", role: .cancel) {
                importURL = nil
            }
        } message: {
            Text("How should existing macros be handled?")
        }
    }

    private func performImport(mode: MacroImportMode) {
        guard let url = importURL else { return }
        importURL = nil
        do {
            let result = try macroStore.importMacros(from: url, mode: mode)
            var lines: [String] = []
            lines.append("Imported \(result.imported.count) macro(s).")
            lines.append(contentsOf: result.replaced)
            lines.append(contentsOf: result.skipped)
            if !result.warnings.isEmpty {
                lines.append("")
                lines.append("Warnings:")
                lines.append(contentsOf: result.warnings)
            }
            alertMessage = lines.joined(separator: "\n")
            showAlert = true
        } catch {
            alertMessage = error.localizedDescription
            showAlert = true
        }
    }
}
