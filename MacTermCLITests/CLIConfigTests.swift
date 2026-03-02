import XCTest

final class CLIConfigTests: XCTestCase {

    var tempDir: URL!
    var configURL: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("macterm-cli-config-test-\(UUID().uuidString)")
        configURL = tempDir.appendingPathComponent("cli.json")
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - Load

    func testLoadMissingConfigReturnsDefaults() {
        let config = CLIConfig.load(from: configURL)
        XCTAssertNil(config.defaultSession)
        XCTAssertNil(config.outputFormat)
        XCTAssertNil(config.appSocket)
        XCTAssertNil(config.defaultBaud)
    }

    func testLoadCorruptedFileReturnsDefaults() throws {
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        try Data("not json".utf8).write(to: configURL)

        let config = CLIConfig.load(from: configURL)
        XCTAssertNil(config.defaultSession)
    }

    // MARK: - Save & Load Round-trip

    func testSaveAndLoad() throws {
        var config = CLIConfig()
        config.defaultSession = "test-session-id"
        config.outputFormat = "json"
        config.appSocket = "/tmp/custom.sock"
        config.defaultBaud = 9600

        try config.save(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        XCTAssertEqual(loaded.defaultSession, "test-session-id")
        XCTAssertEqual(loaded.outputFormat, "json")
        XCTAssertEqual(loaded.appSocket, "/tmp/custom.sock")
        XCTAssertEqual(loaded.defaultBaud, 9600)
    }

    func testSaveCreatesDirectory() throws {
        let nested = tempDir.appendingPathComponent("sub/dir/cli.json")
        var config = CLIConfig()
        config.defaultBaud = 115200
        try config.save(to: nested)

        let loaded = CLIConfig.load(from: nested)
        XCTAssertEqual(loaded.defaultBaud, 115200)
    }

    func testPartialConfig() throws {
        var config = CLIConfig()
        config.outputFormat = "json"
        try config.save(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        XCTAssertNil(loaded.defaultSession)
        XCTAssertEqual(loaded.outputFormat, "json")
        XCTAssertNil(loaded.appSocket)
        XCTAssertNil(loaded.defaultBaud)
    }

    // MARK: - Effective Values (GlobalOptions integration)

    func testEffectiveSessionFallsBackToConfig() throws {
        var config = CLIConfig()
        config.defaultSession = "config-session"
        try config.save(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        // Simulate: session == nil → config wins
        let session: String? = nil
        let effective = session ?? loaded.defaultSession
        XCTAssertEqual(effective, "config-session")
    }

    func testEffectiveJSONFromConfig() throws {
        var config = CLIConfig()
        config.outputFormat = "json"
        try config.save(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        let jsonFlag = false
        let effectiveJSON = jsonFlag || (loaded.outputFormat == "json")
        XCTAssertTrue(effectiveJSON)
    }

    func testCommandLineOverridesConfig() throws {
        var config = CLIConfig()
        config.defaultSession = "config-session"
        try config.save(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        let session: String? = "explicit-session"
        let effective = session ?? loaded.defaultSession
        XCTAssertEqual(effective, "explicit-session")
    }

    func testCodingKeysMatchJSON() throws {
        let json = """
        {
            "app_socket": "/tmp/test.sock",
            "default_baud": 57600,
            "default_session": "abc",
            "output_format": "text"
        }
        """
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        try Data(json.utf8).write(to: configURL)

        let loaded = CLIConfig.load(from: configURL)
        XCTAssertEqual(loaded.appSocket, "/tmp/test.sock")
        XCTAssertEqual(loaded.defaultBaud, 57600)
        XCTAssertEqual(loaded.defaultSession, "abc")
        XCTAssertEqual(loaded.outputFormat, "text")
    }
}
