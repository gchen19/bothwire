import XCTest
@testable import MacTerm

final class MacroImportExportTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("MacroImportExportTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    private var macrosFileURL: URL {
        tmpDir.appendingPathComponent("macros.json")
    }

    // Helper to write JSON to a temp import file
    private func writeImportFile(_ json: String) throws -> URL {
        let file = tmpDir.appendingPathComponent("import-\(UUID().uuidString).json")
        try Data(json.utf8).write(to: file)
        return file
    }

    // MARK: - parseMacros — valid input

    func testParseSingleMacroJSON() throws {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Test","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"hello","delayMs":100}]}
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertEqual(result.macros[0].name, "Test")
        XCTAssertTrue(result.warnings.isEmpty)
    }

    func testParseArrayOfMacrosJSON() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"A","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"a","delayMs":0}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"B","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"b","delayMs":50}]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 2)
        XCTAssertEqual(result.macros[0].name, "A")
        XCTAssertEqual(result.macros[1].name, "B")
        XCTAssertTrue(result.warnings.isEmpty)
    }

    // MARK: - parseMacros — fatal errors (throws)

    func testParseInvalidJSONThrows() {
        let data = Data("not json at all".utf8)
        XCTAssertThrowsError(try MacroStore.parseMacros(from: data)) { error in
            guard case MacroImportError.invalidJSON = error else {
                XCTFail("Expected invalidJSON, got \(error)")
                return
            }
        }
    }

    func testParseWrongStructureThrows() {
        // Valid JSON, but not an object or array of objects
        let json = "[1, 2, 3]"
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.invalidStructure = error else {
                XCTFail("Expected invalidStructure, got \(error)")
                return
            }
        }
    }

    func testParseEmptyArrayThrows() {
        let json = "[]"
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.noValidMacros = error else {
                XCTFail("Expected noValidMacros, got \(error)")
                return
            }
        }
    }

    // MARK: - parseMacros — graceful individual failures

    func testParseSkipsInvalidMacroGracefully() throws {
        // Array with one valid and one invalid (empty name) macro
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd","delayMs":100}]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertEqual(result.macros[0].name, "Good")
        XCTAssertEqual(result.warnings.count, 1)
        XCTAssertTrue(result.warnings[0].contains("name must not be empty"))
    }

    func testParseSkipsMalformedEntryGracefully() throws {
        // One valid macro, one that's missing required fields
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"foo": "bar"}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertEqual(result.macros[0].name, "Good")
        XCTAssertFalse(result.warnings.isEmpty)
        XCTAssertTrue(result.warnings[0].contains("Macro #2"))
    }

    func testParseSkipsNegativeDelayGracefully() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"Bad","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd","delayMs":-1}]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertTrue(result.warnings.contains(where: { $0.contains("delayMs must be >= 0") }))
    }

    func testParseSkipsInvalidShortcutGracefully() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"Bad","shortcutNumber":0,"actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd","delayMs":100}]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertTrue(result.warnings.contains(where: { $0.contains("shortcutNumber must be 1–9") }))
    }

    func testParseSkipsNoActionsGracefully() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"NoActions","actions":[]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertTrue(result.warnings.contains(where: { $0.contains("at least one action") }))
    }

    func testParseAllInvalidThrows() {
        // All macros invalid — should throw noValidMacros
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"NoActions","actions":[]}
        ]
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.noValidMacros(let warnings) = error else {
                XCTFail("Expected noValidMacros, got \(error)")
                return
            }
            XCTAssertGreaterThanOrEqual(warnings.count, 2)
        }
    }

    // MARK: - importMacros — skip mode (default)

    func testImportAddsMacrosToStore() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Imported1","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd1","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"Imported2","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd2","delayMs":50}]}
        ]
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 2)
        XCTAssertTrue(result.skipped.isEmpty)
        XCTAssertTrue(result.replaced.isEmpty)
        XCTAssertEqual(store.macros.count, 2)
        XCTAssertEqual(store.macros.map(\.name).sorted(), ["Imported1", "Imported2"])
    }

    func testImportSkipsDuplicateNames() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        store.save(Macro(name: "Existing", actions: [MacroAction(text: "old")]))

        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Existing","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"new","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"Fresh","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd","delayMs":50}]}
        ]
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertEqual(result.skipped.count, 1)
        XCTAssertTrue(result.skipped[0].contains("Existing"))
        XCTAssertEqual(store.macros.count, 2)
        // The existing macro should still have "old" text
        let existing = store.macros.first { $0.name == "Existing" }!
        XCTAssertEqual(existing.actions[0].text, "old")
    }

    func testImportAssignsFreshUUIDs() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        let originalID = UUID(uuidString: "00000000-0000-0000-0000-000000000001")!
        let json = """
        {"id":"\(originalID.uuidString)","name":"Test","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"cmd","delayMs":100}]}
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertNotEqual(store.macros[0].id, originalID, "Imported macro should get a fresh UUID")
    }

    func testImportFileNotFoundThrows() {
        let store = MacroStore(fileURL: macrosFileURL)
        let bogus = tmpDir.appendingPathComponent("nonexistent.json")
        XCTAssertThrowsError(try store.importMacros(from: bogus)) { error in
            guard case MacroImportError.fileUnreadable = error else {
                XCTFail("Expected fileUnreadable, got \(error)")
                return
            }
        }
    }

    func testImportWithParseWarningsStillImportsValidOnes() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        // One valid, one with empty name
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd","delayMs":100}]}
        ]
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertEqual(result.warnings.count, 1)
        XCTAssertEqual(store.macros.count, 1)
        XCTAssertEqual(store.macros[0].name, "Good")
    }

    // MARK: - importMacros — replace mode

    func testImportReplaceModeOverwritesDuplicate() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        store.save(Macro(name: "Target", actions: [MacroAction(text: "old")], shortcutNumber: 3))

        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Target","shortcutNumber":5,"actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"new","delayMs":100}]}
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile, mode: .replace)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertEqual(result.replaced.count, 1)
        XCTAssertTrue(result.replaced[0].contains("Target"))
        XCTAssertTrue(result.skipped.isEmpty)
        XCTAssertEqual(store.macros.count, 1)
        // Macro should have the new content and shortcut
        let target = store.macros.first { $0.name == "Target" }!
        XCTAssertEqual(target.actions[0].text, "new")
        XCTAssertEqual(target.shortcutNumber, 5)
    }

    func testImportReplaceModeFreesHotkeys() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        store.save(Macro(name: "Macro1", actions: [MacroAction(text: "old1")], shortcutNumber: 1))
        store.save(Macro(name: "Macro2", actions: [MacroAction(text: "old2")], shortcutNumber: 2))

        // Replace Macro1, taking shortcut 1 with new content
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Macro1","shortcutNumber":1,"actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"replaced","delayMs":50}]}
        """
        let importFile = try writeImportFile(json)

        _ = try store.importMacros(from: importFile, mode: .replace)

        let m1 = store.macros.first { $0.name == "Macro1" }!
        XCTAssertEqual(m1.actions[0].text, "replaced")
        XCTAssertEqual(m1.shortcutNumber, 1)
        // Macro2 should be unaffected
        let m2 = store.macros.first { $0.name == "Macro2" }!
        XCTAssertEqual(m2.shortcutNumber, 2)
    }

    // MARK: - importMacros — replaceAll mode

    func testImportReplaceAllClearsExistingMacros() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        store.save(Macro(name: "Old1", actions: [MacroAction(text: "x")], shortcutNumber: 1))
        store.save(Macro(name: "Old2", actions: [MacroAction(text: "y")], shortcutNumber: 2))
        XCTAssertEqual(store.macros.count, 2)

        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"New1","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"fresh","delayMs":100}]}
        """
        let importFile = try writeImportFile(json)

        let result = try store.importMacros(from: importFile, mode: .replaceAll)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertEqual(store.macros.count, 1)
        XCTAssertEqual(store.macros[0].name, "New1")
        // Old macros and their hotkeys are gone
        XCTAssertNil(store.macroForShortcut(1))
        XCTAssertNil(store.macroForShortcut(2))
    }

    func testImportReplaceAllPersists() throws {
        let store1 = MacroStore(fileURL: macrosFileURL)
        store1.save(Macro(name: "Old", actions: [MacroAction(text: "x")]))

        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"New","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"y","delayMs":100}]}
        """
        let importFile = try writeImportFile(json)
        _ = try store1.importMacros(from: importFile, mode: .replaceAll)

        // Reload from disk
        let store2 = MacroStore(fileURL: macrosFileURL)
        XCTAssertEqual(store2.macros.count, 1)
        XCTAssertEqual(store2.macros[0].name, "New")
    }

    // MARK: - exportMacros

    func testExportProducesValidJSON() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        let macros = [
            Macro(name: "M1", actions: [MacroAction(text: "cmd1", delayMs: 100)]),
            Macro(name: "M2", actions: [MacroAction(text: "cmd2", delayMs: 200)])
        ]

        let exportFile = tmpDir.appendingPathComponent("export.json")
        try store.exportMacros(macros, to: exportFile)

        let data = try Data(contentsOf: exportFile)
        let decoded = try JSONDecoder().decode([Macro].self, from: data)
        XCTAssertEqual(decoded.count, 2)
        XCTAssertEqual(decoded[0].name, "M1")
        XCTAssertEqual(decoded[1].name, "M2")
    }

    // MARK: - File action validation

    func testParseFileActionWithoutPathRejected() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Good","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"BadFile","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"","delayMs":100,"type":"file"}]}
        ]
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertEqual(result.macros[0].name, "Good")
        XCTAssertTrue(result.warnings.contains(where: { $0.contains("filePath must not be empty") }))
    }

    func testParseFileActionWithPathAccepted() throws {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"FileAction","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"","delayMs":100,"type":"file","filePath":"/tmp/test.bin"}]}
        """
        let result = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(result.macros.count, 1)
        XCTAssertEqual(result.macros[0].actions[0].type, .file)
        XCTAssertEqual(result.macros[0].actions[0].filePath, "/tmp/test.bin")
        XCTAssertTrue(result.warnings.isEmpty)
    }

    func testExportImportRoundTrip() throws {
        let store1 = MacroStore(fileURL: macrosFileURL)
        store1.save(Macro(name: "Alpha", actions: [MacroAction(text: "a\\r", delayMs: 50)], shortcutNumber: 1))
        store1.save(Macro(name: "Beta", actions: [
            MacroAction(text: "b1", delayMs: 100),
            MacroAction(text: "b2", delayMs: 200)
        ]))

        let exportFile = tmpDir.appendingPathComponent("roundtrip.json")
        try store1.exportMacros(store1.macros, to: exportFile)

        let store2File = tmpDir.appendingPathComponent("macros2.json")
        let store2 = MacroStore(fileURL: store2File)
        let result = try store2.importMacros(from: exportFile)

        XCTAssertEqual(result.imported.count, 2)
        XCTAssertTrue(result.skipped.isEmpty)
        XCTAssertEqual(store2.macros.count, 2)
        XCTAssertEqual(store2.macros.map(\.name).sorted(), ["Alpha", "Beta"])

        let alpha = store2.macros.first { $0.name == "Alpha" }!
        XCTAssertEqual(alpha.actions.count, 1)
        XCTAssertEqual(alpha.actions[0].text, "a\\r")
        XCTAssertEqual(alpha.actions[0].delayMs, 50)
        XCTAssertEqual(alpha.shortcutNumber, 1)

        let beta = store2.macros.first { $0.name == "Beta" }!
        XCTAssertEqual(beta.actions.count, 2)
    }
}
