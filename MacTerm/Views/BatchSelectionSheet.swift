import SwiftUI

/// Modal sheet for selecting scripts and options for a batch run.
struct BatchSelectionSheet: View {
    let scripts: [ScriptReference]
    let onRun: ([ScriptReference], BatchScriptRunner.BatchOptions) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var selected: Set<UUID> = []
    @State private var orderedScripts: [ScriptReference] = []
    @State private var stopOnFirstFailure = true
    @State private var clearLogBetweenScripts = false
    @State private var interScriptDelay: Double = 2.0

    var body: some View {
        VStack(spacing: 0) {
            // Header
            Text("Batch Run Scripts")
                .font(.headline)
                .padding(.top, 16)
                .padding(.bottom, 8)

            Divider()

            // Script list with checkboxes and drag-to-reorder
            List {
                ForEach(orderedScripts) { ref in
                    HStack {
                        Toggle(isOn: Binding(
                            get: { selected.contains(ref.id) },
                            set: { isOn in
                                if isOn { selected.insert(ref.id) }
                                else { selected.remove(ref.id) }
                            }
                        )) {
                            HStack(spacing: 4) {
                                Image(systemName: "doc.text")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                Text(ref.name + ".py")
                                    .font(.body)
                            }
                        }
                        .toggleStyle(.checkbox)
                        Spacer()
                        Image(systemName: "line.3.horizontal")
                            .foregroundStyle(.tertiary)
                    }
                }
                .onMove { from, to in
                    orderedScripts.move(fromOffsets: from, toOffset: to)
                }
            }
            .listStyle(.plain)
            .frame(minHeight: 120, maxHeight: 250)

            // Select All / Select None
            HStack(spacing: 12) {
                Button("Select All") {
                    selected = Set(orderedScripts.map(\.id))
                }
                .controlSize(.small)
                Button("Select None") {
                    selected.removeAll()
                }
                .controlSize(.small)
                Spacer()
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)

            Divider()

            // Options
            VStack(alignment: .leading, spacing: 8) {
                Text("Options:")
                    .font(.subheadline)
                    .fontWeight(.medium)

                Toggle("Stop on first failure", isOn: $stopOnFirstFailure)
                    .controlSize(.small)

                Toggle("Clear log between scripts", isOn: $clearLogBetweenScripts)
                    .controlSize(.small)

                HStack {
                    Text("Inter-script delay:")
                        .font(.body)
                    TextField("", value: $interScriptDelay, format: .number)
                        .frame(width: 50)
                        .textFieldStyle(.roundedBorder)
                    Text("seconds")
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)

            Divider()

            // Buttons
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Run \(selected.count) Script\(selected.count == 1 ? "" : "s")") {
                    let selectedScripts = orderedScripts.filter { selected.contains($0.id) }
                    var options = BatchScriptRunner.BatchOptions()
                    options.stopOnFirstFailure = stopOnFirstFailure
                    options.clearLogBetweenScripts = clearLogBetweenScripts
                    options.interScriptDelay = interScriptDelay
                    onRun(selectedScripts, options)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(selected.isEmpty)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
        }
        .frame(width: 400)
        .onAppear {
            orderedScripts = scripts
            selected = Set(scripts.map(\.id))
        }
    }
}
