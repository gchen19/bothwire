import SwiftUI
import SwiftTerm

/// Wraps SwiftTerm's LocalProcessTerminalView for use in SwiftUI.
struct TerminalWrapper: NSViewRepresentable {
    let config: SessionConfig
    @ObservedObject var appearance = TerminalAppearance.shared
    var onProcessExit: ((Int32) -> Void)?

    func makeCoordinator() -> Coordinator {
        Coordinator(onProcessExit: onProcessExit)
    }

    func makeNSView(context: Context) -> LocalProcessTerminalView {
        let terminalView = LocalProcessTerminalView(frame: .zero)
        terminalView.processDelegate = context.coordinator
        context.coordinator.terminalView = terminalView

        // Apply appearance
        applyAppearance(to: terminalView)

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
        applyAppearance(to: nsView)
    }

    private func applyAppearance(to view: LocalProcessTerminalView) {
        view.font = appearance.nsFont
        view.nativeBackgroundColor = appearance.nsBackground
        view.nativeForegroundColor = appearance.nsForeground
        view.caretColor = appearance.nsCursor
        view.selectedTextBackgroundColor = appearance.nsSelection
    }

    class Coordinator: NSObject, LocalProcessTerminalViewDelegate {
        weak var terminalView: LocalProcessTerminalView?
        var onProcessExit: ((Int32) -> Void)?

        init(onProcessExit: ((Int32) -> Void)?) {
            self.onProcessExit = onProcessExit
        }

        func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {}

        func setTerminalTitle(source: LocalProcessTerminalView, title: String) {}

        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}

        func processTerminated(source: TerminalView, exitCode: Int32?) {
            if let code = exitCode {
                onProcessExit?(code)
            }
        }
    }
}
