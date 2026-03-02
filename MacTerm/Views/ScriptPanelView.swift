import SwiftUI
import UniformTypeIdentifiers

/// Self-contained mini IDE panel combining script browsing, Python editor,
/// execution controls, and log output. Replaces the old ScriptOutputView +
/// scattered toolbar buttons.
struct ScriptPanelView: View {
    @ObservedObject var server: ScriptServer
    @ObservedObject var engine: ScriptEngine
    @ObservedObject var receiveBuffer: ScriptReceiveBuffer
    @ObservedObject var appearance: TerminalAppearance = .shared
    @StateObject private var scriptStore = ScriptStore()

    @State private var showSidebar = false
    @State private var selectedScript: ScriptReference?
    @State private var editorSource: String = ""
    @State private var isEdited: Bool = false
    @State private var activeTab: PanelTab = .log
    @State private var autoScroll = true

    /// Whether file transfer is active (passed from parent to disable run).
    var allTransfersIdle: Bool = true

    enum PanelTab: String, CaseIterable {
        case editor = "Editor"
        case log = "Log"
    }

    var body: some View {
        VStack(spacing: 0) {
            panelToolbar
            Divider()
            HStack(spacing: 0) {
                if showSidebar {
                    ScriptListView(
                        store: scriptStore,
                        selection: $selectedScript,
                        onRun: { ref in
                            loadScript(ref)
                            activeTab = .editor
                            runCurrentScript()
                        }
                    )
                    Divider()
                }
                tabContent
            }
        }
        .onChange(of: selectedScript) { _, newValue in
            if let ref = newValue {
                loadScript(ref)
                activeTab = .editor
            }
        }
    }

    // MARK: - Toolbar

