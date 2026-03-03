import SwiftUI

/// Handles Ctrl+1–9 macro shortcuts via NSEvent local key monitor.
/// Ctrl+1-9 is used instead of Cmd+1-9 to avoid conflicts with macOS
/// Mission Control desktop switching shortcuts, and for cross-platform
/// compatibility (Ctrl is the universal modifier on Windows/Linux).
class AppDelegate: NSObject, NSApplicationDelegate {
    private var keyMonitor: Any?
    weak var macroStore: MacroStore?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSWindow.allowsAutomaticWindowTabbing = false

        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            guard flags == .control,
                  let chars = event.charactersIgnoringModifiers,
                  let digit = Int(chars), (1...9).contains(digit) else {
                return event
            }
            NotificationCenter.default.post(name: .runMacroShortcut, object: digit)
            return nil
        }
    }

    /// Builds an AppKit Macros menu with Ctrl+N key equivalents.
    func buildMacrosMenu() {
        guard let mainMenu = NSApp.mainMenu else { return }

        if let idx = mainMenu.items.firstIndex(where: { $0.submenu?.title == "Macros" }) {
            mainMenu.removeItem(at: idx)
        }

        let macrosMenu = NSMenu(title: "Macros")
        macrosMenu.autoenablesItems = false
        for n in 1...9 {
            guard let name = macroStore?.macroForShortcut(n)?.name else { continue }
            let item = NSMenuItem(title: "Run: \(name)", action: #selector(macroMenuAction(_:)), keyEquivalent: String(n))
            item.keyEquivalentModifierMask = .control
            item.tag = n
            item.target = self
            macrosMenu.addItem(item)
        }
        guard !macrosMenu.items.isEmpty else { return }

        let macrosItem = NSMenuItem()
        macrosItem.submenu = macrosMenu
        if let windowIdx = mainMenu.items.firstIndex(where: { $0.submenu?.title == "Window" }) {
            mainMenu.insertItem(macrosItem, at: windowIdx)
        } else {
            mainMenu.addItem(macrosItem)
        }
    }

    @objc func macroMenuAction(_ sender: NSMenuItem) {
        NotificationCenter.default.post(name: .runMacroShortcut, object: sender.tag)
    }
}

