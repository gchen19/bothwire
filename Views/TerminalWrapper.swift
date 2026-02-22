import SwiftUI
import SwiftTerm

/// Wraps SwiftTerm's LocalProcessTerminalView for use in SwiftUI.
struct TerminalWrapper: NSViewRepresentable {
    let config: SessionConfig
    var onProcessExit: ((Int32) -> Void)?

    func makeCoordinator() -> Coordinator {
        Coordinator(onProcessExit: onProcessExit)
    }

    func makeNSView(context: Context) -> LocalProcessTerminalView {
        let terminalView = LocalProcessTerminalView(frame: .zero)
        terminalView.processDelegate = context.coordinator
        context.coordinator.terminalView = terminalView

        // Appearance
        let fontSize: CGFloat = 14
        terminalView.font = NSFont.monospacedSystemFont(ofSize: fontSize, weight: .regular)
        terminalView.nativeForegroundColor = NSColor(red: 0.9, green: 0.9, blue: 0.9, alpha: 1.0)
        terminalView.nativeBackgroundColor = NSColor(red: 0.12, green: 0.12, blue: 0.14, alpha: 1.0)
        terminalView.caretColor = NSColor(red: 0.4, green: 0.8, blue: 1.0, alpha: 1.0)
        terminalView.selectedTextBackgroundColor = NSColor(red: 0.3, green: 0.4, blue: 0.55, alpha: 1.0)

        // Launch the process
        let info = config.processInfo
        terminalView.startProcess(
            executable: info.executable,
            args: info.args,
            environment: nil,
            execName: nil
        )

        return terminalView
    }

    func updateNSView(_ nsView: LocalProcessTerminalView, context: Context) {
        // No dynamic updates needed for now.
        // If you want to support resizing or font changes, handle them here.
    }

    class Coordinator: NSObject, LocalProcessTerminalViewDelegate {
        weak var terminalView: LocalProcessTerminalView?
        var onProcessExit: ((Int32) -> Void)?

        init(onProcessExit: ((Int32) -> Void)?) {
            self.onProcessExit = onProcessExit
        }

        func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {
            // Terminal was resized — no action needed, SwiftTerm handles it.
        }

        func setTerminalTitle(source: LocalProcessTerminalView, title: String) {
            // Could update the window/tab title here.
        }

        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {
            // Could track CWD changes here.
        }

        func processTerminated(source: TerminalView, exitCode: Int32?) {
            if let code = exitCode {
                onProcessExit?(code)
            }
        }
    }
}
