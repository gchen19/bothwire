import SwiftUI

@main
struct MacTermApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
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
        }

        Settings {
            SettingsView()
        }
    }
}
