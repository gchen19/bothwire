import SwiftUI

/// Transfer progress state for the generic progress overlay.
enum TransferProgressState {
    case idle
    case active
    case completed
    case failed(String)
    case cancelled
}

/// Reusable progress overlay for YMODEM and ZMODEM file transfers.
struct TransferProgressView: View {
    let `protocol`: String
    let direction: String
    let progress: Double
    let detail: String
    let fileName: String
    let state: TransferProgressState
    let onCancel: () -> Void
    let onDismiss: () -> Void

    var body: some View {
        VStack(spacing: 12) {
            HStack {
                Image(systemName: direction == "Send" ? "arrow.up.doc" : "arrow.down.doc")
                Text("\(`protocol`) \(direction)")
                    .font(.headline)
            }

            if !fileName.isEmpty {
                Text(fileName)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }

            switch state {
            case .active:
                ProgressView(value: progress) {
                    Text(detail)
                        .font(.caption)
                        .monospacedDigit()
                }
                .progressViewStyle(.linear)

                Button("Cancel") {
                    onCancel()
                }
                .controlSize(.small)

            case .completed:
                Label("Transfer complete!", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
                Button("Done") {
                    onDismiss()
                }
                .controlSize(.small)

            case .failed(let message):
                Label(message, systemImage: "xmark.circle.fill")
                    .foregroundStyle(.red)
                    .font(.caption)
                    .lineLimit(2)
                Button("Dismiss") {
                    onDismiss()
                }
                .controlSize(.small)

            case .cancelled:
                Label("Transfer cancelled", systemImage: "xmark.circle")
                    .foregroundStyle(.orange)
                Button("Dismiss") {
                    onDismiss()
                }
                .controlSize(.small)

            case .idle:
                EmptyView()
            }
        }
        .padding()
        .frame(width: 280)
        .background(.regularMaterial)
        .cornerRadius(12)
        .shadow(radius: 8)
    }
}
