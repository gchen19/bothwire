import SwiftUI

@main
struct MacTermApp: App {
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

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(macroStore)
        }
        .commands {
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

            // MARK: Macros Menu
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

// MARK: - Notification Names

extension Notification.Name {
    static let showConnectionSheet = Notification.Name("showConnectionSheet")
}
