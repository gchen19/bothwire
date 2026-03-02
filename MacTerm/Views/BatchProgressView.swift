import SwiftUI

/// Shows batch execution progress with per-script status and summary.
struct BatchProgressView: View {
    @ObservedObject var runner: BatchScriptRunner

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Header with progress
            batchHeader
            Divider()

            // Per-script status list
            ScrollViewReader { proxy in
                List(Array(runner.entries.enumerated()), id: \.element.id) { index, entry in
                    scriptStatusRow(entry, index: index)
                        .id(entry.id)
                }
                .listStyle(.plain)
                .onChange(of: runner.currentIndex) { _, newIndex in
                    if newIndex < runner.entries.count {
                        withAnimation {
                            proxy.scrollTo(runner.entries[newIndex].id, anchor: .center)
                        }
                    }
                }
            }

            // Summary footer (when completed or stopped)
            if runner.state == .completed || runner.state == .stopped {
                Divider()
                summaryFooter
            }
        }
    }

    // MARK: - Header

    private var batchHeader: some View {
        HStack(spacing: 8) {
            if runner.state == .running {
                let current = runner.currentIndex + 1
                let total = runner.entries.count
                let name = runner.entries[runner.currentIndex].script.name

                Text("Batch: \(current)/\(total)")
                    .font(.caption)
                    .fontWeight(.semibold)

                Text("[\(name).py]")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)

                ProgressView(value: runner.progress)
                    .frame(maxWidth: 120)

                Text("\(Int(runner.progress * 100))%")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .frame(width: 32, alignment: .trailing)

                Spacer()

                Button("Stop All") {
                    runner.stopAll()
                }
                .controlSize(.small)
                .tint(.red)
            } else if runner.state == .completed {
                Image(systemName: runner.failedCount > 0 ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                    .foregroundStyle(runner.failedCount > 0 ? .orange : .green)
                Text("Batch Complete")
                    .font(.caption)
                    .fontWeight(.semibold)
                Spacer()
            } else if runner.state == .stopped {
                Image(systemName: "stop.circle.fill")
                    .foregroundStyle(.red)
                Text("Batch Stopped")
                    .font(.caption)
                    .fontWeight(.semibold)
                Spacer()
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.bar)
    }

    // MARK: - Script Status Row

    private func scriptStatusRow(_ entry: BatchScriptRunner.ScriptEntry, index: Int) -> some View {
        HStack(spacing: 6) {
            statusIcon(entry.status)
                .frame(width: 16)

            Text(entry.script.name + ".py")
                .font(.caption)
                .lineLimit(1)

            Spacer()

            statusDetail(entry.status)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
    }

    private func statusIcon(_ status: BatchScriptRunner.ScriptStatus) -> some View {
        Group {
            switch status {
            case .pending:
                Text("\u{00B7}")
                    .foregroundStyle(.secondary)
            case .running:
                Image(systemName: "play.fill")
                    .foregroundStyle(.blue)
                    .font(.caption2)
            case .passed:
                Image(systemName: "checkmark")
                    .foregroundStyle(.green)
                    .font(.caption2)
            case .failed:
                Image(systemName: "xmark")
                    .foregroundStyle(.red)
                    .font(.caption2)
            case .skipped:
                Text("\u{2014}")
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func statusDetail(_ status: BatchScriptRunner.ScriptStatus) -> some View {
        Group {
            switch status {
            case .pending:
                Text("pending")
            case .running:
                Text("running...")
            case .passed(let exitCode, let duration):
                Text("exit \(exitCode) (\(String(format: "%.1f", duration))s)")
            case .failed(let exitCode, let duration):
                Text("exit \(exitCode) (\(String(format: "%.1f", duration))s)")
                    .foregroundStyle(.red)
            case .skipped:
                Text("skipped")
            }
        }
    }

    // MARK: - Summary Footer

    private var summaryFooter: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Batch \(runner.state == .stopped ? "stopped" : "complete"): \(runner.passedCount) passed, \(runner.failedCount) failed, \(runner.skippedCount) skipped")
                .font(.caption)
                .fontWeight(.medium)

            Text("Total time: \(String(format: "%.1f", runner.totalDuration)) seconds")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
    }
}
