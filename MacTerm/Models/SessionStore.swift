import Foundation
#if canImport(Combine)
import Combine
#endif

/// Manages active terminal sessions.
class SessionStore: ObservableObject {
    @Published var sessions: [SessionConfig] = []
    @Published var selectedSessionID: UUID?
    @Published var terminalTitles: [UUID: String] = [:]

    func add(_ config: SessionConfig) {
        sessions.append(config)
        selectedSessionID = config.id
    }

    func remove(id: UUID) {
        sessions.removeAll { $0.id == id }
        terminalTitles.removeValue(forKey: id)
        if selectedSessionID == id {
            selectedSessionID = sessions.last?.id
        }
    }

    var selectedSession: SessionConfig? {
        sessions.first { $0.id == selectedSessionID }
    }

    func setTerminalTitle(_ title: String, for sessionID: UUID) {
        guard let session = sessions.first(where: { $0.id == sessionID }),
              !session.hasCustomName else { return }
        if title.isEmpty {
            terminalTitles.removeValue(forKey: sessionID)
        } else {
            terminalTitles[sessionID] = title
        }
    }

    func displayName(for session: SessionConfig) -> String {
        terminalTitles[session.id] ?? session.name
    }
}
