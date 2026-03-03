import XCTest
@testable import MacTerm

final class ANSIHTMLConverterTests: XCTestCase {

    // MARK: - Plain Text

    func testPlainTextPassesThrough() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("Hello, World!".utf8))
        XCTAssertEqual(result, "Hello, World!")
    }

    func testNewlinesPreserved() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("line1\nline2\n".utf8))
        XCTAssertEqual(result, "line1\nline2\n")
    }

    func testTabsPreserved() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("col1\tcol2".utf8))
        XCTAssertEqual(result, "col1\tcol2")
    }

    func testCRStripped() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("hello\r\nworld".utf8))
        XCTAssertEqual(result, "hello\nworld")
    }

    // MARK: - HTML Escaping

    func testHTMLSpecialCharsEscaped() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("<tag> & \"quote\"".utf8))
        XCTAssertEqual(result, "&lt;tag&gt; &amp; &quot;quote&quot;")
    }

    // MARK: - Control Character Stripping

    func testControlCharsStripped() {
        let converter = ANSIHTMLConverter()
        // NUL, BEL, BS, DEL mixed with printable
        let data = Data([0x00, 0x41, 0x07, 0x42, 0x08, 0x43, 0x7F, 0x44])
        let result = converter.convert(data)
        XCTAssertEqual(result, "ABCD")
    }

    // MARK: - SGR Color Codes

    func testStandardForegroundColor() {
        let converter = ANSIHTMLConverter()
        // ESC[31m = red foreground
        let data = Data("\u{1B}[31mRed text\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg1\">"))
        XCTAssertTrue(result.contains("Red text"))
        XCTAssertTrue(result.contains("</span>"))
    }

    func testBrightForegroundColor() {
        let converter = ANSIHTMLConverter()
        // ESC[91m = bright red foreground
        let data = Data("\u{1B}[91mBright Red\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg9\">"))
        XCTAssertTrue(result.contains("Bright Red"))
    }

    func testStandardBackgroundColor() {
        let converter = ANSIHTMLConverter()
        // ESC[42m = green background
        let data = Data("\u{1B}[42mGreen BG\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-bg2\">"))
        XCTAssertTrue(result.contains("Green BG"))
    }

    func testBrightBackgroundColor() {
        let converter = ANSIHTMLConverter()
        // ESC[104m = bright blue background
        let data = Data("\u{1B}[104mBright Blue BG\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-bg12\">"))
    }

    // MARK: - Bold/Italic/Underline

    func testBold() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[1mBold\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("font-weight:bold"))
        XCTAssertTrue(result.contains("Bold"))
    }

    func testItalic() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[3mItalic\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("font-style:italic"))
        XCTAssertTrue(result.contains("Italic"))
    }

    func testUnderline() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[4mUnderlined\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("text-decoration:underline"))
    }

    func testDim() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[2mDim\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("opacity:0.5"))
    }

    // MARK: - Combined Attributes

    func testBoldWithColor() {
        let converter = ANSIHTMLConverter()
        // ESC[1;33m = bold + yellow
        let data = Data("\u{1B}[1;33mBoldYellow\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("ansi-fg3"))
        XCTAssertTrue(result.contains("font-weight:bold"))
        XCTAssertTrue(result.contains("BoldYellow"))
    }

    // MARK: - Reset

    func testResetClosesSpan() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[31mRed\u{1B}[0mNormal".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg1\">Red</span>"))
        XCTAssertTrue(result.contains("Normal"))
    }

    func testEmptySGRIsReset() {
        let converter = ANSIHTMLConverter()
        // ESC[m is equivalent to ESC[0m
        let data = Data("\u{1B}[32mGreen\u{1B}[mDefault".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg2\">Green</span>"))
        XCTAssertTrue(result.contains("Default"))
    }

    // MARK: - Default Foreground/Background

    func testDefaultForeground() {
        let converter = ANSIHTMLConverter()
        // Set color then reset to default
        let data = Data("\u{1B}[31mRed\u{1B}[39mDefault".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg1\">Red</span>"))
        XCTAssertTrue(result.contains("Default"))
    }

    func testDefaultBackground() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[41mRedBG\u{1B}[49mDefault".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-bg1\">RedBG</span>"))
        XCTAssertTrue(result.contains("Default"))
    }

    // MARK: - 256-Color Mode

    func testForeground256ColorStandard() {
        let converter = ANSIHTMLConverter()
        // ESC[38;5;9m = bright red from 256-color palette (maps to class)
        let data = Data("\u{1B}[38;5;9mBrightRed\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("ansi-fg9"))
        XCTAssertTrue(result.contains("BrightRed"))
    }

    func testForeground256ColorExtended() {
        let converter = ANSIHTMLConverter()
        // ESC[38;5;196m = a red from the 216-color cube
        let data = Data("\u{1B}[38;5;196mExtended\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("style=\"color:"))
        XCTAssertTrue(result.contains("Extended"))
    }

    func testBackground256Color() {
        let converter = ANSIHTMLConverter()
        // ESC[48;5;21m = blue from 256-color cube
        let data = Data("\u{1B}[48;5;21mBlueBG\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("style=\"background:"))
        XCTAssertTrue(result.contains("BlueBG"))
    }

    // MARK: - True Color (RGB)

    func testForegroundTrueColor() {
        let converter = ANSIHTMLConverter()
        // ESC[38;2;255;128;0m = orange RGB
        let data = Data("\u{1B}[38;2;255;128;0mOrange\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("color: #ff8000"))
        XCTAssertTrue(result.contains("Orange"))
    }

    func testBackgroundTrueColor() {
        let converter = ANSIHTMLConverter()
        // ESC[48;2;0;128;255m = blue RGB background
        let data = Data("\u{1B}[48;2;0;128;255mBlueBG\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("background: #0080ff"))
    }

    // MARK: - Non-SGR Sequences Stripped

    func testCursorMovementStripped() {
        let converter = ANSIHTMLConverter()
        // ESC[2J = clear screen, ESC[H = cursor home
        let data = Data("\u{1B}[2J\u{1B}[HHello".utf8)
        let result = converter.convert(data)
        XCTAssertEqual(result, "Hello")
    }

    func testCursorUpDownStripped() {
        let converter = ANSIHTMLConverter()
        // ESC[5A = cursor up 5, ESC[3B = cursor down 3
        let data = Data("Before\u{1B}[5AAfter".utf8)
        let result = converter.convert(data)
        XCTAssertEqual(result, "BeforeAfter")
    }

    // MARK: - OSC Sequences Stripped

    func testOSCTitleStripped() {
        let converter = ANSIHTMLConverter()
        // ESC]0;My Title BEL = set window title
        let data = Data("\u{1B}]0;My Title\u{07}Visible".utf8)
        let result = converter.convert(data)
        XCTAssertEqual(result, "Visible")
    }

    // MARK: - Incremental Conversion

    func testIncrementalConversionMaintainsState() {
        let converter = ANSIHTMLConverter()

        // First chunk: set red color
        let result1 = converter.convert(Data("\u{1B}[31mRed".utf8))
        XCTAssertTrue(result1.contains("ansi-fg1"))
        XCTAssertTrue(result1.contains("Red"))

        // Second chunk: text continues in red (span already open)
        let result2 = converter.convert(Data("Still Red".utf8))
        // No new span tag needed — span is already open
        XCTAssertTrue(result2.contains("Still Red"))
        XCTAssertFalse(result2.contains("<span"))

        // Third chunk: reset
        let result3 = converter.convert(Data("\u{1B}[0mNormal".utf8))
        XCTAssertTrue(result3.contains("</span>"))
        XCTAssertTrue(result3.contains("Normal"))
    }

    func testIncompleteEscapeBufferedAcrossCalls() {
        let converter = ANSIHTMLConverter()

        // Send ESC alone
        let result1 = converter.convert(Data([0x1B]))
        XCTAssertEqual(result1, "")

        // Complete the sequence: [31m
        let result2 = converter.convert(Data("[31mRed".utf8))
        XCTAssertTrue(result2.contains("ansi-fg1"))
        XCTAssertTrue(result2.contains("Red"))
    }

    func testIncompleteCSIBufferedAcrossCalls() {
        let converter = ANSIHTMLConverter()

        // Send ESC[3
        let result1 = converter.convert(Data("\u{1B}[3".utf8))
        XCTAssertEqual(result1, "")

        // Complete: 1m (making it ESC[31m = red)
        let result2 = converter.convert(Data("1mRed".utf8))
        XCTAssertTrue(result2.contains("ansi-fg1"))
        XCTAssertTrue(result2.contains("Red"))
    }

    // MARK: - Flush

    func testFlushClosesOpenSpan() {
        let converter = ANSIHTMLConverter()
        let result = converter.convert(Data("\u{1B}[31mOpen".utf8))
        XCTAssertTrue(result.contains("<span"))
        XCTAssertTrue(result.contains("Open"))

        let flushed = converter.flush()
        XCTAssertEqual(flushed, "</span>")
    }

    func testFlushWithNoOpenSpan() {
        let converter = ANSIHTMLConverter()
        let _ = converter.convert(Data("Plain text".utf8))
        let flushed = converter.flush()
        XCTAssertEqual(flushed, "")
    }

    // MARK: - 256-Color Palette

    func testPalette256HasCorrectSize() {
        XCTAssertEqual(ANSIHTMLConverter.palette256.count, 256)
    }

    func testPalette256StandardColors() {
        // Color 0 = black
        XCTAssertEqual(ANSIHTMLConverter.palette256[0], "#000000")
        // Color 1 = red
        XCTAssertEqual(ANSIHTMLConverter.palette256[1], "#aa0000")
        // Color 7 = white/light gray
        XCTAssertEqual(ANSIHTMLConverter.palette256[7], "#aaaaaa")
        // Color 15 = bright white
        XCTAssertEqual(ANSIHTMLConverter.palette256[15], "#ffffff")
    }

    func testPalette256GrayscaleRamp() {
        // Color 232 = darkest grayscale (8, 8, 8)
        XCTAssertEqual(ANSIHTMLConverter.palette256[232], "#080808")
        // Color 255 = lightest grayscale (238, 238, 238)
        XCTAssertEqual(ANSIHTMLConverter.palette256[255], "#eeeeee")
    }

    // MARK: - Attribute Reset Variants

    func testResetBoldOnly() {
        let converter = ANSIHTMLConverter()
        // ESC[1m bold, ESC[22m reset bold
        let data = Data("\u{1B}[1mBold\u{1B}[22mNormal".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("font-weight:bold"))
        XCTAssertTrue(result.contains("Bold"))
    }

    func testResetItalicOnly() {
        let converter = ANSIHTMLConverter()
        // ESC[3m italic, ESC[23m reset italic
        let data = Data("\u{1B}[3mItalic\u{1B}[23mNormal".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("font-style:italic"))
    }

    func testResetUnderlineOnly() {
        let converter = ANSIHTMLConverter()
        // ESC[4m underline, ESC[24m reset underline
        let data = Data("\u{1B}[4mUnder\u{1B}[24mNormal".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("text-decoration:underline"))
    }

    // MARK: - Multiple Color Changes

    func testColorChangeClosesAndReopensSpan() {
        let converter = ANSIHTMLConverter()
        let data = Data("\u{1B}[31mRed\u{1B}[32mGreen\u{1B}[0m".utf8)
        let result = converter.convert(data) + converter.flush()
        XCTAssertTrue(result.contains("<span class=\"ansi-fg1\">Red</span>"))
        XCTAssertTrue(result.contains("<span class=\"ansi-fg2\">Green</span>"))
    }
}
