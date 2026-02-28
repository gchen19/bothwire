import SwiftUI

/// Bottom panel showing script log messages, stdout/stderr, and state indicator.
/// Follows the same split-pane pattern as HexView.
struct ScriptOutputView: View {
    @ObservedObject var server: ScriptServer
    @ObservedObject var engine: ScriptEngine
    @ObservedObject var appearance = TerminalAppearance.shared
    @State private var autoScroll = true
    @State private var showScriptSource = false

    var body: some View {
        VStack(spacing: 0) {
            // Header bar
            scriptToolbar

            // Collapsible script source viewer
            if !engine.scriptSource.isEmpty {
                Divider()
                scriptSourcePanel
            }

            Divider()

            // Log messages — NSTextView for full text selection support
            ScriptLogTextView(
                messages: server.logMessages,
                autoScroll: autoScroll,
                backgroundColor: appearance.nsBackground,
                defaultTextColor: appearance.nsForeground
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Toolbar

    private var scriptToolbar: some View {
        HStack(spacing: 8) {
            // State indicator
            stateIndicator

            Spacer()

            // Auto-scroll toggle
            Toggle(isOn: $autoScroll) {
                Image(systemName: "arrow.down.to.line")
            }
            .toggleStyle(.button)
            .controlSize(.small)
            .help("Auto-scroll")

            // Copy all
            Button(action: { copyAllToClipboard() }) {
                Image(systemName: "doc.on.doc")
            }
            .controlSize(.small)
            .help("Copy all to clipboard")

            // Clear button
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

    // MARK: - Script Source Panel

    private var scriptSourcePanel: some View {
        VStack(spacing: 0) {
            // Clickable header to toggle
            Button(action: { withAnimation(.easeInOut(duration: 0.15)) { showScriptSource.toggle() } }) {
                HStack(spacing: 4) {
                    Image(systemName: showScriptSource ? "chevron.down" : "chevron.right")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .frame(width: 12)
                    Image(systemName: "doc.text")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Text(engine.scriptName)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Spacer()
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .background(.bar)

            if showScriptSource {
                ScrollView([.horizontal, .vertical]) {
                    Text(engine.scriptSource)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 200)
                .background(Color(nsColor: .textBackgroundColor).opacity(0.5))
            }
        }
    }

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

    // MARK: - Log Message Row

    private func logMessageRow(_ msg: ScriptServer.LogMessage) -> some View {
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: iconName(for: msg.level))
                .foregroundColor(iconColor(for: msg.level))
                .frame(width: 14)

            Text(msg.text)
                .foregroundColor(textColor(for: msg.level))
                .textSelection(.enabled)

            Spacer()
        }
        .padding(.vertical, 1)
    }

    private func iconName(for level: ScriptServer.LogLevel) -> String {
        switch level {
        case .info: return "info.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .error: return "xmark.circle.fill"
        case .pass: return "checkmark.circle.fill"
        case .fail: return "xmark.circle.fill"
        case .stdout: return "chevron.right"
        case .stderr: return "exclamationmark.chevron.right"
        }
    }

    private func iconColor(for level: ScriptServer.LogLevel) -> Color {
        switch level {
        case .info: return .blue
        case .warning: return .yellow
        case .error, .fail: return .red
        case .pass: return .green
        case .stdout: return .secondary
        case .stderr: return .orange
        }
    }

    private func textColor(for level: ScriptServer.LogLevel) -> Color {
        switch level {
        case .error, .fail: return .red
        case .stderr: return .orange
        default: return .primary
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

// MARK: - NSTextView wrapper for selectable, colored log output

/// Wraps an NSTextView to display script log messages with full text
/// selection, copy support (Cmd+C), and per-line coloring.
struct ScriptLogTextView: NSViewRepresentable {
    let messages: [ScriptServer.LogMessage]
    let autoScroll: Bool
    var backgroundColor: NSColor = .textBackgroundColor
    var defaultTextColor: NSColor = .labelColor

    func makeNSView(context: Context) -> NSScrollView {
        let textView = NSTextView()
        textView.isEditable = false
        textView.isSelectable = true
        textView.isRichText = true
        textView.backgroundColor = backgroundColor
        textView.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        textView.textContainerInset = NSSize(width: 8, height: 8)
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true

        let scrollView = NSScrollView()
        scrollView.documentView = textView
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        context.coordinator.textView = textView
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = context.coordinator.textView else { return }

        // Keep background in sync with appearance
        textView.backgroundColor = backgroundColor

        // Only rebuild when message count or default text color changes
        let newCount = messages.count
        let colorChanged = context.coordinator.lastTextColor != defaultTextColor
        guard newCount != context.coordinator.lastCount || colorChanged else { return }
        context.coordinator.lastCount = newCount
        context.coordinator.lastTextColor = defaultTextColor

        let attributed = NSMutableAttributedString()
        let defaultFont = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        let defaultParagraph = NSMutableParagraphStyle()
        defaultParagraph.lineSpacing = 2

        for msg in messages {
            // Icon prefix
            let icon: String
            let color: NSColor
            switch msg.level {
            case .info:    icon = "ℹ "; color = .systemBlue
            case .warning: icon = "⚠ "; color = .systemYellow
            case .error:   icon = "✘ "; color = .systemRed
            case .pass:    icon = "✔ "; color = .systemGreen
            case .fail:    icon = "✘ "; color = .systemRed
            case .stdout:  icon = "› "; color = .secondaryLabelColor
            case .stderr:  icon = "! "; color = .systemOrange
            }

            let iconAttr = NSAttributedString(string: icon, attributes: [
                .foregroundColor: color,
                .font: defaultFont,
                .paragraphStyle: defaultParagraph,
            ])

            let textColor: NSColor
            switch msg.level {
            case .error, .fail: textColor = .systemRed
            case .stderr: textColor = .systemOrange
            default: textColor = defaultTextColor
            }

            let textAttr = NSAttributedString(string: msg.text + "\n", attributes: [
                .foregroundColor: textColor,
                .font: defaultFont,
                .paragraphStyle: defaultParagraph,
            ])

            attributed.append(iconAttr)
            attributed.append(textAttr)
        }

        textView.textStorage?.setAttributedString(attributed)

        if autoScroll {
            textView.scrollToEndOfDocument(nil)
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    class Coordinator {
        weak var textView: NSTextView?
        var lastCount = 0
        var lastTextColor: NSColor?
    }
}
