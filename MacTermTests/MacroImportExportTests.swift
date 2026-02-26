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

    // MARK: - parseMacros

    func testParseSingleMacroJSON() throws {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Test","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"hello","delayMs":100}]}
        """
        let macros = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(macros.count, 1)
        XCTAssertEqual(macros[0].name, "Test")
        XCTAssertEqual(macros[0].actions.count, 1)
        XCTAssertEqual(macros[0].actions[0].text, "hello")
    }

    func testParseArrayOfMacrosJSON() throws {
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"A","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"a","delayMs":0}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"B","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"b","delayMs":50}]}
        ]
        """
        let macros = try MacroStore.parseMacros(from: Data(json.utf8))
        XCTAssertEqual(macros.count, 2)
        XCTAssertEqual(macros[0].name, "A")
        XCTAssertEqual(macros[1].name, "B")
    }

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
        let json = """
        {"foo": 1, "bar": "baz"}
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.invalidStructure = error else {
                XCTFail("Expected invalidStructure, got \(error)")
                return
            }
        }
    }

    func testParseEmptyNameThrows() {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"cmd","delayMs":100}]}
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.validationFailed(let issues) = error else {
                XCTFail("Expected validationFailed, got \(error)")
                return
            }
            XCTAssertTrue(issues.contains(where: { $0.contains("name must not be empty") }))
        }
    }

    func testParseNoActionsThrows() {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"NoActions","actions":[]}
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.validationFailed(let issues) = error else {
                XCTFail("Expected validationFailed, got \(error)")
                return
            }
            XCTAssertTrue(issues.contains(where: { $0.contains("at least one action") }))
        }
    }

    func testParseNegativeDelayThrows() {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Bad","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"cmd","delayMs":-1}]}
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.validationFailed(let issues) = error else {
                XCTFail("Expected validationFailed, got \(error)")
                return
            }
            XCTAssertTrue(issues.contains(where: { $0.contains("delayMs must be >= 0") }))
        }
    }

    func testParseInvalidShortcutThrows() {
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","name":"Bad","shortcutNumber":0,"actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"cmd","delayMs":100}]}
        """
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.validationFailed(let issues) = error else {
                XCTFail("Expected validationFailed, got \(error)")
                return
            }
            XCTAssertTrue(issues.contains(where: { $0.contains("shortcutNumber must be 1–9") }))
        }
    }

    func testParseEmptyArrayThrows() {
        let json = "[]"
        XCTAssertThrowsError(try MacroStore.parseMacros(from: Data(json.utf8))) { error in
            guard case MacroImportError.validationFailed(let issues) = error else {
                XCTFail("Expected validationFailed, got \(error)")
                return
            }
            XCTAssertTrue(issues.contains(where: { $0.contains("empty array") }))
        }
    }

    // MARK: - importMacros

    func testImportAddsMacrosToStore() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        let json = """
        [
          {"id":"00000000-0000-0000-0000-000000000001","name":"Imported1","actions":[{"id":"00000000-0000-0000-0000-000000000010","text":"cmd1","delayMs":100}]},
          {"id":"00000000-0000-0000-0000-000000000002","name":"Imported2","actions":[{"id":"00000000-0000-0000-0000-000000000020","text":"cmd2","delayMs":50}]}
        ]
        """
        let importFile = tmpDir.appendingPathComponent("import.json")
        try Data(json.utf8).write(to: importFile)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 2)
        XCTAssertTrue(result.skipped.isEmpty)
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
        let importFile = tmpDir.appendingPathComponent("import.json")
        try Data(json.utf8).write(to: importFile)

        let result = try store.importMacros(from: importFile)
        XCTAssertEqual(result.imported.count, 1)
        XCTAssertEqual(result.skipped.count, 1)
        XCTAssertTrue(result.skipped[0].contains("Existing"))
        XCTAssertEqual(store.macros.count, 2)
    }

    func testImportAssignsFreshUUIDs() throws {
        let store = MacroStore(fileURL: macrosFileURL)
        let originalID = UUID(uuidString: "00000000-0000-0000-0000-000000000001")!
        let json = """
        {"id":"\(originalID.uuidString)","name":"Test","actions":[{"id":"00000000-0000-0000-0000-000000000002","text":"cmd","delayMs":100}]}
        """
        let importFile = tmpDir.appendingPathComponent("import.json")
        try Data(json.utf8).write(to: importFile)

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
