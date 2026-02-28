import Foundation
import Combine

/// Manages active terminal sessions.
class SessionStore: ObservableObject {
    @Published var sessions: [SessionConfig] = []
    @Published var selectedSessionID: UUID?

    func add(_ config: SessionConfig) {
        sessions.append(config)
        selectedSessionID = config.id
    }

    func remove(id: UUID) {
        sessions.removeAll { $0.id == id }
        if selectedSessionID == id {
            selectedSessionID = sessions.last?.id
        }
    }

    var selectedSession: SessionConfig? {
        sessions.first { $0.id == selectedSessionID }
    }
}
