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
    @StateObject private var batchRunner = BatchScriptRunner()
    @StateObject private var batchConfigStore = BatchConfigStore()

    @State private var showSidebar = false
    @State private var selectedScript: ScriptReference?
    @State private var editorSource: String = ""
    @State private var isEdited: Bool = false
    @State private var showEditor = true
    @State private var showLog = true
    @State private var editorWidthFraction: CGFloat = 0.5
    @State private var dragAnchorFraction: CGFloat = 0.5
    @State private var autoScroll = true
    @State private var showBatchSheet = false

    /// Whether file transfer is active (passed from parent to disable run).
    var allTransfersIdle: Bool = true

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
                            showEditor = true
                            runCurrentScript()
                        },
                        onBatchRun: { showBatchSheet = true },
                        isBatchRunning: batchRunner.state == .running
                    )
                    Divider()
                }
                splitContent
            }
            // Batch progress strip at bottom (editor/log stay visible)
            if batchRunner.state != .idle {
                Divider()
                BatchProgressView(runner: batchRunner)
            }
        }
        .onChange(of: selectedScript) { _, newValue in
            if let ref = newValue {
                loadScript(ref)
                showEditor = true
            }
        }
        .sheet(isPresented: $showBatchSheet) {
            BatchSelectionSheet(store: batchConfigStore) { scripts, options in
                startBatch(scripts: scripts, options: options)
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

            // Save button
            Button(action: saveScript) {
                Image(systemName: "square.and.arrow.down")
            }
            .controlSize(.small)
            .help("Save (⌘S)")
            .disabled(!isEdited || selectedScript == nil)
            .keyboardShortcut("s")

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

            // Pane toggles
            Button(action: {
                withAnimation(.easeInOut(duration: 0.15)) {
                    showEditor.toggle()
                    if showEditor { editorWidthFraction = 0.5; dragAnchorFraction = 0.5 }
                }
            }) {
                Image(systemName: showEditor ? "doc.text.fill" : "doc.text")
            }
            .controlSize(.small)
            .help("Toggle editor pane")

            Button(action: {
                withAnimation(.easeInOut(duration: 0.15)) {
                    showLog.toggle()
                    if showLog { editorWidthFraction = 0.5; dragAnchorFraction = 0.5 }
                }
            }) {
                Image(systemName: showLog ? "list.bullet.rectangle.fill" : "list.bullet.rectangle")
            }
            .controlSize(.small)
            .help("Toggle log pane")

            Divider()
                .frame(height: 14)

            // Auto-scroll (log pane)
            Toggle(isOn: $autoScroll) {
                Image(systemName: "arrow.down.to.line")
            }
            .toggleStyle(.button)
            .controlSize(.small)
            .help("Auto-scroll log")

            // Save log to file
            Button(action: saveLogToFile) {
                Image(systemName: "arrow.down.doc")
            }
            .controlSize(.small)
            .help("Save log to file")
            .disabled(server.logMessages.isEmpty)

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
        .disabled(!scriptIdle || !allTransfersIdle || selectedScript == nil || batchRunner.state == .running)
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
                Image(systemName: "play.circle.fill")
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

    // MARK: - Split Content

    private static let splitterWidth: CGFloat = 8

    @ViewBuilder
    private var splitContent: some View {
        GeometryReader { geo in
            let available = geo.size.width - (showEditor && showLog ? Self.splitterWidth : 0)
            HStack(spacing: 0) {
                if showEditor {
                    editorPane
                        .frame(
                            width: showLog ? available * editorWidthFraction : nil,
                            height: geo.size.height
                        )
                        .frame(maxWidth: showLog ? nil : .infinity)
                        .clipped()
                }
                if showEditor && showLog {
                    verticalSplitter(totalWidth: geo.size.width)
                }
                if showLog {
                    logPane
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
    }

    @ViewBuilder
    private var editorPane: some View {
        if selectedScript != nil {
            ScriptEditorView(source: $editorSource, isEdited: $isEdited)
        } else {
            editorPlaceholder
        }
    }

    private var logPane: some View {
        ScriptLogTextView(
            messages: server.logMessages,
            autoScroll: autoScroll,
            backgroundColor: appearance.nsBackground,
            defaultTextColor: appearance.nsForeground
        )
    }

    private func verticalSplitter(totalWidth: CGFloat) -> some View {
        ZStack {
            Rectangle()
                .fill(Color(nsColor: .separatorColor))
                .frame(width: 1)
            VStack {
                Spacer()
                RoundedRectangle(cornerRadius: 1.5)
                    .fill(Color.secondary.opacity(0.5))
                    .frame(width: 3, height: 36)
                Spacer()
            }
        }
        .frame(width: Self.splitterWidth)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 1)
                .onChanged { value in
                    let newFraction = dragAnchorFraction + value.translation.width / totalWidth
                    editorWidthFraction = min(max(newFraction, 0.03), 0.97)
                }
                .onEnded { _ in
                    if editorWidthFraction < 0.08 {
                        withAnimation(.easeInOut(duration: 0.15)) { showEditor = false }
                        editorWidthFraction = 0.5
                        dragAnchorFraction = 0.5
                    } else if editorWidthFraction > 0.92 {
                        withAnimation(.easeInOut(duration: 0.15)) { showLog = false }
                        editorWidthFraction = 0.5
                        dragAnchorFraction = 0.5
                    } else {
                        dragAnchorFraction = editorWidthFraction
                    }
                }
        )
        .onHover { hovering in
            if hovering { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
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

    private func saveScript() {
        guard let ref = selectedScript, isEdited else { return }
        let url = ref.url
        _ = url.startAccessingSecurityScopedResource()
        defer { url.stopAccessingSecurityScopedResource() }
        do {
            try editorSource.write(to: url, atomically: true, encoding: .utf8)
            isEdited = false
        } catch {
            server.addLog("Failed to save: \(error.localizedDescription)", level: .error)
        }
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
        showLog = true

        // Auto-save before running so the script runs from its original
        // directory (preserving PYTHONPATH auto-discovery).
        if isEdited { saveScript() }

        let url = ref.url
        _ = url.startAccessingSecurityScopedResource()
        defer { url.stopAccessingSecurityScopedResource() }
        engine.scriptURL = url
        engine.runScript(at: url, socketPath: server.socketPath)
    }

    private func copyAllToClipboard() {
        let text = server.logMessages.map { msg in
            CompanionLogger.formatScriptLogMessage(msg)
        }.joined(separator: "\n")
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    // MARK: - Batch

    private func startBatch(scripts: [ScriptReference], options: BatchScriptRunner.BatchOptions) {
        batchRunner.wire(engine: engine, server: server, receiveBuffer: receiveBuffer)
        batchRunner.options = options
        batchRunner.configure(scripts: scripts)
        showLog = true
        showEditor = true
        editorWidthFraction = 0.5
        dragAnchorFraction = 0.5
        batchRunner.start()
    }

    // MARK: - Save Log

    private func saveLogToFile() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "script-log.log"
        panel.allowedContentTypes = [.data]

        // HTML checkbox
        let checkbox = NSButton(checkboxWithTitle: "Also save HTML companion", target: nil, action: nil)
        checkbox.state = .off
        panel.accessoryView = checkbox

        guard panel.runModal() == .OK, let url = panel.url else { return }

        // Write plain text log
        let plainText = server.logMessages.map { msg in
            CompanionLogger.formatScriptLogMessage(msg)
        }.joined(separator: "\n")
        do {
            try plainText.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            server.addLog("Failed to save log: \(error.localizedDescription)", level: .error)
            return
        }

        // Optionally write HTML companion
        if checkbox.state == .on {
            let htmlURL = CompanionLogger.companionURL(url, suffix: "script", ext: "html")
            let title = url.deletingPathExtension().lastPathComponent
            var html = CompanionLogger.scriptHtmlHeader(title)
            for msg in server.logMessages {
                html += "\n" + CompanionLogger.formatScriptLogMessageHTML(msg)
            }
            html += "\n" + CompanionLogger.htmlFooter(title)
            do {
                try html.write(to: htmlURL, atomically: true, encoding: .utf8)
            } catch {
                server.addLog("Failed to save HTML log: \(error.localizedDescription)", level: .error)
            }
        }

        server.addLog("Log saved to \(url.lastPathComponent)", level: .info)
    }
}
