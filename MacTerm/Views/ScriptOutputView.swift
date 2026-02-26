import SwiftUI

/// Bottom panel showing script log messages, stdout/stderr, and state indicator.
/// Follows the same split-pane pattern as HexView.
struct ScriptOutputView: View {
    @ObservedObject var server: ScriptServer
    @ObservedObject var engine: ScriptEngine
    @State private var autoScroll = true

    var body: some View {
        VStack(spacing: 0) {
            // Header bar
            scriptToolbar

            Divider()

            // Log messages
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(server.logMessages) { msg in
                            logMessageRow(msg)
                                .id(msg.id)
                        }
                    }
                    .padding(8)
                }
                .onChange(of: server.logMessages.count) { _, _ in
                    if autoScroll, let last = server.logMessages.last {
                        proxy.scrollTo(last.id, anchor: .bottom)
                    }
                }
            }
            .font(.system(size: 12, design: .monospaced))
            .background(Color(nsColor: .textBackgroundColor))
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
}
