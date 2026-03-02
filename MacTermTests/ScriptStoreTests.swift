import XCTest
@testable import MacTerm

final class ScriptStoreTests: XCTestCase {
    var tempDir: URL!
    var fileURL: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScriptStoreTests-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        fileURL = tempDir.appendingPathComponent("scripts.json")
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    func testAddScript() {
        let store = ScriptStore(fileURL: fileURL)
        let url = URL(fileURLWithPath: "/tmp/test.py")

        store.add(url)

        XCTAssertEqual(store.scripts.count, 1)
        XCTAssertEqual(store.scripts[0].name, "test")
        XCTAssertEqual(store.scripts[0].url, url)
    }

    func testAddScriptWithCustomName() {
        let store = ScriptStore(fileURL: fileURL)
        let url = URL(fileURLWithPath: "/tmp/test.py")

        store.add(url, name: "My Script")

        XCTAssertEqual(store.scripts.count, 1)
        XCTAssertEqual(store.scripts[0].name, "My Script")
    }

    func testAddDuplicateUpdatesTimestamp() {
        let store = ScriptStore(fileURL: fileURL)
        let url = URL(fileURLWithPath: "/tmp/test.py")

        store.add(url)
        let firstOpened = store.scripts[0].lastOpened

        // Small delay to ensure timestamp differs
        Thread.sleep(forTimeInterval: 0.01)
        store.add(url, name: "Updated Name")

        XCTAssertEqual(store.scripts.count, 1, "Should not add duplicate")
        XCTAssertEqual(store.scripts[0].name, "Updated Name")
        XCTAssertGreaterThanOrEqual(store.scripts[0].lastOpened, firstOpened)
    }

    func testDeleteScript() {
        let store = ScriptStore(fileURL: fileURL)
        let url = URL(fileURLWithPath: "/tmp/test.py")
        store.add(url)

        let ref = store.scripts[0]
        store.delete(ref)

        XCTAssertTrue(store.scripts.isEmpty)
    }

    func testDeleteByURL() {
        let store = ScriptStore(fileURL: fileURL)
        let url = URL(fileURLWithPath: "/tmp/test.py")
        store.add(url)

        store.delete(url: url)

        XCTAssertTrue(store.scripts.isEmpty)
    }

    func testToggleFavorite() {
        let store = ScriptStore(fileURL: fileURL)
        store.add(URL(fileURLWithPath: "/tmp/test.py"))

        let ref = store.scripts[0]
        XCTAssertFalse(ref.isFavorite)

        store.toggleFavorite(ref)
        XCTAssertTrue(store.scripts[0].isFavorite)

        store.toggleFavorite(store.scripts[0])
        XCTAssertFalse(store.scripts[0].isFavorite)
    }

    func testRecentScriptsSortOrder() {
        let store = ScriptStore(fileURL: fileURL)
        store.add(URL(fileURLWithPath: "/tmp/a.py"), name: "A")
        Thread.sleep(forTimeInterval: 0.01)
        store.add(URL(fileURLWithPath: "/tmp/b.py"), name: "B")
        Thread.sleep(forTimeInterval: 0.01)
        store.add(URL(fileURLWithPath: "/tmp/c.py"), name: "C")

        let recent = store.recentScripts
        XCTAssertEqual(recent[0].name, "C")
        XCTAssertEqual(recent[1].name, "B")
        XCTAssertEqual(recent[2].name, "A")
    }

    func testTouch() {
        let store = ScriptStore(fileURL: fileURL)
        store.add(URL(fileURLWithPath: "/tmp/a.py"), name: "A")
        Thread.sleep(forTimeInterval: 0.01)
        store.add(URL(fileURLWithPath: "/tmp/b.py"), name: "B")

        // A is older, touch it to make it newest
        store.touch(store.scripts[0])

        let recent = store.recentScripts
        XCTAssertEqual(recent[0].name, "A")
        XCTAssertEqual(recent[1].name, "B")
    }

    func testPersistence() {
        let store1 = ScriptStore(fileURL: fileURL)
        store1.add(URL(fileURLWithPath: "/tmp/test.py"), name: "Persisted")
        store1.add(URL(fileURLWithPath: "/tmp/other.py"), name: "Other")

        // Load from same file
        let store2 = ScriptStore(fileURL: fileURL)
        XCTAssertEqual(store2.scripts.count, 2)
        XCTAssertEqual(store2.scripts[0].name, "Persisted")
        XCTAssertEqual(store2.scripts[1].name, "Other")
    }

    func testPersistenceAfterDelete() {
        let store1 = ScriptStore(fileURL: fileURL)
        store1.add(URL(fileURLWithPath: "/tmp/a.py"), name: "A")
        store1.add(URL(fileURLWithPath: "/tmp/b.py"), name: "B")
        store1.delete(store1.scripts[0])

        let store2 = ScriptStore(fileURL: fileURL)
        XCTAssertEqual(store2.scripts.count, 1)
        XCTAssertEqual(store2.scripts[0].name, "B")
    }

    func testEmptyFileLoadsEmpty() {
        let store = ScriptStore(fileURL: fileURL)
        XCTAssertTrue(store.scripts.isEmpty)
    }
}
