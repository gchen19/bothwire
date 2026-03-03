import SwiftUI

/// Compact bottom-strip view showing batch execution progress with per-script status pills.
/// Sits below the editor/log split so both panes remain visible during batch execution.
struct BatchProgressView: View {
    @ObservedObject var runner: BatchScriptRunner
    @State private var isExpanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Main header strip
            headerStrip
            // Horizontal status pills
            statusPills
            // Expandable per-script detail list
            if isExpanded {
                Divider()
                detailList
            }
            // Summary line when done
            if runner.state == .completed || runner.state == .stopped {
                summaryLine
            }
        }
        .background(.bar)
    }

    // MARK: - Header Strip

    private var headerStrip: some View {
        HStack(spacing: 6) {
            // Disclosure toggle
            Button(action: { withAnimation(.easeInOut(duration: 0.15)) { isExpanded.toggle() } }) {
                Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                    .font(.caption)
                    .frame(width: 20, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(isExpanded ? "Collapse details" : "Expand details")

            if runner.state == .running {
                let current = min(runner.currentIndex + 1, runner.entries.count)
                let total = runner.entries.count

                Text("Batch: \(current)/\(total)")
                    .font(.caption)
                    .fontWeight(.semibold)

                if runner.currentIndex < runner.entries.count {
                    Text("[\(runner.entries[runner.currentIndex].script.name).py]")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                ProgressView(value: runner.progress)
                    .frame(maxWidth: 100)

                Text("\(Int(runner.progress * 100))%")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .frame(width: 30, alignment: .trailing)

                Spacer()

                Button("Stop All") { runner.stopAll() }
                    .controlSize(.mini)
                    .tint(.red)
            } else if runner.state == .completed {
                Image(systemName: runner.failedCount > 0 ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                    .foregroundStyle(runner.failedCount > 0 ? .orange : .green)
                    .font(.caption)
                Text("Batch Complete")
                    .font(.caption)
                    .fontWeight(.semibold)
                Spacer()
                Button("Dismiss") { runner.reset() }
                    .controlSize(.mini)
            } else if runner.state == .stopped {
                Image(systemName: "stop.circle.fill")
                    .foregroundStyle(.red)
                    .font(.caption)
                Text("Batch Stopped")
                    .font(.caption)
                    .fontWeight(.semibold)
                Spacer()
                Button("Dismiss") { runner.reset() }
                    .controlSize(.mini)
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
    }

    // MARK: - Status Pills

    private var statusPills: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                ForEach(runner.entries) { entry in
                    pillView(entry)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
        }
    }

    private func pillView(_ entry: BatchScriptRunner.ScriptEntry) -> some View {
        HStack(spacing: 3) {
            pillIcon(entry.status)
            Text(entry.script.name)
                .font(.caption2)
                .lineLimit(1)
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .background(pillBackground(entry.status))
        .clipShape(RoundedRectangle(cornerRadius: 4))
    }

    private func pillIcon(_ status: BatchScriptRunner.ScriptStatus) -> some View {
        Group {
            switch status {
            case .pending:
                Text("\u{00B7}")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            case .running:
                Image(systemName: "play.fill")
                    .font(.system(size: 7))
                    .foregroundStyle(.blue)
            case .passed:
                Image(systemName: "checkmark")
                    .font(.system(size: 7))
                    .foregroundStyle(.green)
            case .failed:
                Image(systemName: "xmark")
                    .font(.system(size: 7))
                    .foregroundStyle(.red)
            case .skipped:
                Text("\u{2014}")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func pillBackground(_ status: BatchScriptRunner.ScriptStatus) -> Color {
        switch status {
        case .pending: return Color.secondary.opacity(0.08)
        case .running: return Color.blue.opacity(0.12)
        case .passed: return Color.green.opacity(0.12)
        case .failed: return Color.red.opacity(0.12)
        case .skipped: return Color.secondary.opacity(0.08)
        }
    }

    // MARK: - Detail List (expandable)

    private var detailList: some View {
        ScrollViewReader { proxy in
            List(runner.entries) { entry in
                detailRow(entry)
                    .id(entry.id)
            }
            .listStyle(.plain)
            .frame(maxHeight: 150)
            .onChange(of: runner.currentIndex) { _, newIndex in
                if newIndex < runner.entries.count {
                    withAnimation { proxy.scrollTo(runner.entries[newIndex].id, anchor: .center) }
                }
            }
        }
    }

    private func detailRow(_ entry: BatchScriptRunner.ScriptEntry) -> some View {
        HStack(spacing: 6) {
            detailIcon(entry.status)
                .frame(width: 14)
            Text(entry.script.name + ".py")
                .font(.caption)
                .lineLimit(1)
            Spacer()
            detailStatus(entry.status)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.vertical, 1)
    }

    private func detailIcon(_ status: BatchScriptRunner.ScriptStatus) -> some View {
        Group {
            switch status {
            case .pending:
                Text("\u{00B7}").foregroundStyle(.secondary)
            case .running:
                Image(systemName: "play.fill").foregroundStyle(.blue).font(.caption2)
            case .passed:
                Image(systemName: "checkmark").foregroundStyle(.green).font(.caption2)
            case .failed:
                Image(systemName: "xmark").foregroundStyle(.red).font(.caption2)
            case .skipped:
                Text("\u{2014}").foregroundStyle(.secondary)
            }
        }
    }

    private func detailStatus(_ status: BatchScriptRunner.ScriptStatus) -> some View {
        Group {
            switch status {
            case .pending: Text("pending")
            case .running: Text("running...")
            case .passed(let code, let dur): Text("exit \(code) (\(String(format: "%.1f", dur))s)")
            case .failed(let code, let dur): Text("exit \(code) (\(String(format: "%.1f", dur))s)").foregroundStyle(.red)
            case .skipped: Text("skipped")
            }
        }
    }

    // MARK: - Summary

    private var summaryLine: some View {
        HStack(spacing: 4) {
            Text("\(runner.passedCount) passed, \(runner.failedCount) failed\(runner.skippedCount > 0 ? ", \(runner.skippedCount) skipped" : "") — \(String(format: "%.1f", runner.totalDuration))s")
                .font(.caption2)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
    }
}
