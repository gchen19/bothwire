import XCTest
@testable import MacTerm

final class MacroTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("MacroTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    private var macrosFileURL: URL {
        tmpDir.appendingPathComponent("macros.json")
    }

    // MARK: - MacroStore CRUD

    func testMacroStoreSaveNew() {
        let store = MacroStore(fileURL: macrosFileURL)
        let macro = Macro(name: "Test", actions: [MacroAction(text: "hello")])
        store.save(macro)

        XCTAssertEqual(store.macros.count, 1)
        XCTAssertEqual(store.macros[0].name, "Test")
    }

    func testMacroStoreSaveExistingUpdates() {
        let store = MacroStore(fileURL: macrosFileURL)
        var macro = Macro(name: "Original", actions: [MacroAction(text: "cmd1")])
        store.save(macro)

        macro.name = "Updated"
        store.save(macro)

        XCTAssertEqual(store.macros.count, 1)
        XCTAssertEqual(store.macros[0].name, "Updated")
    }

    func testMacroStoreSaveWithShortcutClearsConflict() {
        let store = MacroStore(fileURL: macrosFileURL)
        var m1 = Macro(name: "First", actions: [MacroAction(text: "cmd1")], shortcutNumber: 1)
        store.save(m1)

        var m2 = Macro(name: "Second", actions: [MacroAction(text: "cmd2")], shortcutNumber: 1)
        store.save(m2)

        // m1's shortcut should be cleared
        let storedM1 = store.macros.first { $0.id == m1.id }
        XCTAssertNil(storedM1?.shortcutNumber, "Conflicting shortcut should be cleared")
        XCTAssertEqual(store.macros.first { $0.id == m2.id }?.shortcutNumber, 1)
    }

    func testMacroStoreDelete() {
        let store = MacroStore(fileURL: macrosFileURL)
        let macro = Macro(name: "ToDelete", actions: [MacroAction(text: "cmd")])
        store.save(macro)
        XCTAssertEqual(store.macros.count, 1)

        store.delete(macro)
        XCTAssertTrue(store.macros.isEmpty)
    }

    // MARK: - MacroStore shortcuts

    func testMacroForShortcutReturnsCorrect() {
        let store = MacroStore(fileURL: macrosFileURL)
        let macro = Macro(name: "Shortcut3", actions: [MacroAction(text: "cmd")], shortcutNumber: 3)
        store.save(macro)

        let found = store.macroForShortcut(3)
        XCTAssertNotNil(found)
        XCTAssertEqual(found?.name, "Shortcut3")
    }

    func testMacroForShortcutReturnsNilForUnassigned() {
        let store = MacroStore(fileURL: macrosFileURL)
        let macro = Macro(name: "Shortcut3", actions: [MacroAction(text: "cmd")], shortcutNumber: 3)
        store.save(macro)

        XCTAssertNil(store.macroForShortcut(5))
    }

    // MARK: - MacroStore Persistence

    func testMacroStorePersistence() {
        let store1 = MacroStore(fileURL: macrosFileURL)
        store1.save(Macro(name: "Macro1", actions: [MacroAction(text: "cmd1")], shortcutNumber: 1))
        store1.save(Macro(name: "Macro2", actions: [MacroAction(text: "cmd2")]))

        let store2 = MacroStore(fileURL: macrosFileURL)
        XCTAssertEqual(store2.macros.count, 2)
        XCTAssertEqual(store2.macros[0].name, "Macro1")
        XCTAssertEqual(store2.macros[1].name, "Macro2")
    }

    // MARK: - Macro JSON round-trip

    func testMacroJSONRoundTrip() throws {
        let action1 = MacroAction(text: "hello\\r", delayMs: 200)
        let action2 = MacroAction(text: "world\\n", delayMs: 50)
        let macro = Macro(name: "RoundTrip", actions: [action1, action2], shortcutNumber: 5)

        let data = try JSONEncoder().encode(macro)
        let decoded = try JSONDecoder().decode(Macro.self, from: data)

        XCTAssertEqual(decoded.id, macro.id)
        XCTAssertEqual(decoded.name, macro.name)
        XCTAssertEqual(decoded.shortcutNumber, 5)
        XCTAssertEqual(decoded.actions.count, 2)
        XCTAssertEqual(decoded.actions[0].text, action1.text)
        XCTAssertEqual(decoded.actions[0].delayMs, 200)
        XCTAssertEqual(decoded.actions[1].text, action2.text)
        XCTAssertEqual(decoded.actions[1].delayMs, 50)
    }

    func testMacroActionJSONRoundTrip() throws {
        let action = MacroAction(text: "test\\t", delayMs: 150)
        let data = try JSONEncoder().encode(action)
        let decoded = try JSONDecoder().decode(MacroAction.self, from: data)

        XCTAssertEqual(decoded.id, action.id)
        XCTAssertEqual(decoded.text, action.text)
        XCTAssertEqual(decoded.delayMs, 150)
    }

    // MARK: - processEscapes

    func testProcessEscapesCR() {
        let result = processEscapes("cmd\\r")
        XCTAssertEqual(result, Data([0x63, 0x6D, 0x64, 0x0D]))
    }

    func testProcessEscapesLF() {
        let result = processEscapes("cmd\\n")
        XCTAssertEqual(result, Data([0x63, 0x6D, 0x64, 0x0A]))
    }

    func testProcessEscapesTAB() {
        let result = processEscapes("cmd\\t")
        XCTAssertEqual(result, Data([0x63, 0x6D, 0x64, 0x09]))
    }

    func testProcessEscapesBackslash() {
        let result = processEscapes("a\\\\b")
        XCTAssertEqual(result, Data([0x61, 0x5C, 0x62]))
    }

    func testProcessEscapesHexByte() {
        let result = processEscapes("\\x1B")
        XCTAssertEqual(result, Data([0x1B]))
    }

    func testProcessEscapesHexLowercase() {
        let result = processEscapes("\\x1b")
        XCTAssertEqual(result, Data([0x1B]))
    }

    func testProcessEscapesMixedTextAndHex() {
        let result = processEscapes("AT\\r\\n\\x00")
        XCTAssertEqual(result, Data([0x41, 0x54, 0x0D, 0x0A, 0x00]))
    }

    func testProcessEscapesInvalidHex() {
        // \xGG is not valid hex — emit literal \xGG
        let result = processEscapes("\\xGG")
        XCTAssertEqual(result, Data("\\xGG".utf8))
    }

    func testProcessEscapesTrailingBackslash() {
        let result = processEscapes("cmd\\")
        XCTAssertEqual(result, Data([0x63, 0x6D, 0x64, 0x5C]))
    }

    func testProcessEscapesEmpty() {
        let result = processEscapes("")
        XCTAssertEqual(result, Data())
    }

    func testProcessEscapesNoEscapes() {
        let result = processEscapes("hello")
        XCTAssertEqual(result, Data("hello".utf8))
    }

    func testProcessEscapesPartialHex() {
        // \x followed by only 1 char then end
        let result = processEscapes("\\xA")
        // Only 1 hex digit available, then iterator runs out for the second
        // This is treated as invalid hex
        XCTAssertEqual(result, Data("\\xA".utf8))
    }

    func testProcessEscapesMultipleHexBytes() {
        let result = processEscapes("\\xFF\\x00\\x7F")
        XCTAssertEqual(result, Data([0xFF, 0x00, 0x7F]))
    }

    func testProcessEscapesUppercaseX() {
        let result = processEscapes("\\X1B")
        XCTAssertEqual(result, Data([0x1B]))
    }

    // MARK: - runMacro escape sequences

    @MainActor
    func testRunMacroEscapeSequenceCR() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "CR", actions: [MacroAction(text: "cmd\\r", delayMs: 10)])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        XCTAssertGreaterThanOrEqual(receivedData.count, 1)
        let combined = receivedData.reduce(Data()) { $0 + $1 }
        // \r in the action text should be replaced with actual CR (0x0D)
        XCTAssertTrue(combined.contains(0x0D), "\\r should be converted to CR byte")
        XCTAssertTrue(combined.starts(with: "cmd".data(using: .utf8)!))
    }

    @MainActor
    func testRunMacroEscapeSequenceLF() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "LF", actions: [MacroAction(text: "cmd\\n", delayMs: 10)])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        let combined = receivedData.reduce(Data()) { $0 + $1 }
        XCTAssertTrue(combined.contains(0x0A), "\\n should be converted to LF byte")
    }

    @MainActor
    func testRunMacroEscapeSequenceTAB() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "TAB", actions: [MacroAction(text: "cmd\\t", delayMs: 10)])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        let combined = receivedData.reduce(Data()) { $0 + $1 }
        XCTAssertTrue(combined.contains(0x09), "\\t should be converted to TAB byte")
    }

    @MainActor
    func testRunMacroSendsUTF8Data() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "UTF8", actions: [MacroAction(text: "hello", delayMs: 10)])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        let combined = receivedData.reduce(Data()) { $0 + $1 }
        XCTAssertEqual(combined, Data("hello".utf8))
    }

    @MainActor
    func testRunMacroMultipleActionsInOrder() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "Multi", actions: [
            MacroAction(text: "first", delayMs: 10),
            MacroAction(text: "second", delayMs: 10),
            MacroAction(text: "third", delayMs: 10)
        ])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(200))

        XCTAssertEqual(receivedData.count, 3, "Should send 3 actions")
        XCTAssertEqual(receivedData[0], Data("first".utf8))
        XCTAssertEqual(receivedData[1], Data("second".utf8))
        XCTAssertEqual(receivedData[2], Data("third".utf8))
    }

    @MainActor
    func testRunMacroWithHexEscapes() async throws {
        var receivedData: [Data] = []
        let macro = Macro(name: "Hex", actions: [MacroAction(text: "\\x41\\x42\\x43", delayMs: 10)])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        let combined = receivedData.reduce(Data()) { $0 + $1 }
        XCTAssertEqual(combined, Data([0x41, 0x42, 0x43]))  // "ABC"
    }

    @MainActor
    func testRunMacroFileAction() async throws {
        // Write a temp file with known bytes
        let fileURL = tmpDir.appendingPathComponent("test-payload.bin")
        let payload = Data([0xDE, 0xAD, 0xBE, 0xEF])
        try payload.write(to: fileURL)

        var receivedData: [Data] = []
        let action = MacroAction(text: "", delayMs: 10, type: .file, filePath: fileURL.path)
        let macro = Macro(name: "File", actions: [action])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        let combined = receivedData.reduce(Data()) { $0 + $1 }
        XCTAssertEqual(combined, payload)
    }

    @MainActor
    func testRunMacroFileActionMissingFile() async throws {
        var receivedData: [Data] = []
        let action = MacroAction(text: "", delayMs: 10, type: .file, filePath: "/nonexistent/file.bin")
        let macro = Macro(name: "Missing", actions: [action])

        runMacro(macro) { data in
            receivedData.append(data)
        }

        try await Task.sleep(for: .milliseconds(100))

        // Should not crash and should not send any data
        XCTAssertTrue(receivedData.isEmpty)
    }

    // MARK: - Codable backward compatibility

    func testMacroActionDecodesWithoutTypeField() throws {
        // JSON without "type" field — should default to .text
        let json = """
        {"id":"00000000-0000-0000-0000-000000000001","text":"hello","delayMs":100}
        """
        let decoded = try JSONDecoder().decode(MacroAction.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.type, .text)
        XCTAssertEqual(decoded.text, "hello")
        XCTAssertNil(decoded.filePath)
        XCTAssertNil(decoded.fileBookmark)
    }

    func testMacroActionFileRoundTrip() throws {
        let action = MacroAction(text: "", delayMs: 50, type: .file, filePath: "/tmp/test.bin", fileBookmark: Data([0x01, 0x02]))
        let data = try JSONEncoder().encode(action)
        let decoded = try JSONDecoder().decode(MacroAction.self, from: data)

        XCTAssertEqual(decoded.type, .file)
        XCTAssertEqual(decoded.filePath, "/tmp/test.bin")
        XCTAssertEqual(decoded.fileBookmark, Data([0x01, 0x02]))
        XCTAssertEqual(decoded.delayMs, 50)
    }
}
