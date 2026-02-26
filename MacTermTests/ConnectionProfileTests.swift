import XCTest
@testable import MacTerm

final class ConnectionProfileTests: XCTestCase {

    private var tmpDir: URL!

    override func setUp() {
        super.setUp()
        tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("ProfileTests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tmpDir)
        super.tearDown()
    }

    private var profilesFileURL: URL {
        tmpDir.appendingPathComponent("profiles.json")
    }

    // MARK: - toSessionConfig: Serial

    func testToSessionConfigSerial() {
        var profile = ConnectionProfile(name: "Serial Test", connectionType: "Serial")
        profile.serialPort = "/dev/cu.usbserial-1234"
        profile.baudRate = 9600
        profile.dataBits = 7
        profile.stopBits = "2"
        profile.parity = "Even"
        profile.flowControlCTS = true
        profile.flowControlXON = false

        let config = profile.toSessionConfig()
        XCTAssertEqual(config.connectionType, .serial)
        XCTAssertEqual(config.serialPort, "/dev/cu.usbserial-1234")
        XCTAssertEqual(config.baudRate, 9600)
        XCTAssertEqual(config.serialPortConfig.dataBits, .seven)
        XCTAssertEqual(config.serialPortConfig.stopBits, .two)
        XCTAssertEqual(config.serialPortConfig.parity, .even)
        XCTAssertTrue(config.serialPortConfig.flowControlCTS)
        XCTAssertFalse(config.serialPortConfig.flowControlXON)
    }

    // MARK: - toSessionConfig: SSH

    func testToSessionConfigSSH() {
        var profile = ConnectionProfile(name: "SSH Test", connectionType: "SSH")
        profile.host = "server.example.com"
        profile.port = 2222
        profile.username = "admin"
        profile.sshIdentityFile = "/Users/me/.ssh/id_rsa"

        let config = profile.toSessionConfig()
        XCTAssertEqual(config.connectionType, .ssh)
        XCTAssertEqual(config.host, "server.example.com")
        XCTAssertEqual(config.port, 2222)
        XCTAssertEqual(config.username, "admin")
        XCTAssertEqual(config.sshIdentityFile, "/Users/me/.ssh/id_rsa")
    }

    // MARK: - toSessionConfig: Shell

    func testToSessionConfigShell() {
        let profile = ConnectionProfile(name: "Shell Test", connectionType: "Local Shell")
        let config = profile.toSessionConfig()
        XCTAssertEqual(config.connectionType, .shell)
    }

    // MARK: - from() round-trip

    func testFromRoundTripSerial() {
        var config = SessionConfig(name: "RT Serial", connectionType: .serial)
        config.serialPort = "/dev/cu.test"
        config.baudRate = 57600
        config.serialPortConfig.dataBits = .six
        config.serialPortConfig.stopBits = .onePointFive
        config.serialPortConfig.parity = .odd
        config.serialPortConfig.flowControlCTS = false
        config.serialPortConfig.flowControlXON = true

        let profile = ConnectionProfile.from(config)
        let restored = profile.toSessionConfig()

        XCTAssertEqual(restored.connectionType, .serial)
        XCTAssertEqual(restored.serialPort, "/dev/cu.test")
        XCTAssertEqual(restored.baudRate, 57600)
        XCTAssertEqual(restored.serialPortConfig.dataBits, .six)
        XCTAssertEqual(restored.serialPortConfig.stopBits, .onePointFive)
        XCTAssertEqual(restored.serialPortConfig.parity, .odd)
        XCTAssertFalse(restored.serialPortConfig.flowControlCTS)
        XCTAssertTrue(restored.serialPortConfig.flowControlXON)
    }

    func testFromRoundTripSSH() {
        var config = SessionConfig(name: "RT SSH", connectionType: .ssh)
        config.host = "host.test"
        config.port = 443
        config.username = "testuser"
        config.sshIdentityFile = "/path/to/key"

        let profile = ConnectionProfile.from(config)
        let restored = profile.toSessionConfig()

        XCTAssertEqual(restored.connectionType, .ssh)
        XCTAssertEqual(restored.host, "host.test")
        XCTAssertEqual(restored.port, 443)
        XCTAssertEqual(restored.username, "testuser")
        XCTAssertEqual(restored.sshIdentityFile, "/path/to/key")
    }

    func testFromRoundTripShell() {
        let config = SessionConfig(name: "RT Shell", connectionType: .shell)
        let profile = ConnectionProfile.from(config)
        let restored = profile.toSessionConfig()
        XCTAssertEqual(restored.connectionType, .shell)
    }

    // MARK: - Legacy flow control

    func testLegacyFlowControlRTSCTS() {
        var profile = ConnectionProfile(name: "Legacy", connectionType: "Serial")
        profile.serialPort = "/dev/test"
        profile.baudRate = 115200
        profile.flowControl = "RTS/CTS"
        profile.flowControlCTS = nil
        profile.flowControlXON = nil

        let config = profile.toSessionConfig()
        XCTAssertTrue(config.serialPortConfig.flowControlCTS)
        XCTAssertFalse(config.serialPortConfig.flowControlXON)
    }

    func testLegacyFlowControlXONXOFF() {
        var profile = ConnectionProfile(name: "Legacy", connectionType: "Serial")
        profile.serialPort = "/dev/test"
        profile.baudRate = 115200
        profile.flowControl = "XON/XOFF"
        profile.flowControlCTS = nil
        profile.flowControlXON = nil

        let config = profile.toSessionConfig()
        XCTAssertFalse(config.serialPortConfig.flowControlCTS)
        XCTAssertTrue(config.serialPortConfig.flowControlXON)
    }

    // MARK: - JSON round-trip

    func testJSONRoundTrip() throws {
        var profile = ConnectionProfile(name: "JSON Test", connectionType: "Serial")
        profile.serialPort = "/dev/cu.test"
        profile.baudRate = 9600
        profile.dataBits = 8
        profile.stopBits = "1"
        profile.parity = "None"
        profile.flowControlCTS = true
        profile.flowControlXON = false
        profile.host = nil
        profile.port = nil

        let encoder = JSONEncoder()
        let data = try encoder.encode(profile)
        let decoder = JSONDecoder()
        let decoded = try decoder.decode(ConnectionProfile.self, from: data)

        XCTAssertEqual(decoded.id, profile.id)
        XCTAssertEqual(decoded.name, profile.name)
        XCTAssertEqual(decoded.connectionType, profile.connectionType)
        XCTAssertEqual(decoded.serialPort, profile.serialPort)
        XCTAssertEqual(decoded.baudRate, profile.baudRate)
        XCTAssertEqual(decoded.dataBits, profile.dataBits)
        XCTAssertEqual(decoded.stopBits, profile.stopBits)
        XCTAssertEqual(decoded.parity, profile.parity)
        XCTAssertEqual(decoded.flowControlCTS, profile.flowControlCTS)
        XCTAssertEqual(decoded.flowControlXON, profile.flowControlXON)
    }

    // MARK: - ProfileStore CRUD

    func testProfileStoreSaveNewProfile() {
        let store = ProfileStore(fileURL: profilesFileURL)
        let profile = ConnectionProfile(name: "New", connectionType: "SSH")
        store.save(profile)

        XCTAssertEqual(store.profiles.count, 1)
        XCTAssertEqual(store.profiles[0].name, "New")
    }

    func testProfileStoreSaveExistingUpdatesInPlace() {
        let store = ProfileStore(fileURL: profilesFileURL)
        var profile = ConnectionProfile(name: "Original", connectionType: "SSH")
        store.save(profile)

        profile.name = "Updated"
        store.save(profile)

        XCTAssertEqual(store.profiles.count, 1)
        XCTAssertEqual(store.profiles[0].name, "Updated")
    }

    func testProfileStoreDelete() {
        let store = ProfileStore(fileURL: profilesFileURL)
        let profile = ConnectionProfile(name: "ToDelete", connectionType: "SSH")
        store.save(profile)
        XCTAssertEqual(store.profiles.count, 1)

        store.delete(profile)
        XCTAssertTrue(store.profiles.isEmpty)
    }

    func testProfileStoreMarkUsed() {
        let store = ProfileStore(fileURL: profilesFileURL)
        let profile = ConnectionProfile(name: "Usage", connectionType: "SSH")
        store.save(profile)
        XCTAssertNil(store.profiles[0].lastUsedAt)

        store.markUsed(profile)
        XCTAssertNotNil(store.profiles[0].lastUsedAt)
    }

    // MARK: - ProfileStore Persistence

    func testProfileStorePersistence() {
        let store1 = ProfileStore(fileURL: profilesFileURL)
        store1.save(ConnectionProfile(name: "Persist1", connectionType: "SSH"))
        store1.save(ConnectionProfile(name: "Persist2", connectionType: "Serial"))

        // Create a new store from the same file
        let store2 = ProfileStore(fileURL: profilesFileURL)
        XCTAssertEqual(store2.profiles.count, 2)
        XCTAssertEqual(store2.profiles[0].name, "Persist1")
        XCTAssertEqual(store2.profiles[1].name, "Persist2")
    }

    func testProfileStoreEmptyFileStartsEmpty() {
        let store = ProfileStore(fileURL: profilesFileURL)
        XCTAssertTrue(store.profiles.isEmpty)
    }
}
