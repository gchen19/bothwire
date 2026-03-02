import SwiftUI
import UniformTypeIdentifiers

/// Narrow sidebar listing saved script references with add/remove and context menu.
struct ScriptListView: View {
    @ObservedObject var store: ScriptStore
    @Binding var selection: ScriptReference?
    var onRun: (ScriptReference) -> Void
    var onBatchRun: () -> Void = {}
    var isBatchRunning: Bool = false

    @State private var showFilePicker = false

    var body: some View {
        VStack(spacing: 0) {
            // Header
            HStack {
                Text("Scripts")
                    .font(.caption)
                    .fontWeight(.semibold)
                    .foregroundStyle(.secondary)
                Spacer()
                Button(action: { showFilePicker = true }) {
                    Image(systemName: "plus")
                        .font(.caption)
                }
                .buttonStyle(.plain)
                .help("Add a script")
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)

            Divider()

            // Script list
            if store.scripts.isEmpty {
                VStack(spacing: 4) {
                    Spacer()
                    Image(systemName: "doc.text")
                        .font(.title3)
                        .foregroundStyle(.tertiary)
                    Text("No scripts")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                    Spacer()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List(store.recentScripts, selection: $selection) { ref in
                    scriptRow(ref)
                        .tag(ref)
                }
                .listStyle(.plain)
            }

            Divider()

            // Batch run button
            Button(action: onBatchRun) {
                Label("Batch Run...", systemImage: "play.square.stack")
                    .font(.caption)
            }
            .buttonStyle(.plain)
            .disabled(store.scripts.isEmpty || isBatchRunning)
            .foregroundStyle(store.scripts.isEmpty || isBatchRunning ? .tertiary : .primary)
            .help("Run multiple scripts sequentially")
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
        }
        .frame(width: 180)
        .fileImporter(isPresented: $showFilePicker, allowedContentTypes: [.pythonScript, .data]) { result in
            if case .success(let url) = result {
                _ = url.startAccessingSecurityScopedResource()
                store.add(url)
                url.stopAccessingSecurityScopedResource()
                // Select the newly added script
                selection = store.scripts.first(where: { $0.url == url })
            }
        }
    }

    private func scriptRow(_ ref: ScriptReference) -> some View {
        HStack(spacing: 4) {
            Image(systemName: ref.isFavorite ? "star.fill" : "doc.text")
                .font(.caption2)
                .foregroundStyle(ref.isFavorite ? .yellow : .secondary)
                .frame(width: 14)
            Text(ref.name)
                .font(.caption)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .contextMenu {
            Button("Run") { onRun(ref) }
            Divider()
            Button(ref.isFavorite ? "Unfavorite" : "Favorite") {
                store.toggleFavorite(ref)
            }
            Divider()
            Button("Remove", role: .destructive) {
                if selection?.id == ref.id { selection = nil }
                store.delete(ref)
            }
        }
    }
}

// Provide UTType.pythonScript if not already defined in this target
private extension UTType {
    static let pythonScript = UTType(filenameExtension: "py") ?? .data
}
