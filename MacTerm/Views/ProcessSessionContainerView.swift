import SwiftUI
import SwiftTerm

/// Container for SSH/Shell sessions that wraps TerminalWrapper with macro support.
struct ProcessSessionContainerView: View {
    let config: SessionConfig
    @ObservedObject var macroStore: MacroStore
    @State private var showMacroPopover = false
    @State private var coordinator: TerminalWrapper.Coordinator?
    @State private var processGeneration = 0
    @State private var processExited = false

    var body: some View {
        TerminalWrapper(config: config, onCoordinatorReady: { coord in
            coordinator = coord
        }) { exitCode in
            print("Session \(config.name) exited with code \(exitCode)")
            processExited = true
        }
        .id(processGeneration)
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
                Button(action: reconnectProcess) {
                    Label("Reconnect", systemImage: "arrow.counterclockwise")
                }
                .help("Restart the session")
                .disabled(!processExited)

                Button(action: { showMacroPopover = true }) {
                    Label("Macros", systemImage: "text.line.first.and.arrowtriangle.forward")
                }
                .help("Run macros")
                .popover(isPresented: $showMacroPopover) {
                    MacroListView(macroStore: macroStore) { macro in
                        showMacroPopover = false
                        guard let coordinator else { return }
                        runMacro(macro) { data in
                            coordinator.sendToProcess(data)
                        }
                    }
                }
            }
        }
        .focusedSceneValue(\.sendFunction) { [weak coordinator] data in
            coordinator?.sendToProcess(data)
        }
    }

    private func reconnectProcess() {
        processExited = false
        processGeneration += 1
    }
}
