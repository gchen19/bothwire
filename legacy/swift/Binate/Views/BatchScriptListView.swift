import SwiftUI

/// Left pane showing batch scripts from a folder with own toolbar.
/// Replaces both ScriptListView and BatchSelectionSheet.
struct BatchScriptListView: View {
    @ObservedObject var store: BatchConfigStore
    var onDoubleClick: (ScriptReference) -> Void
    var onRunBatch: ([ScriptReference], BatchScriptRunner.BatchOptions) -> Void
    var isBatchRunning: Bool = false
    var allTransfersIdle: Bool = true
    @State private var showOptionsPopover = false

    var body: some View {
        VStack(spacing: 0) {
            batchToolbar
            Divider()
            if let path = store.config.folderPath {
                folderLabel(path)
                Divider()
            }
            scriptListOrPlaceholder
            if !store.config.scripts.isEmpty {
                Divider()
                selectAllBar
            }
            if !store.stalePaths.isEmpty {
                staleWarning
            }
        }
        .frame(width: 200)
    }

    // MARK: - Batch Toolbar

    private var selectedCount: Int {
        store.config.scripts.filter(\.isSelected).count
    }

    private var batchToolbar: some View {
        HStack(spacing: 6) {
            Button(action: chooseFolder) {
                Image(systemName: "folder")
            }
            .controlSize(.small)
            .help("Open a folder of scripts")

            Button(action: {
                onRunBatch(store.selectedScriptReferences(), store.batchOptions())
            }) {
                Image(systemName: "play.fill")
            }
            .controlSize(.small)
            .help("Run selected scripts")
            .disabled(selectedCount == 0 || isBatchRunning || !allTransfersIdle)

            Button(action: { showOptionsPopover.toggle() }) {
                Image(systemName: "gearshape")
            }
            .controlSize(.small)
            .help("Batch options")
            .popover(isPresented: $showOptionsPopover, arrowEdge: .bottom) {
                batchOptionsPopover
            }

            Button(action: { store.rescanFolder() }) {
                Image(systemName: "arrow.clockwise")
            }
            .controlSize(.small)
            .help("Rescan folder")
            .disabled(store.config.folderPath == nil)

            Spacer()
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(.bar)
    }

    // MARK: - Options Popover

    private var batchOptionsPopover: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Batch Options")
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
                    .font(.caption)
                TextField("", value: Binding(
                    get: { store.config.interScriptDelay },
                    set: { store.updateOptions(interScriptDelay: $0) }
                ), format: .number)
                    .frame(width: 50)
                    .textFieldStyle(.roundedBorder)
                Text("s")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(12)
        .frame(width: 220)
    }

    // MARK: - Folder Label

    private func folderLabel(_ path: String) -> some View {
        HStack(spacing: 4) {
            Image(systemName: "folder.fill")
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(abbreviatePath(path))
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
    }

    // MARK: - Script List / Placeholder

    @ViewBuilder
    private var scriptListOrPlaceholder: some View {
        if store.config.folderPath == nil {
            VStack(spacing: 8) {
                Spacer()
                Image(systemName: "folder.badge.questionmark")
                    .font(.largeTitle)
                    .foregroundStyle(.tertiary)
                Text("Open a folder to get started")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                Spacer()
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if store.config.scripts.isEmpty {
            VStack(spacing: 8) {
                Spacer()
                Image(systemName: "doc.text.magnifyingglass")
                    .font(.largeTitle)
                    .foregroundStyle(.tertiary)
                Text("No .py files found")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                Spacer()
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            List {
                ForEach(store.config.scripts) { entry in
                    scriptRow(entry)
                }
                .onMove { from, to in
                    store.moveScripts(from: from, to: to)
                }
            }
            .listStyle(.plain)
        }
    }

    private func scriptRow(_ entry: BatchScriptEntry) -> some View {
        HStack(spacing: 4) {
            Toggle(isOn: Binding(
                get: { entry.isSelected },
                set: { store.setSelected(entry.id, isSelected: $0) }
            )) {
                EmptyView()
            }
            .toggleStyle(.checkbox)
            .labelsHidden()

            Image(systemName: "doc.text")
                .font(.caption2)
                .foregroundStyle(.secondary)

            Text(entry.relativePath)
                .font(.caption)
                .lineLimit(1)
                .truncationMode(.middle)
                .onTapGesture(count: 2) {
                    openInEditor(entry)
                }
        }
        .contextMenu {
            Button("Remove", role: .destructive) {
                if let idx = store.config.scripts.firstIndex(where: { $0.id == entry.id }) {
                    store.removeScript(at: idx)
                }
            }
        }
    }

    // MARK: - Select All / None

    private var selectAllBar: some View {
        HStack(spacing: 12) {
            Button("Select All") { store.selectAll() }
                .controlSize(.mini)
            Button("Select None") { store.selectNone() }
                .controlSize(.mini)
            Spacer()
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
    }

    // MARK: - Stale Warning

    private var staleWarning: some View {
        HStack(spacing: 4) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .font(.caption2)
            Text("\(store.stalePaths.count) removed")
                .font(.caption2)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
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

    private func openInEditor(_ entry: BatchScriptEntry) {
        guard let folderPath = store.config.folderPath else { return }
        let folderURL = URL(fileURLWithPath: folderPath)
        let url = folderURL.appendingPathComponent(entry.relativePath)
        let name = (entry.relativePath as NSString).deletingPathExtension
            .replacingOccurrences(of: "/", with: " / ")
        let ref = ScriptReference(name: name, url: url, lastOpened: Date())
        onDoubleClick(ref)
    }

    private func abbreviatePath(_ path: String) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        if path.hasPrefix(home) {
            return "~" + path.dropFirst(home.count)
        }
        return path
    }
}
