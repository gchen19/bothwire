import XCTest
@testable import MacTerm

final class BatchConfigStoreTests: XCTestCase {
    private var tempDir: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("BatchConfigStoreTests-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    private func makeStore(fileName: String = "batch-config.json") -> BatchConfigStore {
        BatchConfigStore(fileURL: tempDir.appendingPathComponent(fileName))
    }

    private func createScriptFolder(_ name: String = "scripts", files: [String]) -> URL {
        let folder = tempDir.appendingPathComponent(name)
        try! FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for file in files {
            let fileURL = folder.appendingPathComponent(file)
            let dir = fileURL.deletingLastPathComponent()
            try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try! "# \(file)".write(to: fileURL, atomically: true, encoding: .utf8)
        }
        return folder
    }

    // MARK: - Persistence

    func testEmptyFileLoadsDefaults() {
        let store = makeStore()
        XCTAssertNil(store.config.folderPath)
        XCTAssertTrue(store.config.scripts.isEmpty)
        XCTAssertTrue(store.config.stopOnFirstFailure)
        XCTAssertFalse(store.config.clearLogBetweenScripts)
        XCTAssertEqual(store.config.interScriptDelay, 2.0)
    }

    func testPersistAndReload() {
        let file = tempDir.appendingPathComponent("persist-test.json")
        let folder = createScriptFolder(files: ["a.py", "b.py"])

        // Create and configure store
        let store1 = BatchConfigStore(fileURL: file)
        store1.selectFolder(folder)
        store1.updateOptions(stopOnFirstFailure: false, clearLogBetweenScripts: true, interScriptDelay: 5.0)
        store1.setSelected(store1.config.scripts[0].id, isSelected: false)

        // Reload from same file
        let store2 = BatchConfigStore(fileURL: file)
        XCTAssertEqual(store2.config.folderPath, folder.path)
        XCTAssertEqual(store2.config.scripts.count, 2)
        XCTAssertFalse(store2.config.stopOnFirstFailure)
        XCTAssertTrue(store2.config.clearLogBetweenScripts)
        XCTAssertEqual(store2.config.interScriptDelay, 5.0)

        // Selection state preserved
        let firstScript = store2.config.scripts.first(where: { $0.relativePath == store1.config.scripts[0].relativePath })!
        XCTAssertFalse(firstScript.isSelected)
    }

    func testCorruptedFileLoadsDefaults() {
        let file = tempDir.appendingPathComponent("corrupt.json")
        try! "not valid json {{{".write(to: file, atomically: true, encoding: .utf8)
        let store = BatchConfigStore(fileURL: file)
        XCTAssertNil(store.config.folderPath)
        XCTAssertTrue(store.config.scripts.isEmpty)
    }

    // MARK: - Folder Scanning

    func testSelectFolderDiscoversPyFiles() {
        let folder = createScriptFolder(files: ["test1.py", "test2.py"])
        let store = makeStore()
        store.selectFolder(folder)

        XCTAssertEqual(store.config.folderPath, folder.path)
        XCTAssertEqual(store.config.scripts.count, 2)
        let paths = Set(store.config.scripts.map(\.relativePath))
        XCTAssertTrue(paths.contains("test1.py"))
        XCTAssertTrue(paths.contains("test2.py"))
    }

    func testRecursiveSubdirectoryDiscovery() {
        let folder = createScriptFolder(files: [
            "top.py",
            "sub/nested.py",
            "sub/deep/deeper.py",
        ])
        let store = makeStore()
        store.selectFolder(folder)

        XCTAssertEqual(store.config.scripts.count, 3)
        let paths = Set(store.config.scripts.map(\.relativePath))
        XCTAssertTrue(paths.contains("top.py"))
        XCTAssertTrue(paths.contains("sub/nested.py"))
        XCTAssertTrue(paths.contains("sub/deep/deeper.py"))
    }

    func testIgnoresNonPyFiles() {
        let folder = createScriptFolder(files: [
            "test.py",
            "readme.md",
            "data.json",
            "script.sh",
        ])
        let store = makeStore()
        store.selectFolder(folder)

        XCTAssertEqual(store.config.scripts.count, 1)
        XCTAssertEqual(store.config.scripts[0].relativePath, "test.py")
    }

