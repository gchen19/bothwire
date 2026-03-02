import SwiftUI

/// Modal sheet for selecting scripts from a folder and configuring batch run options.
/// Backed by BatchConfigStore for persistent folder/script/option state.
struct BatchSelectionSheet: View {
    @ObservedObject var store: BatchConfigStore
    let onRun: ([ScriptReference], BatchScriptRunner.BatchOptions) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            // Header
            Text("Batch Run Scripts")
                .font(.headline)
                .padding(.top, 16)
                .padding(.bottom, 8)

            Divider()

            // Folder picker
            folderSection

            Divider()

            // Script list or placeholder
            if store.config.folderPath == nil {
                placeholderNoFolder
            } else if store.config.scripts.isEmpty {
                placeholderNoScripts
            } else {
                scriptList
            }

            // Select All / Select None (only when scripts exist)
            if !store.config.scripts.isEmpty {
                HStack(spacing: 12) {
                    Button("Select All") { store.selectAll() }
                        .controlSize(.small)
                    Button("Select None") { store.selectNone() }
                        .controlSize(.small)
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 6)
            }

            Divider()

            // Options
            optionsSection

            // Stale paths warning
            if !store.stalePaths.isEmpty {
                Divider()
                staleWarning
            }

            Divider()

            // Buttons
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Run \(selectedCount) Script\(selectedCount == 1 ? "" : "s")") {
                    onRun(store.selectedScriptReferences(), store.batchOptions())
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(selectedCount == 0)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
        }
        .frame(width: 440)
    }

    private var selectedCount: Int {
        store.config.scripts.filter(\.isSelected).count
    }

    // MARK: - Folder Section

    private var folderSection: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                if let path = store.config.folderPath {
                    Text(abbreviatePath(path))
                        .font(.caption)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text("\(store.config.scripts.count) script\(store.config.scripts.count == 1 ? "" : "s") found")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                } else {
                    Text("No folder selected")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            Spacer()
            if store.config.folderPath != nil {
                Button("Rescan") { store.rescanFolder() }
                    .controlSize(.small)
            }
            Button("Choose...") { chooseFolder() }
                .controlSize(.small)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }

    // MARK: - Script List

    private var scriptList: some View {
        List {
            ForEach(store.config.scripts) { entry in
                HStack {
                    Toggle(isOn: Binding(
                        get: { entry.isSelected },
                        set: { store.setSelected(entry.id, isSelected: $0) }
                    )) {
                        HStack(spacing: 4) {
                            Image(systemName: "doc.text")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                            Text(entry.relativePath)
                                .font(.body)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                    }
                    .toggleStyle(.checkbox)
                    Spacer()
                    Image(systemName: "line.3.horizontal")
                        .foregroundStyle(.tertiary)
                }
                .contextMenu {
                    Button("Remove", role: .destructive) {
                        if let idx = store.config.scripts.firstIndex(where: { $0.id == entry.id }) {
                            store.removeScript(at: idx)
                        }
                    }
                }
            }
            .onMove { from, to in
                store.moveScripts(from: from, to: to)
            }
        }
        .listStyle(.plain)
        .frame(minHeight: 120, maxHeight: 250)
    }

    // MARK: - Placeholders

    private var placeholderNoFolder: some View {
        VStack(spacing: 8) {
            Spacer()
            Image(systemName: "folder.badge.questionmark")
                .font(.largeTitle)
                .foregroundStyle(.tertiary)
            Text("Select a folder to get started")
                .font(.caption)
                .foregroundStyle(.tertiary)
            Spacer()
        }
        .frame(maxWidth: .infinity, minHeight: 120, maxHeight: 250)
    }

    private var placeholderNoScripts: some View {
        VStack(spacing: 8) {
            Spacer()
            Image(systemName: "doc.text.magnifyingglass")
                .font(.largeTitle)
                .foregroundStyle(.tertiary)
            Text("No .py files found in folder")
                .font(.caption)
                .foregroundStyle(.tertiary)
            Spacer()
        }
        .frame(maxWidth: .infinity, minHeight: 120, maxHeight: 250)
    }

    // MARK: - Options

    private var optionsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Options:")
                .font(.subheadline)
                .fontWeight(.medium)

            Toggle("Stop on first failure", isOn: Binding(
                get: { store.config.stopOnFirstFailure },
                set: { store.updateOptions(stopOnFirstFailure: $0) }
            ))
            .controlSize(.small)

            Toggle("Clear log between scripts", isOn: Binding(
                get: { store.config.clearLogBetweenScripts },
                set: { store.updateOptions(clearLogBetweenScripts: $0) }
            ))
            .controlSize(.small)

            HStack {
                Text("Inter-script delay:")
                    .font(.body)
                TextField("", value: Binding(
                    get: { store.config.interScriptDelay },
                    set: { store.updateOptions(interScriptDelay: $0) }
                ), format: .number)
                    .frame(width: 50)
                    .textFieldStyle(.roundedBorder)
                Text("seconds")
                    .font(.body)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    // MARK: - Stale Warning

    private var staleWarning: some View {
        HStack(spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .font(.caption)
            Text("\(store.stalePaths.count) script\(store.stalePaths.count == 1 ? " was" : "s were") removed (not found on disk)")
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .background(Color.orange.opacity(0.08))
    }

    // MARK: - Helpers

    private func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.message = "Select a folder containing Python test scripts"
        if panel.runModal() == .OK, let url = panel.url {
            store.selectFolder(url)
        }
    }

    private func abbreviatePath(_ path: String) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        if path.hasPrefix(home) {
            return "~" + path.dropFirst(home.count)
        }
        return path
    }
}
