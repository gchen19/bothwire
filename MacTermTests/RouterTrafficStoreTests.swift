import XCTest
@testable import MacTerm

final class RouterTrafficStoreTests: XCTestCase {

    // MARK: - Append and Retrieve

    func testAppendCreatesEntries() {
        let store = RouterTrafficStore()
        store.append(data: Data([0x01, 0x02, 0x03]), direction: .aToB)
        store.flush()
        XCTAssertEqual(store.entries.count, 1)
        XCTAssertEqual(store.entries[0].direction, .aToB)
        XCTAssertEqual(store.entries[0].data, Data([0x01, 0x02, 0x03]))
    }

    func testAppendBothDirections() {
        let store = RouterTrafficStore()
        store.append(data: Data([0x01]), direction: .aToB)
        // Sleep to exceed coalesce window so they don't merge
        Thread.sleep(forTimeInterval: 0.02)
        store.append(data: Data([0x02]), direction: .bToA)
        store.flush()
        XCTAssertEqual(store.entries.count, 2)
        XCTAssertEqual(store.entries[0].direction, .aToB)
        XCTAssertEqual(store.entries[1].direction, .bToA)
    }

    func testByteCounters() {
        let store = RouterTrafficStore()
        store.append(data: Data([0x01, 0x02, 0x03]), direction: .aToB)
        store.append(data: Data([0x04, 0x05]), direction: .bToA)
        XCTAssertEqual(store.bytesAtoB, 3)
        XCTAssertEqual(store.bytesBtoA, 2)
        XCTAssertEqual(store.totalBytes, 5)
    }

    // MARK: - Ring Buffer Eviction

    func testRingBufferEviction() {
        let store = RouterTrafficStore(maxEntries: 5)
        for i in 0..<10 {
            store.append(data: Data([UInt8(i)]), direction: .aToB)
            // Exceed coalesce window
            Thread.sleep(forTimeInterval: 0.02)
        }
        store.flush()
        XCTAssertLessThanOrEqual(store.entries.count, 5)
        XCTAssertGreaterThan(store.evictedCount, 0)
    }

    // MARK: - Pause

    func testPauseSuppressesAccumulation() {
        let store = RouterTrafficStore()
        store.isPaused = true
        store.append(data: Data([0x01, 0x02]), direction: .aToB)
        store.flush()
        XCTAssertEqual(store.entries.count, 0)
        XCTAssertEqual(store.bytesAtoB, 0)
    }

    // MARK: - Clear

    func testClearResetsState() {
        let store = RouterTrafficStore()
        store.append(data: Data([0x01, 0x02]), direction: .aToB)
        store.flush()
        XCTAssertEqual(store.entries.count, 1)

        store.clear()
        XCTAssertEqual(store.entries.count, 0)
        XCTAssertEqual(store.bytesAtoB, 0)
        XCTAssertEqual(store.bytesBtoA, 0)
        XCTAssertEqual(store.evictedCount, 0)
    }

    // MARK: - Coalescing

    func testCoalescesSameDirectionWithinWindow() {
        let store = RouterTrafficStore()
        // Append two chunks quickly (within 10ms coalesce window)
        store.append(data: Data([0x01]), direction: .aToB)
        store.append(data: Data([0x02]), direction: .aToB)
        store.flush()
        // Should be coalesced into one entry
        XCTAssertEqual(store.entries.count, 1)
        XCTAssertEqual(store.entries[0].data, Data([0x01, 0x02]))
    }

    func testDirectionChangeForcesNewEntry() {
        let store = RouterTrafficStore()
        store.append(data: Data([0x01]), direction: .aToB)
        store.append(data: Data([0x02]), direction: .bToA)
        store.flush()
        XCTAssertEqual(store.entries.count, 2)
    }

    // MARK: - TrafficEntry Formatting

    func testHexString() {
        let entry = TrafficEntry(timestamp: Date(), direction: .aToB, data: Data([0x48, 0x65, 0x6C, 0x6C, 0x6F]))
        XCTAssertEqual(entry.hexString, "48 65 6C 6C 6F")
    }

    func testAsciiString() {
        let entry = TrafficEntry(timestamp: Date(), direction: .aToB, data: Data([0x48, 0x65, 0x6C, 0x6C, 0x6F]))
        XCTAssertEqual(entry.asciiString, "Hello")
    }

    func testAsciiStringNonPrintable() {
        let entry = TrafficEntry(timestamp: Date(), direction: .bToA, data: Data([0x01, 0x41, 0xFF]))
        XCTAssertEqual(entry.asciiString, ".A.")
    }

    func testDirectionLabel() {
        let a = TrafficEntry(timestamp: Date(), direction: .aToB, data: Data())
        let b = TrafficEntry(timestamp: Date(), direction: .bToA, data: Data())
        XCTAssertEqual(a.directionLabel, "A\u{2192}B")
        XCTAssertEqual(b.directionLabel, "B\u{2192}A")
    }
}