    func testEmptyFolderNoScripts() {
        let folder = tempDir.appendingPathComponent("empty")
        try! FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let store = makeStore()
        store.selectFolder(folder)

        XCTAssertEqual(store.config.folderPath, folder.path)
        XCTAssertTrue(store.config.scripts.isEmpty)
    }

    // MARK: - Merge Behavior

    func testRescanAddsNewFilesPreservingOrder() {
        let folder = createScriptFolder(files: ["a.py", "b.py"])
        let store = makeStore()
        store.selectFolder(folder)

        // Record original order
        let originalPaths = store.config.scripts.map(\.relativePath)
        XCTAssertEqual(originalPaths, ["a.py", "b.py"])

        // Add a new file
        try! "# new".write(to: folder.appendingPathComponent("c.py"), atomically: true, encoding: .utf8)
        store.rescanFolder()

        // Original files stay in order, new file appended
        XCTAssertEqual(store.config.scripts.count, 3)
        XCTAssertEqual(store.config.scripts[0].relativePath, "a.py")
        XCTAssertEqual(store.config.scripts[1].relativePath, "b.py")
        XCTAssertEqual(store.config.scripts[2].relativePath, "c.py")
    }

    func testRescanRemovesMissingSetsStale() {
        let folder = createScriptFolder(files: ["a.py", "b.py", "c.py"])
        let store = makeStore()
        store.selectFolder(folder)
        XCTAssertEqual(store.config.scripts.count, 3)

        // Delete b.py from disk
        try! FileManager.default.removeItem(at: folder.appendingPathComponent("b.py"))
        store.rescanFolder()

        XCTAssertEqual(store.config.scripts.count, 2)
        let paths = store.config.scripts.map(\.relativePath)
        XCTAssertFalse(paths.contains("b.py"))
        XCTAssertEqual(store.stalePaths, ["b.py"])
    }

    func testRescanPreservesSelectionState() {
        let folder = createScriptFolder(files: ["a.py", "b.py"])
        let store = makeStore()
        store.selectFolder(folder)

        // Deselect a.py
        store.setSelected(store.config.scripts[0].id, isSelected: false)
        XCTAssertFalse(store.config.scripts[0].isSelected)

        // Rescan — a.py should still be deselected
        store.rescanFolder()
        let entryA = store.config.scripts.first(where: { $0.relativePath == "a.py" })!
        XCTAssertFalse(entryA.isSelected)
    }

    // MARK: - Script Management

    func testRemoveScript() {
        let folder = createScriptFolder(files: ["a.py", "b.py", "c.py"])
        let store = makeStore()
        store.selectFolder(folder)

        store.removeScript(at: 1)
        XCTAssertEqual(store.config.scripts.count, 2)
        XCTAssertEqual(store.config.scripts[0].relativePath, "a.py")
        XCTAssertEqual(store.config.scripts[1].relativePath, "c.py")
    }

    func testRemoveScriptOutOfBounds() {
        let folder = createScriptFolder(files: ["a.py"])
        let store = makeStore()
        store.selectFolder(folder)

        store.removeScript(at: 5)
        XCTAssertEqual(store.config.scripts.count, 1)
    }

    func testMoveReorder() {
        let folder = createScriptFolder(files: ["a.py", "b.py", "c.py"])
        let store = makeStore()
        store.selectFolder(folder)

        // Move c.py (index 2) to the beginning
        store.moveScripts(from: IndexSet(integer: 2), to: 0)
        XCTAssertEqual(store.config.scripts[0].relativePath, "c.py")
        XCTAssertEqual(store.config.scripts[1].relativePath, "a.py")
        XCTAssertEqual(store.config.scripts[2].relativePath, "b.py")
    }

    func testToggleSelection() {
        let folder = createScriptFolder(files: ["a.py"])
        let store = makeStore()
        store.selectFolder(folder)

        let id = store.config.scripts[0].id
        XCTAssertTrue(store.config.scripts[0].isSelected)

        store.setSelected(id, isSelected: false)
        XCTAssertFalse(store.config.scripts[0].isSelected)

        store.setSelected(id, isSelected: true)
        XCTAssertTrue(store.config.scripts[0].isSelected)
    }

