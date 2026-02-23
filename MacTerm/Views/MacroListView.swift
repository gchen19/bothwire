import SwiftUI

/// Popover listing macros with run, edit, and delete actions.
struct MacroListView: View {
    @ObservedObject var macroStore: MacroStore
    var onRun: (Macro) -> Void

    @State private var showEditor = false
    @State private var editingMacro: Macro?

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

            Button("New Macro...") {
                editingMacro = nil
                showEditor = true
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
    }
}
