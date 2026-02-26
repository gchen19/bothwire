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
                                Text("⌘\(num)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(.quaternary)
                                    .cornerRadius(4)
                            }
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
                                macroStore.delete(macro)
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
                    do {
                        let result = try macroStore.importMacros(from: url)
                        var msg = "Imported \(result.imported.count) macro(s)."
                        if !result.skipped.isEmpty {
                            msg += "\n" + result.skipped.joined(separator: "\n")
                        }
                        alertMessage = msg
                        showAlert = true
                    } catch {
                        alertMessage = error.localizedDescription
                        showAlert = true
                    }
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
    }
}