    func testSelectAll() {
        let folder = createScriptFolder(files: ["a.py", "b.py", "c.py"])
        let store = makeStore()
        store.selectFolder(folder)
        store.selectNone()
        XCTAssertTrue(store.config.scripts.allSatisfy { !$0.isSelected })

        store.selectAll()
        XCTAssertTrue(store.config.scripts.allSatisfy(\.isSelected))
    }

    func testSelectNone() {
        let folder = createScriptFolder(files: ["a.py", "b.py"])
        let store = makeStore()
        store.selectFolder(folder)
        XCTAssertTrue(store.config.scripts.allSatisfy(\.isSelected))

        store.selectNone()
        XCTAssertTrue(store.config.scripts.allSatisfy { !$0.isSelected })
    }

    // MARK: - Validation

    func testFolderMissingOnStartupClearsConfig() {
        let file = tempDir.appendingPathComponent("validate.json")
        let folder = createScriptFolder(files: ["a.py"])

        // Create store, select folder, persist
        let store1 = BatchConfigStore(fileURL: file)
        store1.selectFolder(folder)
        XCTAssertEqual(store1.config.scripts.count, 1)

        // Delete the folder
        try! FileManager.default.removeItem(at: folder)

        // Reload — should detect missing folder
        let store2 = BatchConfigStore(fileURL: file)
        XCTAssertNil(store2.config.folderPath)
        XCTAssertTrue(store2.config.scripts.isEmpty)
        XCTAssertEqual(store2.stalePaths, ["a.py"])
    }

    func testScriptsMissingOnRescanSetsStalePaths() {
        let folder = createScriptFolder(files: ["a.py", "b.py"])
        let store = makeStore()
        store.selectFolder(folder)

        // Delete both scripts
        try! FileManager.default.removeItem(at: folder.appendingPathComponent("a.py"))
        try! FileManager.default.removeItem(at: folder.appendingPathComponent("b.py"))
        store.rescanFolder()

        XCTAssertTrue(store.config.scripts.isEmpty)
        XCTAssertEqual(Set(store.stalePaths), Set(["a.py", "b.py"]))
    }

    // MARK: - Conversion

    func testSelectedScriptReferencesReturnsCorrectURLs() {
        let folder = createScriptFolder(files: ["a.py", "sub/b.py", "c.py"])
        let store = makeStore()
        store.selectFolder(folder)

        // Deselect c.py
        if let cEntry = store.config.scripts.first(where: { $0.relativePath == "c.py" }) {
            store.setSelected(cEntry.id, isSelected: false)
        }

        let refs = store.selectedScriptReferences()
        let urls = Set(refs.map(\.url.path))

        XCTAssertEqual(refs.count, 2)
        XCTAssertTrue(urls.contains(folder.appendingPathComponent("a.py").path))
        XCTAssertTrue(urls.contains(folder.appendingPathComponent("sub/b.py").path))
    }

    func testSelectedScriptReferencesWithNoFolder() {
        let store = makeStore()
        let refs = store.selectedScriptReferences()
        XCTAssertTrue(refs.isEmpty)
    }

    func testBatchOptionsReturnsCorrectStruct() {
        let store = makeStore()
        store.updateOptions(stopOnFirstFailure: false, clearLogBetweenScripts: true, interScriptDelay: 3.5)

        let opts = store.batchOptions()
        XCTAssertFalse(opts.stopOnFirstFailure)
        XCTAssertTrue(opts.clearLogBetweenScripts)
        XCTAssertEqual(opts.interScriptDelay, 3.5)
    }

    // MARK: - Clear Folder

    func testClearFolderResetsEverything() {
        let folder = createScriptFolder(files: ["a.py"])
        let store = makeStore()
        store.selectFolder(folder)
        XCTAssertNotNil(store.config.folderPath)

        store.clearFolder()
        XCTAssertNil(store.config.folderPath)
        XCTAssertTrue(store.config.scripts.isEmpty)
        XCTAssertTrue(store.stalePaths.isEmpty)
    }
}
