import SwiftUI
import SwiftTerm

/// Wraps SwiftTerm's LocalProcessTerminalView for use in SwiftUI.
struct TerminalWrapper: NSViewRepresentable {
    let config: SessionConfig
    @ObservedObject var appearance = TerminalAppearance.shared
    var onCoordinatorReady: ((Coordinator) -> Void)?
    var onProcessExit: ((Int32) -> Void)?
    var onTitleChanged: ((String) -> Void)?

    func makeCoordinator() -> Coordinator {
        Coordinator(onProcessExit: onProcessExit, onTitleChanged: onTitleChanged)
    }

    func makeNSView(context: Context) -> LocalProcessTerminalView {
        let terminalView = LocalProcessTerminalView(frame: .zero)
        terminalView.processDelegate = context.coordinator
        context.coordinator.terminalView = terminalView

        // Notify parent that coordinator is ready
        DispatchQueue.main.async {
            onCoordinatorReady?(context.coordinator)
        }

        // Apply appearance
        applyAppearance(to: terminalView)

        // Set up right-click context menu
        let menu = NSMenu()
        menu.addItem(NSMenuItem(title: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem(title: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem.separator())
        menu.addItem(NSMenuItem(title: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: ""))
        menu.addItem(NSMenuItem.separator())
        menu.addItem(NSMenuItem(title: "Find…", action: Selector(("performFindPanelAction:")), keyEquivalent: ""))
        terminalView.menu = menu

        // Launch the process
        let info = config.processInfo
        terminalView.startProcess(
            executable: info.executable,
            args: info.args,
            environment: nil,
            execName: nil
        )

        // Become first responder once added to window
        DispatchQueue.main.async {
            terminalView.window?.makeFirstResponder(terminalView)
        }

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
        var onTitleChanged: ((String) -> Void)?

        init(onProcessExit: ((Int32) -> Void)?, onTitleChanged: ((String) -> Void)?) {
            self.onProcessExit = onProcessExit
            self.onTitleChanged = onTitleChanged
        }

        /// Sends data to the running process (used by macros).
        func sendToProcess(_ data: Data) {
            let bytes = [UInt8](data)
            terminalView?.send(bytes)
        }

        // TODO: Add user preference toggle to re-enable audible/visual bell
        func bell(source: TerminalView) {}

        func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {}

        func setTerminalTitle(source: LocalProcessTerminalView, title: String) {
            DispatchQueue.main.async { [weak self] in
                self?.onTitleChanged?(title)
            }
        }

        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}

        func processTerminated(source: TerminalView, exitCode: Int32?) {
            if let code = exitCode {
                onProcessExit?(code)
            }
        }
    }
}
