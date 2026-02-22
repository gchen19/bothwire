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
        }

        Settings {
            SettingsView()
        }
    }
}
