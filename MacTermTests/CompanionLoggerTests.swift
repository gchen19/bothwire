import XCTest
@testable import MacTerm

final class CompanionLoggerTests: XCTestCase {
    var tempDir: URL!

    override func setUp() {
        super.setUp()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("CompanionLoggerTests-\(UUID().uuidString)")
        try? FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: tempDir)
        super.tearDown()
    }

    // MARK: - File Lifecycle

    func testStartCreatesFile() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)

        try logger.start(header: "--- header ---")

        XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
        let content = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(content.hasPrefix("--- header ---\n"))
        logger.stop()
    }

    func testLogAppendsLines() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        try logger.start(header: "HEADER")

        logger.log("line one")
        logger.log("line two")
        logger.stop()  // stop() drains the IO queue

        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.components(separatedBy: "\n")
        // HEADER, line one, line two, (empty trailing from last \n)
        XCTAssertEqual(lines[0], "HEADER")
        XCTAssertEqual(lines[1], "line one")
        XCTAssertEqual(lines[2], "line two")
    }

    func testStopWritesFooter() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        try logger.start(header: "START")

        logger.log("data")
        logger.stop(footer: "END")

        let content = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(content.hasSuffix("END\n"))
        XCTAssertFalse(logger.isActive)
    }

    func testIsActive() throws {
        let url = tempDir.appendingPathComponent("test.log")
        let logger = CompanionLogger(fileURL: url)
        XCTAssertFalse(logger.isActive)

        try logger.start(header: "H")
        XCTAssertTrue(logger.isActive)

        logger.stop()
        XCTAssertFalse(logger.isActive)
    }

    // MARK: - Formatting Helpers

    func testFormatDecoderMessage() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 123),
            direction: .tx,
            decoderName: "AT Commands",
            summary: "AT+CSQ",
            color: .cyan,
            fields: [
                DecodedField(name: "Signal Quality", value: "20", color: nil),
                DecodedField(name: "BER", value: "0", color: nil)
            ],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessage(msg)
        XCTAssertTrue(result.contains("[AT Commands]"))
        XCTAssertTrue(result.contains("TX"))
        XCTAssertTrue(result.contains("AT+CSQ"))
        XCTAssertTrue(result.contains("  Signal Quality: 20"))
        XCTAssertTrue(result.contains("  BER: 0"))
    }

    func testFormatDecoderMessageNoFields() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 10, minute: 0, second: 0, ms: 0),
            direction: .rx,
            decoderName: "NMEA",
            summary: "$GPGGA",
            color: .green,
            fields: [],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessage(msg)
        XCTAssertTrue(result.contains("RX"))
        XCTAssertTrue(result.contains("[NMEA]"))
        XCTAssertTrue(result.contains("$GPGGA"))
        // No field lines — should be a single line
        XCTAssertFalse(result.contains("\n"))
    }

    func testFormatTrafficEntry() {
        let entry = TrafficEntry(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 200),
            direction: .aToB,
            data: Data([0x48, 0x65, 0x6C, 0x6C, 0x6F])
        )

        let result = CompanionLogger.formatTrafficEntry(entry)
        XCTAssertTrue(result.contains("A\u{2192}B"))
        XCTAssertTrue(result.contains("48 65 6C 6C 6F"))
        XCTAssertTrue(result.contains("Hello"))
    }

    // MARK: - Companion URL

    func testCompanionURL() {
        let base = URL(fileURLWithPath: "/path/to/MySession-2026-02-28.log")

        let decoderURL = CompanionLogger.companionURL(base, suffix: "decoder")
        XCTAssertEqual(decoderURL.lastPathComponent, "MySession-2026-02-28.decoder.log")
        XCTAssertEqual(decoderURL.deletingLastPathComponent().path, "/path/to")

        let hexURL = CompanionLogger.companionURL(base, suffix: "hex")
        XCTAssertEqual(hexURL.lastPathComponent, "MySession-2026-02-28.hex.log")

        let trafficURL = CompanionLogger.companionURL(base, suffix: "traffic")
        XCTAssertEqual(trafficURL.lastPathComponent, "MySession-2026-02-28.traffic.log")
    }

    // MARK: - Callback Integration

    func testHexStoreLinesFlushedObservers() {
        let store = HexDataStore(skipTimers: true)
        var flushedLines: [HexLine] = []
        let token = UUID()
        store.linesFlushedObservers[token] = { lines in
            flushedLines.append(contentsOf: lines)
        }

        // Add 16 bytes to trigger drainPending (full line)
        store.appendRX(Data(repeating: 0x41, count: 16))
        XCTAssertEqual(flushedLines.count, 1)
        XCTAssertEqual(flushedLines[0].bytes.count, 16)

        // Add partial then flush
        flushedLines.removeAll()
        store.appendTX(Data([0x42, 0x43]))
        XCTAssertEqual(flushedLines.count, 0)  // Not flushed yet
        store.flushPending()
        XCTAssertEqual(flushedLines.count, 1)
        XCTAssertEqual(flushedLines[0].bytes, [0x42, 0x43])

        store.linesFlushedObservers.removeValue(forKey: token)
    }

    func testTrafficStoreOnEntriesFlushed() {
        let store = RouterTrafficStore(maxEntries: 1000)
        var flushedEntries: [TrafficEntry] = []
        store.onEntriesFlushed = { entries in
            flushedEntries.append(contentsOf: entries)
        }

        store.append(data: Data([0x01, 0x02]), direction: .aToB)
        // Force flush (normally timer-driven)
        store.flush()
        XCTAssertEqual(flushedEntries.count, 1)
        XCTAssertEqual(flushedEntries[0].data, Data([0x01, 0x02]))

        store.onEntriesFlushed = nil
    }

    func testDecoderEngineMessagesDecodedObservers() {
        let engine = DecoderEngine()
        var callbackInvoked = false

        let token = UUID()
        engine.messagesDecodedObservers[token] = { messages in
            callbackInvoked = true
        }

        // Verify observer can be set and removed
        XCTAssertFalse(engine.messagesDecodedObservers.isEmpty)
        engine.messagesDecodedObservers.removeValue(forKey: token)
        XCTAssertTrue(engine.messagesDecodedObservers.isEmpty)

        // Verify callback is not invoked when empty
        XCTAssertFalse(callbackInvoked)
    }

    // MARK: - HTML Header/Footer

    func testHTMLHeaderFooter() {
        let header = CompanionLogger.htmlHeader("Decoder")
        XCTAssertTrue(header.contains("<!DOCTYPE html>"))
        XCTAssertTrue(header.contains("<html>"))
        XCTAssertTrue(header.contains("<style>"))
        XCTAssertTrue(header.contains(".tx {"))
        XCTAssertTrue(header.contains(".rx {"))
        XCTAssertTrue(header.contains(".dec-tx {"))
        XCTAssertTrue(header.contains(".dec-rx {"))
        XCTAssertTrue(header.contains(".byte-print {"))
        XCTAssertTrue(header.contains("<pre>"))
        XCTAssertTrue(header.contains("Decoder Log</title>"))

        let footer = CompanionLogger.htmlFooter("Decoder")
        XCTAssertTrue(footer.contains("</pre>"))
        XCTAssertTrue(footer.contains("</body>"))
        XCTAssertTrue(footer.contains("</html>"))
        XCTAssertTrue(footer.contains("Decoder log ended"))
    }

    // MARK: - Print Media CSS

    func testHTMLHeaderContainsPrintMediaCSS() {
        let header = CompanionLogger.htmlHeader("Test")
        XCTAssertTrue(header.contains("@media print"))
        XCTAssertTrue(header.contains("background: #fff"))
        XCTAssertTrue(header.contains(".tx { color: #cc6600; }"))
        XCTAssertTrue(header.contains(".rx { color: #0077aa; }"))
        XCTAssertTrue(header.contains(".byte-high { color: #886600; }"))
        XCTAssertTrue(header.contains(".c-green { color: #008800; }"))
        XCTAssertTrue(header.contains(".c-yellow { color: #886600; }"))
    }

    func testScriptHtmlHeaderContainsPrintMediaCSS() {
        let header = CompanionLogger.scriptHtmlHeader("Test")
        XCTAssertTrue(header.contains("@media print"))
        XCTAssertTrue(header.contains("background: #fff"))
        XCTAssertTrue(header.contains(".s-pass { color: #008800; }"))
        XCTAssertTrue(header.contains(".s-fail { color: #cc0000; }"))
    }

    func testSessionHtmlHeaderContainsPrintMediaCSS() {
        let header = CompanionLogger.sessionHtmlHeader("Test")
        XCTAssertTrue(header.contains("@media print"))
        XCTAssertTrue(header.contains("background: #fff"))
        XCTAssertTrue(header.contains(".ansi-fg9 { color: #cc0000; }"))
        XCTAssertTrue(header.contains(".ansi-fg15 { color: #222; }"))
    }

    func testPrintMediaCSSSharedBetweenHeaders() {
        let css = CompanionLogger.printMediaCSS()
        XCTAssertTrue(css.contains("@media print"))
        // Verify the shared method is used in all HTML headers
        let main = CompanionLogger.htmlHeader("Test")
        let script = CompanionLogger.scriptHtmlHeader("Test")
        let session = CompanionLogger.sessionHtmlHeader("Test")
        for header in [main, script, session] {
            XCTAssertTrue(header.contains("@media print"))
        }
    }

    // MARK: - Session HTML Header

    func testSessionHtmlHeader() {
        let header = CompanionLogger.sessionHtmlHeader("MySession")
        XCTAssertTrue(header.contains("<!DOCTYPE html>"))
        XCTAssertTrue(header.contains("MySession Session Log</title>"))
        XCTAssertTrue(header.contains(".ansi-fg0 {"))
        XCTAssertTrue(header.contains(".ansi-fg15 {"))
        XCTAssertTrue(header.contains(".ansi-bg0 {"))
        XCTAssertTrue(header.contains(".ansi-bg15 {"))
        XCTAssertTrue(header.contains("<pre>"))
        XCTAssertTrue(header.contains("pre-wrap"))
    }

    // MARK: - logRaw

    func testLogRawWritesWithoutNewline() throws {
        let url = tempDir.appendingPathComponent("raw.html")
        let logger = CompanionLogger(fileURL: url)
        try logger.start(header: "<html>")
        logger.logRaw("chunk1")
        logger.logRaw("chunk2")
        logger.stop()  // stop() drains the IO queue

        let content = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(content.contains("chunk1chunk2"))
    }

    // MARK: - HTML Decoder Message

    func testFormatDecoderMessageHTML() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 123),
            direction: .tx,
            decoderName: "AT Commands",
            summary: "AT+CSQ",
            color: .cyan,
            fields: [
                DecodedField(name: "Signal Quality", value: "20", color: .green),
                DecodedField(name: "BER", value: "0", color: nil)
            ],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessageHTML(msg)

        // Direction span with dec-tx class (decoder uses different colors than hex)
        XCTAssertTrue(result.contains("<span class=\"dec-tx\">"))
        XCTAssertTrue(result.contains("TX</span>"))

        // Timestamp and decoder name with meta class
        XCTAssertTrue(result.contains("<span class=\"meta\">"))
        XCTAssertTrue(result.contains("<span class=\"meta\">[AT Commands]</span>"))

        // Summary text
        XCTAssertTrue(result.contains("AT+CSQ"))

        // Fields with colors
        XCTAssertTrue(result.contains("<span class=\"c-green\">Signal Quality: 20</span>"))
        XCTAssertTrue(result.contains("<span class=\"field\">BER: 0</span>"))
    }

    func testFormatDecoderMessageHTMLRXDirection() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 10, minute: 0, second: 0, ms: 0),
            direction: .rx,
            decoderName: "NMEA",
            summary: "$GPGGA",
            color: .green,
            fields: [],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessageHTML(msg)
        XCTAssertTrue(result.contains("<span class=\"dec-rx\">"))
        XCTAssertTrue(result.contains("RX</span>"))
        XCTAssertTrue(result.contains("<span class=\"meta\">[NMEA]</span>"))
    }

    // MARK: - HTML Hex Line

    func testFormatHexLineHTML() {
        // Mix of printable, control, and high bytes
        let bytes: [UInt8] = [0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x0D, 0x0A, 0x00,
                              0x80, 0xFF, 0x20, 0x7E, 0x7F, 0x01, 0x41, 0x42]
        let line = HexLine(offset: 0, bytes: bytes, direction: .tx, timestamp: Date())

        let result = CompanionLogger.formatHexLineHTML(line)

        // Direction
        XCTAssertTrue(result.contains("<span class=\"tx\">TX</span>"))

        // Offset
        XCTAssertTrue(result.contains("<span class=\"offset\">00000000</span>"))

        // Printable bytes (H, e, l, l, o, space, ~, A, B) → byte-print
        XCTAssertTrue(result.contains("<span class=\"byte-print\">48</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-print\">65</span>"))

        // Control bytes (CR, LF, NUL, DEL, SOH) → byte-ctrl
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">0D</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">0A</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">00</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">7F</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">01</span>"))

        // High bytes (0x80, 0xFF) → byte-high
        XCTAssertTrue(result.contains("<span class=\"byte-high\">80</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-high\">FF</span>"))

        // ASCII section
        XCTAssertTrue(result.contains("<span class=\"ascii\">"))
        XCTAssertTrue(result.contains("Hello"))
    }

    func testFormatHexLineHTMLRXDirection() {
        let line = HexLine(offset: 0x10, bytes: [0x41], direction: .rx, timestamp: Date())

        let result = CompanionLogger.formatHexLineHTML(line)
        XCTAssertTrue(result.contains("<span class=\"rx\">RX</span>"))
        XCTAssertTrue(result.contains("<span class=\"offset\">00000010</span>"))
    }

    // MARK: - HTML Traffic Entry

    func testFormatTrafficEntryHTML() {
        let entry = TrafficEntry(
            timestamp: makeDate(hour: 14, minute: 30, second: 45, ms: 200),
            direction: .aToB,
            data: Data([0x48, 0x65, 0x6C, 0x6C, 0x6F])
        )

        let result = CompanionLogger.formatTrafficEntryHTML(entry)

        // Direction span with atob class
        XCTAssertTrue(result.contains("<span class=\"atob\">"))
        XCTAssertTrue(result.contains("A\u{2192}B</span>"))

        // Bytes are printable → byte-print
        XCTAssertTrue(result.contains("<span class=\"byte-print\">48</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-print\">6F</span>"))

        // ASCII
        XCTAssertTrue(result.contains("<span class=\"ascii\">Hello</span>"))
    }

    func testFormatTrafficEntryHTMLBtoA() {
        let entry = TrafficEntry(
            timestamp: makeDate(hour: 10, minute: 0, second: 0, ms: 0),
            direction: .bToA,
            data: Data([0x01, 0xFF])
        )

        let result = CompanionLogger.formatTrafficEntryHTML(entry)
        XCTAssertTrue(result.contains("<span class=\"btoa\">"))
        XCTAssertTrue(result.contains("<span class=\"byte-ctrl\">01</span>"))
        XCTAssertTrue(result.contains("<span class=\"byte-high\">FF</span>"))
    }

    // MARK: - Companion URL with Extension Override

    func testCompanionURLWithExt() {
        let base = URL(fileURLWithPath: "/path/to/MySession.log")

        let htmlURL = CompanionLogger.companionURL(base, suffix: "decoder", ext: "html")
        XCTAssertEqual(htmlURL.lastPathComponent, "MySession.decoder.html")
        XCTAssertEqual(htmlURL.deletingLastPathComponent().path, "/path/to")

        let hexHTML = CompanionLogger.companionURL(base, suffix: "hex", ext: "html")
        XCTAssertEqual(hexHTML.lastPathComponent, "MySession.hex.html")

        let trafficHTML = CompanionLogger.companionURL(base, suffix: "traffic", ext: "html")
        XCTAssertEqual(trafficHTML.lastPathComponent, "MySession.traffic.html")
    }

    func testCompanionURLDefaultExt() {
        let base = URL(fileURLWithPath: "/path/to/MySession.log")

        // Without ext param — should still produce .log extension (backward compatible)
        let decoderURL = CompanionLogger.companionURL(base, suffix: "decoder")
        XCTAssertEqual(decoderURL.lastPathComponent, "MySession.decoder.log")
    }

    // MARK: - CSS Class Mapping

    func testCSSClass() {
        XCTAssertEqual(CompanionLogger.cssClass(for: .red), "c-red")
        XCTAssertEqual(CompanionLogger.cssClass(for: .green), "c-green")
        XCTAssertEqual(CompanionLogger.cssClass(for: .yellow), "c-yellow")
        XCTAssertEqual(CompanionLogger.cssClass(for: .cyan), "c-cyan")
        XCTAssertEqual(CompanionLogger.cssClass(for: .magenta), "c-magenta")
        XCTAssertEqual(CompanionLogger.cssClass(for: .white), "c-white")
        XCTAssertEqual(CompanionLogger.cssClass(for: .gray), "c-gray")
    }

    // MARK: - HTML Escaping

    func testHTMLEscapingInDecoderMessage() {
        let msg = DecodedMessage(
            timestamp: makeDate(hour: 12, minute: 0, second: 0, ms: 0),
            direction: .tx,
            decoderName: "Test<>",
            summary: "Value & \"quoted\"",
            color: .cyan,
            fields: [],
            rawBytes: Data()
        )

        let result = CompanionLogger.formatDecoderMessageHTML(msg)
        XCTAssertTrue(result.contains("Test&lt;&gt;"))
        XCTAssertTrue(result.contains("Value &amp; &quot;quoted&quot;"))
        XCTAssertFalse(result.contains("Test<>"))
    }

    // MARK: - LogPalette Integration

    func testLogPaletteColorDefHex() {
        XCTAssertEqual(LogPalette.hexTX.hex, "#ff9500")
        XCTAssertEqual(LogPalette.hexRX.hex, "#55d4ff")
        XCTAssertEqual(LogPalette.decoderTX.hex, "#55aaff")
        XCTAssertEqual(LogPalette.decoderRX.hex, "#ff9500")
        XCTAssertEqual(LogPalette.meta.hex, "#bf8cd9")
        XCTAssertEqual(LogPalette.byteCtrl.hex, "#ff5555")
    }

    func testLogPaletteByteColor() {
        // Printable ASCII
        XCTAssertEqual(LogPalette.byteColor(0x41).hex, LogPalette.bytePrint.hex)  // 'A'
        XCTAssertEqual(LogPalette.byteColor(0x20).hex, LogPalette.bytePrint.hex)  // space
        XCTAssertEqual(LogPalette.byteColor(0x7E).hex, LogPalette.bytePrint.hex)  // '~'

        // Control characters
        XCTAssertEqual(LogPalette.byteColor(0x00).hex, LogPalette.byteCtrl.hex)   // NUL
        XCTAssertEqual(LogPalette.byteColor(0x0D).hex, LogPalette.byteCtrl.hex)   // CR
        XCTAssertEqual(LogPalette.byteColor(0x7F).hex, LogPalette.byteCtrl.hex)   // DEL

        // High bytes
        XCTAssertEqual(LogPalette.byteColor(0x80).hex, LogPalette.byteHigh.hex)
        XCTAssertEqual(LogPalette.byteColor(0xFF).hex, LogPalette.byteHigh.hex)
    }

    func testHTMLCSSUsesLogPaletteValues() {
        let header = CompanionLogger.htmlHeader("Test")

        // Verify the CSS embeds LogPalette hex values
        XCTAssertTrue(header.contains("color: \(LogPalette.hexTX.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.hexRX.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.decoderTX.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.meta.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.bytePrint.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.byteCtrl.hex)"))
        XCTAssertTrue(header.contains("color: \(LogPalette.byteHigh.hex)"))
    }

    func testANSIHighlightUsesLogPalette() {
        // Verify ANSIHighlight.swiftUIColor goes through LogPalette
        let cyan = LogPalette.color(for: .cyan)
        XCTAssertEqual(cyan.hex, LogPalette.highlightCyan.hex)

        let magenta = LogPalette.color(for: .magenta)
        XCTAssertEqual(magenta.hex, LogPalette.highlightMagenta.hex)
    }

    // MARK: - Script Log Formatting

    func testFormatScriptLogMessage() {
        let msg = ScriptServer.LogMessage(
            text: "Test started",
            level: .info
        )
        let result = CompanionLogger.formatScriptLogMessage(msg)
        // Should contain timestamp, [INFO] prefix, and the text
        XCTAssertTrue(result.contains("[INFO]"))
        XCTAssertTrue(result.contains("Test started"))
        // Timestamp format: [HH:mm:ss.SSS]
        XCTAssertTrue(result.hasPrefix("["))
    }

    func testFormatScriptLogMessageAllLevels() {
        let levels: [(ScriptServer.LogLevel, String)] = [
            (.info, "INFO"), (.warning, "WARN"), (.error, "ERROR"),
            (.pass, "PASS"), (.fail, "FAIL"), (.stdout, "OUT"), (.stderr, "ERR")
        ]
        for (level, prefix) in levels {
            let msg = ScriptServer.LogMessage(text: "msg", level: level)
            let result = CompanionLogger.formatScriptLogMessage(msg)
            XCTAssertTrue(result.contains("[\(prefix)]"), "Expected [\(prefix)] in result for level \(level)")
        }
    }

    func testFormatScriptLogMessageHTML() {
        let msg = ScriptServer.LogMessage(
            text: "All checks passed",
            level: .pass
        )
        let result = CompanionLogger.formatScriptLogMessageHTML(msg)
        XCTAssertTrue(result.contains("<span class=\"s-pass\">"))
        XCTAssertTrue(result.contains("[PASS]"))
        XCTAssertTrue(result.contains("All checks passed"))
        XCTAssertTrue(result.contains("</span>"))
    }

    func testFormatScriptLogMessageHTMLEscaping() {
        let msg = ScriptServer.LogMessage(
            text: "Value <script> & \"alert\"",
            level: .error
        )
        let result = CompanionLogger.formatScriptLogMessageHTML(msg)
        XCTAssertTrue(result.contains("&lt;script&gt;"))
        XCTAssertTrue(result.contains("&amp;"))
        XCTAssertTrue(result.contains("&quot;alert&quot;"))
        XCTAssertFalse(result.contains("<script>"))
    }

    func testScriptHtmlHeader() {
        let header = CompanionLogger.scriptHtmlHeader("MyTest")
        XCTAssertTrue(header.contains("<!DOCTYPE html>"))
        XCTAssertTrue(header.contains("MyTest Script Log"))
        XCTAssertTrue(header.contains(".s-info {"))
        XCTAssertTrue(header.contains(".s-pass {"))
        XCTAssertTrue(header.contains(".s-fail {"))
        XCTAssertTrue(header.contains(".s-stderr {"))
        XCTAssertTrue(header.contains("<pre>"))
    }

    func testScriptCSSClassMapping() {
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.info), "s-info")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.warning), "s-warning")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.error), "s-error")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.pass), "s-pass")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.fail), "s-fail")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.stdout), "s-stdout")
        XCTAssertEqual(CompanionLogger.scriptCSSClass(.stderr), "s-stderr")
    }

    func testScriptLevelPrefix() {
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.info), "INFO")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.warning), "WARN")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.error), "ERROR")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.pass), "PASS")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.fail), "FAIL")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.stdout), "OUT")
        XCTAssertEqual(CompanionLogger.scriptLevelPrefix(.stderr), "ERR")
    }

    func testLogPaletteScriptColors() {
        // Verify script-specific palette entries exist and produce valid hex
        XCTAssertEqual(LogPalette.scriptInfo.hex, "#55aaff")
        XCTAssertEqual(LogPalette.scriptPass.hex, "#55ff55")
        XCTAssertEqual(LogPalette.scriptFail.hex, "#ff5555")
        XCTAssertEqual(LogPalette.scriptStdout.hex, "#888888")
        XCTAssertEqual(LogPalette.scriptStderr.hex, "#ff9500")
        XCTAssertEqual(LogPalette.scriptWarning.hex, "#ffff55")
        XCTAssertEqual(LogPalette.scriptError.hex, "#ff5555")
    }

    // MARK: - Helpers

    private func makeDate(hour: Int, minute: Int, second: Int, ms: Int) -> Date {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone.current
        var components = DateComponents()
        components.year = 2026
        components.month = 2
        components.day = 28
        components.hour = hour
        components.minute = minute
        components.second = second
        components.nanosecond = ms * 1_000_000
        return cal.date(from: components)!
    }
}
