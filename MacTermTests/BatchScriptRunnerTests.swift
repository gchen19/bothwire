import XCTest
@testable import MacTerm

final class BatchScriptRunnerTests: XCTestCase {

    // MARK: - Initial State

    func testInitialState() {
        let runner = BatchScriptRunner()
        XCTAssertEqual(runner.state, .idle)
        XCTAssertTrue(runner.entries.isEmpty)
        XCTAssertEqual(runner.currentIndex, 0)
        XCTAssertNil(runner.startTime)
        XCTAssertNil(runner.endTime)
    }

    // MARK: - Configure

    func testConfigure() {
        let runner = BatchScriptRunner()
        let scripts = makeScripts(count: 3)

        runner.configure(scripts: scripts)

        XCTAssertEqual(runner.entries.count, 3)
        XCTAssertEqual(runner.entries[0].script.name, "script_0")
        XCTAssertEqual(runner.entries[1].script.name, "script_1")
        XCTAssertEqual(runner.entries[2].script.name, "script_2")

        for entry in runner.entries {
            if case .pending = entry.status {} else {
                XCTFail("Expected .pending status, got \(entry.status)")
            }
        }
        XCTAssertEqual(runner.state, .idle)
        XCTAssertEqual(runner.currentIndex, 0)
    }

    // MARK: - Reset

    func testReset() {
        let runner = BatchScriptRunner()
        let scripts = makeScripts(count: 2)
        runner.configure(scripts: scripts)

        // Simulate some state
        runner.entries[0].status = .passed(exitCode: 0, duration: 1.0)

        runner.reset()

        XCTAssertEqual(runner.state, .idle)
        XCTAssertTrue(runner.entries.isEmpty)
        XCTAssertEqual(runner.currentIndex, 0)
        XCTAssertNil(runner.startTime)
        XCTAssertNil(runner.endTime)
    }

    // MARK: - Computed Counts

    func testComputedCounts() {
        let runner = BatchScriptRunner()
        let scripts = makeScripts(count: 5)
        runner.configure(scripts: scripts)

        // Mix of statuses
        runner.entries[0].status = .passed(exitCode: 0, duration: 1.0)
        runner.entries[1].status = .passed(exitCode: 0, duration: 2.0)
        runner.entries[2].status = .failed(exitCode: 1, duration: 3.0)
        runner.entries[3].status = .skipped
        runner.entries[4].status = .skipped

        XCTAssertEqual(runner.passedCount, 2)
        XCTAssertEqual(runner.failedCount, 1)
        XCTAssertEqual(runner.skippedCount, 2)
    }

    func testProgress() {
        let runner = BatchScriptRunner()
        let scripts = makeScripts(count: 4)
        runner.configure(scripts: scripts)

        XCTAssertEqual(runner.progress, 0.0)

        runner.entries[0].status = .passed(exitCode: 0, duration: 1.0)
        XCTAssertEqual(runner.progress, 0.25)

        runner.entries[1].status = .failed(exitCode: 1, duration: 1.0)
        XCTAssertEqual(runner.progress, 0.5)

        runner.entries[2].status = .skipped
        runner.entries[3].status = .skipped
        XCTAssertEqual(runner.progress, 1.0)
    }

    func testProgressEmpty() {
        let runner = BatchScriptRunner()
        XCTAssertEqual(runner.progress, 0.0)
    }

    // MARK: - Options Defaults

    func testOptionsDefaults() {
        let options = BatchScriptRunner.BatchOptions()
        XCTAssertTrue(options.stopOnFirstFailure)
        XCTAssertFalse(options.clearLogBetweenScripts)
        XCTAssertEqual(options.interScriptDelay, 2.0)
    }

    // MARK: - StopAll Marks Skipped

    func testStopAllMarksSkipped() {
        let runner = BatchScriptRunner()
        let scripts = makeScripts(count: 4)
        runner.configure(scripts: scripts)

        // Simulate: first passed, second running, rest pending
        runner.entries[0].status = .passed(exitCode: 0, duration: 1.0)
        runner.entries[1].status = .running
        runner.currentIndex = 1

        // Manually set state to running so stopAll proceeds
        runner.state = .running

        MainActor.assumeIsolated {
            runner.stopAll()
        }

        XCTAssertEqual(runner.state, .stopped)
        // Entry[1] was running → should be marked failed
        if case .failed(let code, _) = runner.entries[1].status {
            XCTAssertEqual(code, -1)
        } else {
            XCTFail("Expected .failed for current running script")
        }
        // Entry[2] and [3] were pending → should be skipped
        if case .skipped = runner.entries[2].status {} else {
            XCTFail("Expected .skipped for entry 2")
        }
        if case .skipped = runner.entries[3].status {} else {
            XCTFail("Expected .skipped for entry 3")
        }
        XCTAssertNotNil(runner.endTime)
    }

    // MARK: - ScriptStatus Equality

    func testScriptStatusEquality() {
        XCTAssertEqual(BatchScriptRunner.ScriptStatus.pending, .pending)
        XCTAssertEqual(BatchScriptRunner.ScriptStatus.running, .running)
        XCTAssertEqual(BatchScriptRunner.ScriptStatus.skipped, .skipped)
        XCTAssertEqual(
            BatchScriptRunner.ScriptStatus.passed(exitCode: 0, duration: 1.5),
            .passed(exitCode: 0, duration: 1.5)
        )
        XCTAssertEqual(
            BatchScriptRunner.ScriptStatus.failed(exitCode: 1, duration: 2.0),
            .failed(exitCode: 1, duration: 2.0)
        )
        XCTAssertNotEqual(
            BatchScriptRunner.ScriptStatus.passed(exitCode: 0, duration: 1.0),
            .failed(exitCode: 0, duration: 1.0)
        )
    }

    // MARK: - BatchState Equality

    func testBatchStateEquality() {
        XCTAssertEqual(BatchScriptRunner.BatchState.idle, .idle)
        XCTAssertEqual(BatchScriptRunner.BatchState.running, .running)
        XCTAssertEqual(BatchScriptRunner.BatchState.completed, .completed)
        XCTAssertEqual(BatchScriptRunner.BatchState.stopped, .stopped)
        XCTAssertNotEqual(BatchScriptRunner.BatchState.idle, .running)
    }

    // MARK: - Total Duration

    func testTotalDuration() {
        let runner = BatchScriptRunner()
        XCTAssertEqual(runner.totalDuration, 0)

        let start = Date()
        runner.startTime = start
        runner.endTime = start.addingTimeInterval(5.0)
        XCTAssertEqual(runner.totalDuration, 5.0, accuracy: 0.01)
    }

    // MARK: - Helpers

    private func makeScripts(count: Int) -> [ScriptReference] {
        (0..<count).map { i in
            ScriptReference(
                name: "script_\(i)",
                url: URL(fileURLWithPath: "/tmp/script_\(i).py"),
                lastOpened: Date()
            )
        }
    }
}
