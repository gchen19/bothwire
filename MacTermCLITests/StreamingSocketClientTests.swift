import XCTest

final class StreamingSocketClientTests: XCTestCase {

    var socketPath: String!
    var serverFD: Int32 = -1

    override func setUp() {
        super.setUp()
        socketPath = "/tmp/macterm-stream-test-\(UUID().uuidString).sock"
    }

    override func tearDown() {
        if serverFD >= 0 {
            close(serverFD)
            serverFD = -1
        }
        unlink(socketPath)
        super.tearDown()
    }

    // MARK: - Tests

    func testConnectAndReceiveEvents() {
        startMockServer()

        let client = StreamingSocketClient(socketPath: socketPath)
        let exp = expectation(description: "event received")

        client.onEvent = { event in
            if event["event"] as? String == "hex" {
                exp.fulfill()
            }
        }

        try! client.connect()

        // Server pushes an event after accepting
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.2) { [weak self] in
            self?.pushToLastClient("{\"event\":\"hex\",\"data\":{\"offset\":0}}\n")
        }

        wait(for: [exp], timeout: 3.0)
        client.disconnect()
    }

    func testDistinguishEventsFromResponses() {
        startMockServer()

        let client = StreamingSocketClient(socketPath: socketPath)
        let eventExp = expectation(description: "event received")
        let responseExp = expectation(description: "response received")

        client.onEvent = { event in
            if event["event"] as? String == "decoder" {
                eventExp.fulfill()
            }
        }

        client.onResponse = { response in
            if response["ok"] as? Bool == true {
                responseExp.fulfill()
            }
        }

        try! client.connect()

        DispatchQueue.global().asyncAfter(deadline: .now() + 0.2) { [weak self] in
            // Push a response
            self?.pushToLastClient("{\"ok\":true,\"subscribed\":[\"decoder\"]}\n")
            // Push an event
            self?.pushToLastClient("{\"event\":\"decoder\",\"data\":{\"summary\":\"OK\"}}\n")
        }

        wait(for: [responseExp, eventExp], timeout: 3.0)
        client.disconnect()
    }

    func testHandlesDisconnect() {
        startMockServer()

        let client = StreamingSocketClient(socketPath: socketPath)
        let exp = expectation(description: "disconnect detected")

        client.onDisconnect = {
            exp.fulfill()
        }

        try! client.connect()

        // Close the server-side client socket
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.3) { [weak self] in
            self?.closeLastClient()
        }

        wait(for: [exp], timeout: 3.0)
    }

    func testPartialLineBuffering() {
        startMockServer()

        let client = StreamingSocketClient(socketPath: socketPath)
        let exp = expectation(description: "full event received")

        client.onEvent = { event in
            if event["event"] as? String == "rx" {
                exp.fulfill()
            }
        }

        try! client.connect()

        // Send partial then rest
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.2) { [weak self] in
            self?.pushToLastClient("{\"event\":\"rx\"")
            Thread.sleep(forTimeInterval: 0.1)
            self?.pushToLastClient(",\"data\":{\"text\":\"hi\"}}\n")
        }

        wait(for: [exp], timeout: 3.0)
        client.disconnect()
    }

    // MARK: - Mock Server

    private var lastClientFD: Int32 = -1
    private let clientLock = NSLock()

    private func startMockServer() {
        serverFD = socket(AF_UNIX, SOCK_STREAM, 0)
        guard serverFD >= 0 else { XCTFail("Failed to create socket"); return }

        unlink(socketPath)

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = socketPath.utf8CString
        let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for i in 0..<min(pathBytes.count, maxLen - 1) {
                buf[i] = UInt8(bitPattern: pathBytes[i])
            }
        }

        withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.bind(serverFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        listen(serverFD, 5)

        // Accept in background
        let fd = serverFD
        DispatchQueue.global().async { [weak self] in
            let clientFD = accept(fd, nil, nil)
            if clientFD >= 0 {
                self?.clientLock.lock()
                self?.lastClientFD = clientFD
                self?.clientLock.unlock()
            }
        }

        Thread.sleep(forTimeInterval: 0.05)
    }

    private func pushToLastClient(_ string: String) {
        clientLock.lock()
        let fd = lastClientFD
        clientLock.unlock()
        guard fd >= 0 else { return }
        _ = string.withCString { write(fd, $0, string.utf8.count) }
    }

    private func closeLastClient() {
        clientLock.lock()
        let fd = lastClientFD
        lastClientFD = -1
        clientLock.unlock()
        if fd >= 0 { close(fd) }
    }
}
