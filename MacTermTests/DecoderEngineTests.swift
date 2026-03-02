import XCTest
@testable import MacTerm

final class DecoderEngineTests: XCTestCase {

    var engine: DecoderEngine!
    var store: DecoderStore!
    var tempDir: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)

        let storeURL = tempDir.appendingPathComponent("decoders.json")
        let decodersDir = tempDir.appendingPathComponent("decoders")
        store = DecoderStore(fileURL: storeURL, decodersDir: decodersDir)
        engine = DecoderEngine()
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - Multi-Decoder Processing

    func testProcessDataWithATDecoder() {
        // Enable AT decoder
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: false))
        engine.configure(with: store)

        let data = "OK\r\n".data(using: .utf8)!
        let result = engine.processData(data, direction: .rx)

        // Without ANSI injection, should return original data
        XCTAssertEqual(result, data)

        // Give async message append time to process
        let expectation = XCTestExpectation(description: "Messages appended")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            guard self.engine.messages.count == 1 else {
                XCTFail("Expected 1 message, got \(self.engine.messages.count)")
                expectation.fulfill()
                return
            }
            XCTAssertEqual(self.engine.messages[0].color, .green)
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 2.0)
    }

    func testProcessDataWithNMEADecoder() {
        store.updateConfig(DecoderConfig(id: "nmea-0183", enabled: true, ansiInjectionEnabled: false))
        engine.configure(with: store)

        let sentence = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*4F\r\n"
        let data = sentence.data(using: .utf8)!
        engine.processData(data, direction: .rx)

        let expectation = XCTestExpectation(description: "Messages appended")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            guard self.engine.messages.count == 1 else {
                XCTFail("Expected 1 message, got \(self.engine.messages.count)")
                expectation.fulfill()
                return
            }
            XCTAssertTrue(self.engine.messages[0].summary.contains("GPGGA"))
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 2.0)
    }

    // MARK: - ANSI Injection Toggle

    func testANSIInjectionEnabled() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: true))
        engine.configure(with: store)
        engine.ansiInjectionActive = true

        let data = "OK\r\n".data(using: .utf8)!
        let result = engine.processData(data, direction: .rx)

        // With ANSI injection enabled, result should contain ANSI codes
        let str = String(data: result, encoding: .utf8)!
        XCTAssertTrue(str.contains("\u{1B}["), "Should contain ANSI escape codes")
    }

    func testANSIInjectionDisabled() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: false))
        engine.configure(with: store)

        let data = "OK\r\n".data(using: .utf8)!
        let result = engine.processData(data, direction: .rx)

        // Without ANSI injection, result should be original data
        XCTAssertEqual(result, data)
    }

    // MARK: - Disabled Decoder

    func testDisabledDecoderSkipped() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: false, ansiInjectionEnabled: false))
        engine.configure(with: store)

        let data = "OK\r\n".data(using: .utf8)!
        engine.processData(data, direction: .rx)

        let expectation = XCTestExpectation(description: "Messages check")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
            XCTAssertTrue(self.engine.messages.isEmpty, "Disabled decoder should not produce messages")
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 1.0)
    }

    // MARK: - Pause/Clear

    func testPausePreventsMessageAccumulation() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true))
        engine.configure(with: store)
        engine.isPaused = true

        let data = "OK\r\n".data(using: .utf8)!
        engine.processData(data, direction: .rx)

        let expectation = XCTestExpectation(description: "Messages check")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
            XCTAssertTrue(self.engine.messages.isEmpty, "Paused engine should not accumulate messages")
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 1.0)
    }

    func testClearRemovesAllMessages() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true))
        engine.configure(with: store)

        let data = "OK\r\nERROR\r\n".data(using: .utf8)!
        engine.processData(data, direction: .rx)

        let expectation = XCTestExpectation(description: "Messages added then cleared")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
            XCTAssertFalse(self.engine.messages.isEmpty)
            self.engine.clear()
            XCTAssertTrue(self.engine.messages.isEmpty)
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 1.0)
    }

    // MARK: - Message Trimming

    func testMessageTrimmingAtMax() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true))
        engine.configure(with: store)
        engine.maxMessages = 5

        // Send more than maxMessages lines
        for i in 0..<10 {
            let data = "OK\(i)\r\n".data(using: .utf8)!
            engine.processData(data, direction: .rx)
        }

        let expectation = XCTestExpectation(description: "Trimming check")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            XCTAssertLessThanOrEqual(self.engine.messages.count, 5, "Messages should be trimmed to max")
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 2.0)
    }

    // MARK: - Reset

    func testResetDecodersClearsMessages() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true))
        engine.configure(with: store)

        let data = "OK\r\n".data(using: .utf8)!
        engine.processData(data, direction: .rx)

        let expectation = XCTestExpectation(description: "Reset check")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
            XCTAssertFalse(self.engine.messages.isEmpty)
            self.engine.resetDecoders()
            XCTAssertTrue(self.engine.messages.isEmpty)
            expectation.fulfill()
        }
        wait(for: [expectation], timeout: 1.0)
    }

    // MARK: - Multiple Decoders Enabled

    func testMultipleDecodersCanBeEnabled() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true))
        store.updateConfig(DecoderConfig(id: "nmea-0183", enabled: true))
        engine.configure(with: store)

        XCTAssertEqual(engine.enabledDecoderIDs.count, 2)
        XCTAssertTrue(engine.enabledDecoderIDs.contains("at-commands"))
        XCTAssertTrue(engine.enabledDecoderIDs.contains("nmea-0183"))
    }

    // MARK: - Multi-Observer Tests

    func testMultipleMessagesDecodedObservers() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: false))
        engine.configure(with: store)

        var observer1Messages: [DecodedMessage] = []
        var observer2Messages: [DecodedMessage] = []

        let token1 = UUID()
        let token2 = UUID()
        engine.messagesDecodedObservers[token1] = { msgs in observer1Messages.append(contentsOf: msgs) }
        engine.messagesDecodedObservers[token2] = { msgs in observer2Messages.append(contentsOf: msgs) }

        let data = "OK\r\n".data(using: .utf8)!
        engine.processData(data, direction: .rx)

        // Both observers should be called
        XCTAssertFalse(observer1Messages.isEmpty)
        XCTAssertFalse(observer2Messages.isEmpty)

        engine.messagesDecodedObservers.removeValue(forKey: token1)
        engine.messagesDecodedObservers.removeValue(forKey: token2)
    }

    func testRemoveOneMessagesDecodedObserver() {
        store.updateConfig(DecoderConfig(id: "at-commands", enabled: true, ansiInjectionEnabled: false))
        engine.configure(with: store)

        var observer1Count = 0
        var observer2Count = 0

        let token1 = UUID()
        let token2 = UUID()
        engine.messagesDecodedObservers[token1] = { _ in observer1Count += 1 }
        engine.messagesDecodedObservers[token2] = { _ in observer2Count += 1 }

        // Both fire
        engine.processData("OK\r\n".data(using: .utf8)!, direction: .rx)
        XCTAssertEqual(observer1Count, 1)
        XCTAssertEqual(observer2Count, 1)

        // Remove one
        engine.messagesDecodedObservers.removeValue(forKey: token1)

        engine.processData("ERROR\r\n".data(using: .utf8)!, direction: .rx)
        XCTAssertEqual(observer1Count, 1) // unchanged
        XCTAssertEqual(observer2Count, 2) // still fires

        engine.messagesDecodedObservers.removeValue(forKey: token2)
    }
}
