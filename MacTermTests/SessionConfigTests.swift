import XCTest
@testable import MacTerm

final class SessionConfigTests: XCTestCase {

    // MARK: - SSH processInfo

    func testSSHProcessInfoBasic() {
        var config = SessionConfig(name: "Test SSH", connectionType: .ssh)
        config.host = "example.com"
        config.port = 22
        config.username = "admin"

        let info = config.processInfo
        XCTAssertEqual(info.executable, "/usr/bin/ssh")
        XCTAssertEqual(info.args, ["-p", "22", "admin@example.com"])
    }

    func testSSHProcessInfoWithIdentityFile() {
        var config = SessionConfig(name: "Test SSH", connectionType: .ssh)
        config.host = "server.local"
        config.port = 2222
        config.username = "deploy"
        config.sshIdentityFile = "/home/user/.ssh/id_ed25519"

        let info = config.processInfo
        XCTAssertEqual(info.executable, "/usr/bin/ssh")
        XCTAssertEqual(info.args, ["-p", "2222", "-i", "/home/user/.ssh/id_ed25519", "deploy@server.local"])
    }

    func testSSHProcessInfoWithEmptyIdentityFile() {
        var config = SessionConfig(name: "Test SSH", connectionType: .ssh)
        config.host = "host.com"
        config.port = 22
        config.username = "user"
        config.sshIdentityFile = ""

        let info = config.processInfo
        // Empty identity file should be treated same as nil
        XCTAssertFalse(info.args.contains("-i"))
    }

    func testSSHProcessInfoWithoutUsername() {
        var config = SessionConfig(name: "Test SSH", connectionType: .ssh)
        config.host = "bare.host"
        config.port = 22
        config.username = ""

        let info = config.processInfo
        XCTAssertEqual(info.args, ["-p", "22", "bare.host"])
    }

    // MARK: - Shell processInfo

    func testShellProcessInfoUsesLogin() {
        let config = SessionConfig(name: "Test Shell", connectionType: .shell)
        let info = config.processInfo

        // Should use $SHELL or /bin/zsh fallback
        XCTAssertFalse(info.executable.isEmpty)
        XCTAssertEqual(info.args, ["--login"])
    }

    func testShellProcessInfoExecutableExists() {
        let config = SessionConfig(name: "Test Shell", connectionType: .shell)
        let info = config.processInfo
        XCTAssertTrue(FileManager.default.fileExists(atPath: info.executable),
                      "Shell executable \(info.executable) should exist")
    }

    // MARK: - ConnectionType systemImage

    func testSerialSystemImage() {
        XCTAssertEqual(ConnectionType.serial.systemImage, "cable.connector")
    }

    func testSSHSystemImage() {
        XCTAssertEqual(ConnectionType.ssh.systemImage, "network")
    }

    func testShellSystemImage() {
        XCTAssertEqual(ConnectionType.shell.systemImage, "terminal")
    }

    // MARK: - ConnectionType rawValue

    func testConnectionTypeRawValues() {
        XCTAssertEqual(ConnectionType.serial.rawValue, "Serial")
        XCTAssertEqual(ConnectionType.ssh.rawValue, "SSH")
        XCTAssertEqual(ConnectionType.shell.rawValue, "Local Shell")
    }
}
