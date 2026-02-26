import SwiftUI

@main
struct MacTermApp: App {
    @StateObject private var macroStore = MacroStore()
    @FocusedValue(\.sendFunction) var sendFunction

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(macroStore)
        }
        .commands {
            CommandGroup(replacing: .newItem) {
                // Cmd+N is handled by the toolbar button in ContentView
            }
            CommandGroup(after: .textEditing) {
                Button("Find…") {
                    NSApp.sendAction(Selector(("performFindPanelAction:")), to: nil, from: nil)
                }
                .keyboardShortcut("f")
            }

            CommandMenu("Router") {
                Button("Stop All Routing") {
                    NotificationCenter.default.post(name: .stopAllRouting, object: nil)
                }
                .keyboardShortcut("k", modifiers: [.command, .shift])
            }

            CommandMenu("Macros") {
                ForEach(1...9, id: \.self) { n in
                    if let macro = macroStore.macroForShortcut(n) {
                        Button("Run: \(macro.name)") {
                            if let send = sendFunction {
                                runMacro(macro, send: send)
                            }
                        }
                        .keyboardShortcut(KeyEquivalent(Character(String(n))), modifiers: .command)
                        .disabled(sendFunction == nil)
                    }
                }
            }
        }

        Settings {
            SettingsView()
        }
    }
}