    private var panelToolbar: some View {
        HStack(spacing: 6) {
            // Sidebar toggle
            Button(action: { withAnimation(.easeInOut(duration: 0.15)) { showSidebar.toggle() } }) {
                Image(systemName: "sidebar.left")
            }
            .controlSize(.small)
            .help(showSidebar ? "Hide script list" : "Show script list")

            // Current file name
            if let ref = selectedScript {
                Text(ref.name + ".py")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)

                if isEdited {
                    Circle()
                        .fill(Color.orange)
                        .frame(width: 6, height: 6)
                        .help("Unsaved changes")
                }
            }

            // Open file button
            Button(action: openFile) {
                Image(systemName: "folder")
            }
            .controlSize(.small)
            .help("Open a script file")

            Divider()
                .frame(height: 14)

            // State indicator
            stateIndicator

            // Execution controls
            executionControls

            Spacer()

            // Tab picker
            Picker("", selection: $activeTab) {
                ForEach(PanelTab.allCases, id: \.self) { tab in
                    Text(tab.rawValue).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .frame(width: 130)

            Divider()
                .frame(height: 14)

            // Auto-scroll (log tab)
            Toggle(isOn: $autoScroll) {
                Image(systemName: "arrow.down.to.line")
            }
            .toggleStyle(.button)
            .controlSize(.small)
            .help("Auto-scroll log")

            // Copy all log
            Button(action: copyAllToClipboard) {
                Image(systemName: "doc.on.doc")
            }
            .controlSize(.small)
            .help("Copy log to clipboard")

            // Clear log
            Button(action: { server.clearLog() }) {
                Image(systemName: "trash")
            }
            .controlSize(.small)
            .help("Clear log")
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(.bar)
    }

    // MARK: - State Indicator

    private var stateIndicator: some View {
        HStack(spacing: 4) {
            Circle()
                .fill(stateColor)
                .frame(width: 8, height: 8)
            Text(stateText)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private var stateColor: Color {
        switch server.scriptState {
        case .idle: return .gray
        case .running: return .green
        case .paused: return .orange
        case .stopped: return .red
        }
    }

    private var stateText: String {
        switch server.scriptState {
        case .idle: return "Idle"
        case .running: return "Running"
        case .paused: return "Paused"
        case .stopped: return "Stopped"
        }
    }

    // MARK: - Execution Controls

    @ViewBuilder
    private var executionControls: some View {
        // Play / Run
        Button(action: runCurrentScript) {
            Image(systemName: "play.fill")
        }
        .controlSize(.small)
        .help("Run script")
        .disabled(!scriptIdle || !allTransfersIdle || selectedScript == nil)
        .tint(scriptTint)

        // Pause (when running)
        if server.scriptState == .running {
            Button(action: { engine.pause() }) {
                Image(systemName: "pause.fill")
            }
            .controlSize(.small)
            .help("Pause")
            .tint(scriptTint)
        }

        // Resume + Step (when paused)
        if server.scriptState == .paused {
            Button(action: { engine.resume() }) {
                Image(systemName: "play.fill")
            }
            .controlSize(.small)
            .help("Resume")
            .tint(scriptTint)

            Button(action: { engine.step() }) {
                Image(systemName: "forward.frame.fill")
            }
            .controlSize(.small)
            .help("Step")
            .tint(scriptTint)
        }

        // Stop (when running or paused)
        if server.scriptState == .running || server.scriptState == .paused {
            Button(action: { engine.stop() }) {
                Image(systemName: "stop.fill")
            }
            .controlSize(.small)
            .help("Stop")
            .tint(scriptTint)
        }
    }

    // MARK: - Tab Content

    @ViewBuilder
    private var tabContent: some View {
        switch activeTab {
        case .editor:
            if selectedScript != nil {
                ScriptEditorView(source: $editorSource, isEdited: $isEdited)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                editorPlaceholder
            }
        case .log:
            ScriptLogTextView(
                messages: server.logMessages,
                autoScroll: autoScroll,
                backgroundColor: appearance.nsBackground,
                defaultTextColor: appearance.nsForeground
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var editorPlaceholder: some View {
        VStack(spacing: 8) {
            Spacer()
            Image(systemName: "applescript")
                .font(.largeTitle)
                .foregroundStyle(.tertiary)
            Text("Open a script to edit")
                .font(.caption)
                .foregroundStyle(.tertiary)
            Button("Open...") { openFile() }
                .controlSize(.small)
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - Script Helpers

    private var scriptIsActive: Bool {
        server.scriptState == .running || server.scriptState == .paused
    }

    private var scriptTint: Color? {
        switch server.scriptState {
        case .running: return .green
        case .paused: return .orange
        default: return nil
        }
    }

    private var scriptIdle: Bool {
        if case .idle = engine.state { return true }
        if case .finished = engine.state { return true }
        if case .failed = engine.state { return true }
        return false
    }

    private func loadScript(_ ref: ScriptReference) {
        let url = ref.url
        _ = url.startAccessingSecurityScopedResource()
        defer { url.stopAccessingSecurityScopedResource() }

        editorSource = (try? String(contentsOf: url, encoding: .utf8)) ?? ""
        isEdited = false
        scriptStore.touch(ref)
    }

    private func openFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [
            UTType(filenameExtension: "py") ?? .data,
            .data,
        ]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        if panel.runModal() == .OK, let url = panel.url {
            scriptStore.add(url)
            selectedScript = scriptStore.scripts.first(where: { $0.url == url })
        }
    }

    func runCurrentScript() {
        guard let ref = selectedScript else { return }

        // Reset engine if a previous script finished
        if case .finished = engine.state { engine.reset() }
        if case .failed = engine.state { engine.reset() }

        receiveBuffer.clear()
        activeTab = .log

        let url = ref.url
        if isEdited {
            // Write unsaved edits to a temp file and run that
            engine.runScriptFromSource(editorSource, originalURL: url, socketPath: server.socketPath)
        } else {
            _ = url.startAccessingSecurityScopedResource()
            defer { url.stopAccessingSecurityScopedResource() }
            engine.scriptURL = url
            engine.runScript(at: url, socketPath: server.socketPath)
        }
    }

    private func copyAllToClipboard() {
        let text = server.logMessages.map { msg in
            let prefix: String
            switch msg.level {
            case .pass: prefix = "[PASS]"
            case .fail: prefix = "[FAIL]"
            case .warning: prefix = "[WARN]"
            case .error: prefix = "[ERROR]"
            case .info: prefix = "[INFO]"
            case .stdout: prefix = "[OUT]"
            case .stderr: prefix = "[ERR]"
            }
            return "\(prefix) \(msg.text)"
        }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}
