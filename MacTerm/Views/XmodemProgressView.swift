import SwiftUI

/// Overlay showing XMODEM transfer progress.
struct XmodemProgressView: View {
    @ObservedObject var transfer: XmodemTransfer

    var body: some View {
        VStack(spacing: 12) {
            HStack {
                Image(systemName: transfer.direction == .send ? "arrow.up.doc" : "arrow.down.doc")
                Text("XMODEM \(transfer.direction == .send ? "Send" : "Receive")")
                    .font(.headline)
            }

            switch transfer.state {
            case .sending, .receiving:
                ProgressView(value: transfer.progress) {
                    Text("Block \(transfer.blockNumber)/\(transfer.totalBlocks)")
                        .font(.caption)
                        .monospacedDigit()
                }
                .progressViewStyle(.linear)

                Button("Cancel") {
                    transfer.cancel()
                }
                .controlSize(.small)

            case .completed:
                Label("Transfer complete!", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
                Button("Done") {
                    transfer.reset()
                }
                .controlSize(.small)

            case .failed(let message):
                Label(message, systemImage: "xmark.circle.fill")
                    .foregroundStyle(.red)
                    .font(.caption)
                    .lineLimit(2)
                Button("Dismiss") {
                    transfer.reset()
                }
                .controlSize(.small)

            case .cancelled:
                Label("Transfer cancelled", systemImage: "xmark.circle")
                    .foregroundStyle(.orange)
                Button("Dismiss") {
                    transfer.reset()
                }
                .controlSize(.small)

            case .idle:
                EmptyView()
            }
        }
        .padding()
        .frame(width: 260)
        .background(.regularMaterial)
        .cornerRadius(12)
        .shadow(radius: 8)
    }
}
