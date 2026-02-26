import XCTest
@testable import MacTerm

final class TerminalAppearanceTests: XCTestCase {

    // MARK: - LineEnding bytes

    func testLineEndingCRBytes() {
        XCTAssertEqual(TerminalAppearance.LineEnding.cr.bytes, [0x0D])
    }

    func testLineEndingLFBytes() {
        XCTAssertEqual(TerminalAppearance.LineEnding.lf.bytes, [0x0A])
    }

    func testLineEndingCRLFBytes() {
        XCTAssertEqual(TerminalAppearance.LineEnding.crlf.bytes, [0x0D, 0x0A])
    }

    // MARK: - Themes

    func testThemeCount() {
        XCTAssertEqual(TerminalAppearance.themes.count, 5)
    }

    func testThemesHaveDistinctIds() {
        let ids = TerminalAppearance.themes.map(\.id)
        XCTAssertEqual(Set(ids).count, ids.count, "All theme IDs should be unique")
    }

    func testThemesHaveNonEmptyNames() {
        for theme in TerminalAppearance.themes {
            XCTAssertFalse(theme.id.isEmpty, "Theme ID should not be empty")
            XCTAssertFalse(theme.name.isEmpty, "Theme name should not be empty")
        }
    }

    func testThemeNames() {
        let names = TerminalAppearance.themes.map(\.name)
        XCTAssertTrue(names.contains("Dark"))
        XCTAssertTrue(names.contains("Light"))
        XCTAssertTrue(names.contains("Solarized Dark"))
        XCTAssertTrue(names.contains("Monokai"))
        XCTAssertTrue(names.contains("Nord"))
    }

    // MARK: - applyTheme

    func testApplyThemeSetsAllColors() {
        let defaults = UserDefaults(suiteName: "TerminalAppearanceTests-\(UUID().uuidString)")!
        let appearance = TerminalAppearance(defaults: defaults)

        let theme = TerminalAppearance.themes[1] // Light theme
        appearance.applyTheme(theme)

        // After applying, the appearance colors should match the theme
        // We can't directly compare SwiftUI Colors, but we can verify they changed
        // by checking that the values were persisted to our test defaults
        XCTAssertNotNil(defaults.array(forKey: "term_backgroundColor"))
        XCTAssertNotNil(defaults.array(forKey: "term_defaultTextColor"))
        XCTAssertNotNil(defaults.array(forKey: "term_cursorColor"))
        XCTAssertNotNil(defaults.array(forKey: "term_selectionColor"))

        defaults.removePersistentDomain(forName: defaults.description)
    }

    func testDefaultValuesFromEmptyDefaults() {
        let suiteName = "TerminalAppearanceTests-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!

        let appearance = TerminalAppearance(defaults: defaults)

        // With empty defaults, should get default values
        XCTAssertEqual(appearance.fontSize, 14)
        XCTAssertEqual(appearance.fontName, "SF Mono")
        XCTAssertFalse(appearance.localEcho)
        XCTAssertEqual(appearance.scrollbackLines, 10000)
        XCTAssertEqual(appearance.serialLineEnding, .cr)

        defaults.removePersistentDomain(forName: suiteName)
    }

    func testApplyMultipleThemes() {
        let suiteName = "TerminalAppearanceTests-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        let appearance = TerminalAppearance(defaults: defaults)

        // Apply dark theme first
        appearance.applyTheme(TerminalAppearance.themes[0])
        let darkBG = defaults.array(forKey: "term_backgroundColor") as? [Double]

        // Apply light theme
        appearance.applyTheme(TerminalAppearance.themes[1])
        let lightBG = defaults.array(forKey: "term_backgroundColor") as? [Double]

        // Colors should be different
        XCTAssertNotNil(darkBG)
        XCTAssertNotNil(lightBG)
        XCTAssertNotEqual(darkBG, lightBG, "Different themes should produce different background colors")

        defaults.removePersistentDomain(forName: suiteName)
    }
}
