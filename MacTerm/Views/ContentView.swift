import SwiftUI

struct ContentView: View {
    @StateObject private var sessionStore = SessionStore()
    @StateObject private var portManager = SerialPortManager()
    @StateObject private var profileStore = ProfileStore()
    @StateObject private var appControlServer = AppControlServer()
    @EnvironmentObject private var macroStore: MacroStore
    @State private var showConnectionSheet = false

    var body: some View {
        NavigationSplitView {
            sidebar
        } detail: {
            detail
        }
        .navigationSplitViewStyle(.balanced)
        .frame(minWidth: 800, minHeight: 500)
        .sheet(isPresented: $showConnectionSheet) {
            ConnectionSheet(portManager: portManager, profileStore: profileStore) { config in
                sessionStore.add(config)
            }
        }
        .focusedSceneValue(\.closeSession) {
            if let id = sessionStore.selectedSessionID {
                sessionStore.remove(id: id)
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button(action: { showConnectionSheet = true }) {
                    Label("New Connection", systemImage: "plus")
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .showConnectionSheet)) { _ in
            showConnectionSheet = true
        }
        .onAppear {
            appControlServer.sessionStore = sessionStore
            appControlServer.portManager = portManager
            appControlServer.profileStore = profileStore
            appControlServer.start()
        }
        .onDisappear {
            appControlServer.stop()
        }
    }

    // MARK: - Sidebar

    @ViewBuilder
    private var sidebar: some View {
        List(selection: $sessionStore.selectedSessionID) {
            // Active sessions
            Section("Sessions") {
                ForEach(sessionStore.sessions) { session in
                    Label(sessionStore.displayName(for: session), systemImage: session.connectionType.systemImage)
                        .tag(session.id)
                        .contextMenu {
                            Button("Save as Profile") {
                                let profile = ConnectionProfile.from(session)
                                profileStore.save(profile)
                            }
                            Divider()
                            Button("Close", role: .destructive) {
                                sessionStore.remove(id: session.id)
                            }
                        }
                }
            }

            // Saved profiles (quick-connect)
            if !profileStore.profiles.isEmpty {
                Section("Saved Profiles") {
                    ForEach(profileStore.profiles) { profile in
                        Button {
                            var p = profile
                            p.lastUsedAt = Date()
                            profileStore.save(p)
                            sessionStore.add(profile.toSessionConfig())
                        } label: {
                            Label(profile.name, systemImage: iconForType(profile.connectionType))
                        }
                        .buttonStyle(.plain)
                        .contextMenu {
                            Button("Delete Profile", role: .destructive) {
                                profileStore.delete(profile)
                            }
                        }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .frame(minWidth: 180)
        .overlay {
            if sessionStore.sessions.isEmpty && profileStore.profiles.isEmpty {
                ContentUnavailableView {
                    Label("No Sessions", systemImage: "terminal")
                } description: {
                    Text("Click + to open a new connection.")
                }
            }
        }
    }

    // MARK: - Detail

    @ViewBuilder
    private var detail: some View {
        if let session = sessionStore.selectedSession {
            terminalView(for: session)
                .id(session.id)
        } else {
            VStack(spacing: 12) {
                Image(systemName: "terminal")
                    .font(.system(size: 48))
                    .foregroundStyle(.secondary)
                Text("MacTerm")
                    .font(.largeTitle)
                    .fontWeight(.semibold)
                Text("Open a new connection to get started.")
                    .foregroundStyle(.secondary)
                Button("New Connection") {
                    showConnectionSheet = true
                }
                .controlSize(.large)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func terminalView(for session: SessionConfig) -> some View {
        switch session.connectionType {
        case .serial:
            SessionContainerView(config: session, macroStore: macroStore)
                .environmentObject(sessionStore)
        case .ssh, .shell:
            ProcessSessionContainerView(config: session, macroStore: macroStore)
                .environmentObject(sessionStore)
        case .router:
            RouterContainerView(config: session)
        case .modbusMaster:
            ModbusMasterContainerView(config: session)
        }
    }

    private func iconForType(_ type: String) -> String {
        switch type {
        case "Serial": return "cable.connector"
        case "SSH": return "network"
        case "Router": return "arrow.left.arrow.right"
        case "Modbus Master": return "gauge.with.dots.needle.33percent"
        default: return "terminal"
        }
    }
}
