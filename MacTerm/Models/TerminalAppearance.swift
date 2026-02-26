import SwiftUI
import AppKit

/// Persisted terminal appearance settings.
///
/// Only controls the default background color, default foreground color (for text
/// not styled by ANSI sequences), cursor color, and font size. ANSI/VT100 color
/// escape sequences from the connected device are always respected on top of these
/// defaults — SwiftTerm handles that automatically.
class TerminalAppearance: ObservableObject {
    static let shared = TerminalAppearance()

    private let defaults: UserDefaults

    @Published var backgroundColor: Color {
        didSet { saveColor(backgroundColor, key: "backgroundColor") }
    }
    @Published var defaultTextColor: Color {
        didSet { saveColor(defaultTextColor, key: "defaultTextColor") }
    }
    @Published var cursorColor: Color {
        didSet { saveColor(cursorColor, key: "cursorColor") }
    }
    @Published var selectionColor: Color {
        didSet { saveColor(selectionColor, key: "selectionColor") }
    }
    @Published var fontSize: CGFloat {
        didSet { defaults.set(Double(fontSize), forKey: "termFontSize") }
    }
    @Published var fontName: String {
        didSet { defaults.set(fontName, forKey: "termFontName") }
    }
    @Published var localEcho: Bool {
        didSet { defaults.set(localEcho, forKey: "termLocalEcho") }
    }
    @Published var scrollbackLines: Int {
        didSet { defaults.set(scrollbackLines, forKey: "termScrollbackLines") }
    }
    @Published var serialLineEnding: LineEnding {
        didSet { defaults.set(serialLineEnding.rawValue, forKey: "termSerialLineEnding") }
    }

    enum LineEnding: String, CaseIterable, Identifiable {
        case cr = "CR"
        case lf = "LF"
        case crlf = "CR+LF"

        var id: String { rawValue }

        var bytes: [UInt8] {
            switch self {
            case .cr:   return [0x0D]
            case .lf:   return [0x0A]
            case .crlf: return [0x0D, 0x0A]
            }
        }
    }

    // Preset themes
    struct Theme: Identifiable {
        let id: String
        let name: String
        let background: Color
        let foreground: Color
        let cursor: Color
        let selection: Color
    }

    static let themes: [Theme] = [
        Theme(id: "dark", name: "Dark",
              background: Color(red: 0.12, green: 0.12, blue: 0.14),
              foreground: Color(red: 0.9, green: 0.9, blue: 0.9),
              cursor: Color(red: 0.4, green: 0.8, blue: 1.0),
              selection: Color(red: 0.3, green: 0.4, blue: 0.55)),
        Theme(id: "light", name: "Light",
              background: Color(white: 1.0),
              foreground: Color(red: 0.15, green: 0.15, blue: 0.15),
              cursor: Color(red: 0.0, green: 0.5, blue: 1.0),
              selection: Color(red: 0.7, green: 0.8, blue: 0.95)),
        Theme(id: "solarized-dark", name: "Solarized Dark",
              background: Color(red: 0.0, green: 0.17, blue: 0.21),
              foreground: Color(red: 0.51, green: 0.58, blue: 0.59),
              cursor: Color(red: 0.15, green: 0.63, blue: 0.60),
              selection: Color(red: 0.03, green: 0.26, blue: 0.31)),
        Theme(id: "monokai", name: "Monokai",
              background: Color(red: 0.16, green: 0.16, blue: 0.14),
              foreground: Color(red: 0.97, green: 0.97, blue: 0.95),
              cursor: Color(red: 0.97, green: 0.15, blue: 0.31),
              selection: Color(red: 0.29, green: 0.29, blue: 0.27)),
        Theme(id: "nord", name: "Nord",
              background: Color(red: 0.18, green: 0.20, blue: 0.25),
              foreground: Color(red: 0.85, green: 0.87, blue: 0.91),
              cursor: Color(red: 0.53, green: 0.75, blue: 0.82),
              selection: Color(red: 0.26, green: 0.30, blue: 0.37)),
    ]

