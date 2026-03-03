import SwiftUI
import SwiftTerm
import UniformTypeIdentifiers

/// Container for SSH/Shell sessions that wraps TerminalWrapper with macro support.
struct ProcessSessionContainerView: View {
    let config: SessionConfig
    @ObservedObject var macroStore: MacroStore
    @EnvironmentObject private var sessionStore: SessionStore
    @State private var showMacroPopover = false
    @State private var coordinator: TerminalWrapper.Coordinator?
    @State private var processGeneration = 0
    @State private var processExited = false
    @State private var isDropTargeted = false
    @State private var showBinaryDropWarning = false

    var body: some View {
        TerminalWrapper(config: config, onCoordinatorReady: { coord in
            coordinator = coord
        }, onProcessExit: { exitCode in
            print("Session \(config.name) exited with code \(exitCode)")
            processExited = true
        }, onTitleChanged: { title in
            sessionStore.setTerminalTitle(title, for: config.id)
        })
        .id(processGeneration)
        .overlay {
            if isDropTargeted {
                RoundedRectangle(cornerRadius: 8)
                    .stroke(Color.accentColor, lineWidth: 3)
                    .padding(2)
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $isDropTargeted) { providers in
            guard let coordinator, !processExited else { return false }
            guard let provider = providers.first else { return false }
            _ = provider.loadObject(ofClass: URL.self) { url, _ in
                guard let url else { return }
                if isFileBinary(at: url) {
                    DispatchQueue.main.async { showBinaryDropWarning = true }
                    return
                }
                guard let content = try? String(contentsOf: url, encoding: .utf8),
                      let data = content.data(using: .utf8) else { return }
                DispatchQueue.main.async {
                    coordinator.sendToProcess(data)
                }
            }
            return true
        }
        .alert("Binary File", isPresented: $showBinaryDropWarning) {
            Button("OK") {}
        } message: {
            Text("Binary files cannot be sent directly to a terminal session. Use scp or sftp to transfer binary files over SSH.")
        }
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
        .focusedSceneValue(\.reconnect, reconnectProcess)
        .onReceive(NotificationCenter.default.publisher(for: .runMacroShortcut)) { note in
            guard let digit = note.object as? Int,
                  let macro = macroStore.macroForShortcut(digit),
                  let coordinator else { return }
            runMacro(macro) { data in
                coordinator.sendToProcess(data)
            }
        }
    }

    private func reconnectProcess() {
        processExited = false
        processGeneration += 1
    }
}