@main
struct MacTermApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var macroStore = MacroStore()
    @FocusedValue(\.sendFunction) var sendFunction
    @FocusedValue(\.closeSession) var closeSession
    @FocusedValue(\.toggleHexView) var toggleHexView
    @FocusedValue(\.toggleDecoderView) var toggleDecoderView
    @FocusedValue(\.reconnect) var reconnect
    @FocusedValue(\.sendBreak) var sendBreak
    @FocusedValue(\.sendFile) var sendFile
    @FocusedValue(\.toggleLogging) var toggleLogging
    @FocusedValue(\.toggleScriptPanel) var toggleScriptPanel
    @FocusedValue(\.isSessionConnected) var isSessionConnected
    @FocusedValue(\.toggleAutoReconnect) var toggleAutoReconnect
    @FocusedValue(\.fileTransfer) var fileTransfer
    @FocusedValue(\.isTransferIdle) var isTransferIdle
    @Environment(\.openWindow) private var openWindow

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(macroStore)
                .onAppear {
                    appDelegate.macroStore = macroStore
                    appDelegate.buildMacrosMenu()
                }
        }
        .commands {
            // MARK: About
            CommandGroup(replacing: .appInfo) {
                Button("About MacTerm") {
                    openWindow(id: "about")
                }
            }

            // MARK: File Menu
            CommandGroup(after: .newItem) {
                Button("New Connection") {
                    NotificationCenter.default.post(name: .showConnectionSheet, object: nil)
                }
                .keyboardShortcut("n", modifiers: [.command, .shift])

                Button("Close Session") {
                    closeSession?()
                }
                .keyboardShortcut("w")
                .disabled(closeSession == nil)
            }

            // MARK: Find
            CommandGroup(after: .textEditing) {
                Button("Find…") {
                    NSApp.sendAction(Selector(("performFindPanelAction:")), to: nil, from: nil)
                }
                .keyboardShortcut("f")
            }

            // MARK: View Menu
            CommandMenu("View") {
                Button(toggleHexView?.isOn == true ? "Hide Hex View" : "Show Hex View") {
                    toggleHexView?.toggle()
                }
                .keyboardShortcut("h", modifiers: [.command, .shift])
                .disabled(toggleHexView == nil)

                Button(toggleDecoderView?.isOn == true ? "Hide Decoder View" : "Show Decoder View") {
                    toggleDecoderView?.toggle()
                }
                .keyboardShortcut("d", modifiers: [.command, .shift])
                .disabled(toggleDecoderView == nil)

                Divider()

                Button(toggleScriptPanel?.isOn == true ? "Hide Script Panel" : "Show Script Panel") {
                    toggleScriptPanel?.toggle()
                }
                .keyboardShortcut("p", modifiers: [.command, .shift])
                .disabled(toggleScriptPanel == nil)
            }

            // MARK: Session Menu
            CommandMenu("Session") {
                Button(isSessionConnected == true ? "Disconnect" : "Reconnect") {
                    reconnect?()
                }
                .keyboardShortcut("r", modifiers: [.command, .shift])
                .disabled(reconnect == nil)

                Button("Send Break") {
                    sendBreak?()
                }
                .keyboardShortcut("b")
                .disabled(sendBreak == nil)

                Button("Send File…") {
                    sendFile?()
                }
                .disabled(sendFile == nil)

                Divider()

                Button(toggleAutoReconnect?.isOn == true ? "Disable Auto-Reconnect" : "Enable Auto-Reconnect") {
                    toggleAutoReconnect?.toggle()
                }
                .disabled(toggleAutoReconnect == nil)

                Divider()

                Button(toggleLogging?.isOn == true ? "Stop Logging" : "Start Logging") {
                    toggleLogging?.toggle()
                }
                .keyboardShortcut("l", modifiers: [.command, .shift])
                .disabled(toggleLogging == nil)
            }

            // MARK: Transfer Menu
            CommandMenu("Transfer") {
                Section("XMODEM") {
                    Button("XMODEM Send…") {
                        fileTransfer?(.xmodemSend)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)

                    Button("XMODEM Receive…") {
                        fileTransfer?(.xmodemReceive)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)
                }

                Section("YMODEM") {
                    Button("YMODEM Send…") {
                        fileTransfer?(.ymodemSend)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)

                    Button("YMODEM Receive…") {
                        fileTransfer?(.ymodemReceive)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)
                }

                Section("ZMODEM") {
                    Button("ZMODEM Send…") {
                        fileTransfer?(.zmodemSend)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)

                    Button("ZMODEM Receive…") {
                        fileTransfer?(.zmodemReceive)
                    }
                    .disabled(fileTransfer == nil || isTransferIdle != true)
                }
            }

            // MARK: Router Menu
            CommandMenu("Router") {
                Button("Stop All Routing") {
                    NotificationCenter.default.post(name: .stopAllRouting, object: nil)
                }
                .keyboardShortcut("k", modifiers: [.command, .shift])
            }

            // Macros menu is built via AppKit in AppDelegate.buildMacrosMenu()
            // (Ctrl+1-9 shortcuts handled by local key monitor + AppKit menu)
        }

        Settings {
            SettingsView()
        }

        Window("About MacTerm", id: "about") {
            AboutView()
        }
        .windowResizability(.contentSize)
        .windowStyle(.hiddenTitleBar)
    }
}

// MARK: - Notification Names

extension Notification.Name {
    static let showConnectionSheet = Notification.Name("showConnectionSheet")
    static let runMacroShortcut = Notification.Name("runMacroShortcut")
}