    private init() {
        self.defaults = .standard
        self.backgroundColor = Self.loadColor(from: .standard, key: "backgroundColor")
            ?? Self.themes[0].background
        self.defaultTextColor = Self.loadColor(from: .standard, key: "defaultTextColor")
            ?? Self.themes[0].foreground
        self.cursorColor = Self.loadColor(from: .standard, key: "cursorColor")
            ?? Self.themes[0].cursor
        self.selectionColor = Self.loadColor(from: .standard, key: "selectionColor")
            ?? Self.themes[0].selection
        let savedSize = CGFloat(UserDefaults.standard.double(forKey: "termFontSize"))
        self.fontSize = savedSize >= 8 ? savedSize : 14
        self.fontName = UserDefaults.standard.string(forKey: "termFontName") ?? "SF Mono"
        self.localEcho = UserDefaults.standard.bool(forKey: "termLocalEcho")
        let savedScrollback = UserDefaults.standard.integer(forKey: "termScrollbackLines")
        self.scrollbackLines = savedScrollback > 0 ? savedScrollback : 10000
        let savedLineEnding = UserDefaults.standard.string(forKey: "termSerialLineEnding") ?? "CR"
        self.serialLineEnding = LineEnding(rawValue: savedLineEnding) ?? .cr
    }

    init(defaults: UserDefaults) {
        self.defaults = defaults
        self.backgroundColor = Self.loadColor(from: defaults, key: "backgroundColor")
            ?? Self.themes[0].background
        self.defaultTextColor = Self.loadColor(from: defaults, key: "defaultTextColor")
            ?? Self.themes[0].foreground
        self.cursorColor = Self.loadColor(from: defaults, key: "cursorColor")
            ?? Self.themes[0].cursor
        self.selectionColor = Self.loadColor(from: defaults, key: "selectionColor")
            ?? Self.themes[0].selection
        let savedSize = CGFloat(defaults.double(forKey: "termFontSize"))
        self.fontSize = savedSize >= 8 ? savedSize : 14
        self.fontName = defaults.string(forKey: "termFontName") ?? "SF Mono"
        self.localEcho = defaults.bool(forKey: "termLocalEcho")
        let savedScrollback = defaults.integer(forKey: "termScrollbackLines")
        self.scrollbackLines = savedScrollback > 0 ? savedScrollback : 10000
        let savedLineEnding = defaults.string(forKey: "termSerialLineEnding") ?? "CR"
        self.serialLineEnding = LineEnding(rawValue: savedLineEnding) ?? .cr
    }

    func applyTheme(_ theme: Theme) {
        backgroundColor = theme.background
        defaultTextColor = theme.foreground
        cursorColor = theme.cursor
        selectionColor = theme.selection
    }

    // MARK: - NSColor conversions for SwiftTerm

    var nsBackground: NSColor { NSColor(backgroundColor) }
    var nsForeground: NSColor { NSColor(defaultTextColor) }
    var nsCursor: NSColor { NSColor(cursorColor) }
    var nsSelection: NSColor { NSColor(selectionColor) }
    var nsFont: NSFont {
        NSFont(name: fontName, size: fontSize)
            ?? NSFont.monospacedSystemFont(ofSize: fontSize, weight: .regular)
    }

    // MARK: - Persistence helpers

    private func saveColor(_ color: Color, key: String) {
        guard let components = color.cgColor?.components, components.count >= 3 else { return }
        let data: [Double] = [Double(components[0]), Double(components[1]), Double(components[2])]
        defaults.set(data, forKey: "term_\(key)")
    }

    private static func loadColor(from defaults: UserDefaults, key: String) -> Color? {
        guard let data = defaults.array(forKey: "term_\(key)") as? [Double],
              data.count >= 3 else { return nil }
        return Color(red: data[0], green: data[1], blue: data[2])
    }
}
