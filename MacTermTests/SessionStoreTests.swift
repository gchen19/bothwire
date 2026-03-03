import XCTest
@testable import MacTerm

final class SessionStoreTests: XCTestCase {

    // MARK: - Add

    func testAddAppendsAndSelects() {
        let store = SessionStore()
        let session = SessionConfig(name: "Test", connectionType: .shell)

        store.add(session)

        XCTAssertEqual(store.sessions.count, 1)
        XCTAssertEqual(store.selectedSessionID, session.id)
    }

    func testAddMultipleSelectsLast() {
        let store = SessionStore()
        let s1 = SessionConfig(name: "First", connectionType: .shell)
        let s2 = SessionConfig(name: "Second", connectionType: .ssh)
        let s3 = SessionConfig(name: "Third", connectionType: .serial)

        store.add(s1)
        store.add(s2)
        store.add(s3)

        XCTAssertEqual(store.sessions.count, 3)
        XCTAssertEqual(store.selectedSessionID, s3.id)
    }

    // MARK: - Remove

    func testRemoveNonSelectedLeavesSelection() {
        let store = SessionStore()
        let s1 = SessionConfig(name: "First", connectionType: .shell)
        let s2 = SessionConfig(name: "Second", connectionType: .ssh)

        store.add(s1)
        store.add(s2)
        // s2 is now selected

        store.remove(id: s1.id)

        XCTAssertEqual(store.sessions.count, 1)
        XCTAssertEqual(store.selectedSessionID, s2.id)
    }

    func testRemoveSelectedSelectsLastRemaining() {
        let store = SessionStore()
        let s1 = SessionConfig(name: "First", connectionType: .shell)
        let s2 = SessionConfig(name: "Second", connectionType: .ssh)
        let s3 = SessionConfig(name: "Third", connectionType: .serial)

        store.add(s1)
        store.add(s2)
        store.add(s3)
        // s3 is selected

        store.remove(id: s3.id)

        XCTAssertEqual(store.sessions.count, 2)
        XCTAssertEqual(store.selectedSessionID, s2.id, "Should select last remaining session")
    }

    func testRemoveLastSessionSetsNilSelection() {
        let store = SessionStore()
        let session = SessionConfig(name: "Only", connectionType: .shell)

        store.add(session)
        store.remove(id: session.id)

        XCTAssertTrue(store.sessions.isEmpty)
        XCTAssertNil(store.selectedSessionID)
    }

    // MARK: - selectedSession

    func testSelectedSessionReturnsCorrectConfig() {
        let store = SessionStore()
        let s1 = SessionConfig(name: "First", connectionType: .shell)
        let s2 = SessionConfig(name: "Second", connectionType: .ssh)

        store.add(s1)
        store.add(s2)

        let selected = store.selectedSession
        XCTAssertNotNil(selected)
        XCTAssertEqual(selected?.id, s2.id)
        XCTAssertEqual(selected?.name, "Second")
    }

    func testSelectedSessionReturnsNilWhenNoSelection() {
        let store = SessionStore()
        XCTAssertNil(store.selectedSession)
    }

    func testSelectedSessionReturnsNilAfterRemovingAll() {
        let store = SessionStore()
        let session = SessionConfig(name: "Only", connectionType: .shell)

        store.add(session)
        store.remove(id: session.id)

        XCTAssertNil(store.selectedSession)
    }

    // MARK: - Terminal Titles

    func testSetTerminalTitleStoresTitle() {
        let store = SessionStore()
        let session = SessionConfig(name: "Shell", connectionType: .shell)
        store.add(session)

        store.setTerminalTitle("user@host:~", for: session.id)

        XCTAssertEqual(store.terminalTitles[session.id], "user@host:~")
    }

    func testSetTerminalTitleEmptyClearsTitle() {
        let store = SessionStore()
        let session = SessionConfig(name: "Shell", connectionType: .shell)
        store.add(session)

        store.setTerminalTitle("user@host:~", for: session.id)
        store.setTerminalTitle("", for: session.id)

        XCTAssertNil(store.terminalTitles[session.id])
    }

    func testRemoveCleansUpTerminalTitle() {
        let store = SessionStore()
        let session = SessionConfig(name: "Shell", connectionType: .shell)
        store.add(session)
        store.setTerminalTitle("user@host:~", for: session.id)

        store.remove(id: session.id)

        XCTAssertNil(store.terminalTitles[session.id])
    }

    func testDisplayNameReturnsTerminalTitleWhenSet() {
        let store = SessionStore()
        let session = SessionConfig(name: "My Shell", connectionType: .shell)
        store.add(session)

        store.setTerminalTitle("user@host:~/projects", for: session.id)

        XCTAssertEqual(store.displayName(for: session), "user@host:~/projects")
    }

    func testDisplayNameFallsBackToSessionName() {
        let store = SessionStore()
        let session = SessionConfig(name: "My Shell", connectionType: .shell)
        store.add(session)

        XCTAssertEqual(store.displayName(for: session), "My Shell")
    }

    func testSetTerminalTitleIgnoredForCustomName() {
        let store = SessionStore()
        let session = SessionConfig(name: "My Custom Name", hasCustomName: true, connectionType: .shell)
        store.add(session)

        store.setTerminalTitle("user@host:~", for: session.id)

        XCTAssertNil(store.terminalTitles[session.id])
        XCTAssertEqual(store.displayName(for: session), "My Custom Name")
    }

    func testSetTerminalTitleAllowedForAutoName() {
        let store = SessionStore()
        let session = SessionConfig(name: "Local Shell", hasCustomName: false, connectionType: .shell)
        store.add(session)

        store.setTerminalTitle("user@host:~", for: session.id)

        XCTAssertEqual(store.terminalTitles[session.id], "user@host:~")
        XCTAssertEqual(store.displayName(for: session), "user@host:~")
    }
}
