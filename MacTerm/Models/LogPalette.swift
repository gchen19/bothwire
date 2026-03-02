import Foundation
#if MACTERM_GUI
import SwiftUI
#endif

/// Centralized color palette for log views (hex, decoder, traffic) and HTML companions.
/// Both SwiftUI views and HTML CSS reference these values, ensuring color changes
/// propagate to both. Users can modify these values for accessibility (e.g., colorblindness).
struct LogPalette {
    /// A color defined by RGB components, providing both SwiftUI `Color` and HTML hex string.
    struct ColorDef {
        let r: UInt8, g: UInt8, b: UInt8

        #if MACTERM_GUI
        var color: Color {
            Color(red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255)
        }
        #endif

        var hex: String {
            String(format: "#%02x%02x%02x", r, g, b)
        }
    }

    // MARK: - Hex View Direction

    static let hexTX = ColorDef(r: 0xFF, g: 0x95, b: 0x00)       // orange
    static let hexRX = ColorDef(r: 0x55, g: 0xD4, b: 0xFF)       // cyan

    // MARK: - Decoder View Direction

    static let decoderTX = ColorDef(r: 0x55, g: 0xAA, b: 0xFF)   // blue
    static let decoderRX = ColorDef(r: 0xFF, g: 0x95, b: 0x00)   // orange

    // MARK: - Traffic View Direction

    static let trafficAtoB = ColorDef(r: 0x55, g: 0xAA, b: 0xFF) // blue
    static let trafficBtoA = ColorDef(r: 0x55, g: 0xFF, b: 0x55) // green

    // MARK: - Shared

    static let meta = ColorDef(r: 0xBF, g: 0x8C, b: 0xD9)        // light magenta
    static let offset = ColorDef(r: 0x88, g: 0x88, b: 0x88)       // gray
    static let ascii = ColorDef(r: 0x55, g: 0xFF, b: 0x55)        // green
    static let field = ColorDef(r: 0x88, g: 0x88, b: 0x88)        // gray

    // MARK: - Byte Classification

    static let bytePrint = ColorDef(r: 0x55, g: 0xD4, b: 0xFF)    // cyan  — printable ASCII
    static let byteCtrl = ColorDef(r: 0xFF, g: 0x55, b: 0x55)     // red   — control characters
    static let byteHigh = ColorDef(r: 0xFF, g: 0xFF, b: 0x55)     // yellow — high bytes (0x80+)

    // MARK: - Script Log Levels

    static let scriptInfo = ColorDef(r: 0x55, g: 0xAA, b: 0xFF)     // blue
    static let scriptWarning = ColorDef(r: 0xFF, g: 0xFF, b: 0x55)   // yellow
    static let scriptError = ColorDef(r: 0xFF, g: 0x55, b: 0x55)     // red
    static let scriptPass = ColorDef(r: 0x55, g: 0xFF, b: 0x55)      // green
    static let scriptFail = ColorDef(r: 0xFF, g: 0x55, b: 0x55)      // red
    static let scriptStdout = ColorDef(r: 0x88, g: 0x88, b: 0x88)    // gray
    static let scriptStderr = ColorDef(r: 0xFF, g: 0x95, b: 0x00)    // orange

    // MARK: - ANSIHighlight Colors

    static let highlightRed = ColorDef(r: 0xFF, g: 0x55, b: 0x55)
    static let highlightGreen = ColorDef(r: 0x55, g: 0xFF, b: 0x55)
    static let highlightYellow = ColorDef(r: 0xFF, g: 0xFF, b: 0x55)
    static let highlightCyan = ColorDef(r: 0x55, g: 0xD4, b: 0xFF)
    static let highlightMagenta = ColorDef(r: 0xFF, g: 0x55, b: 0xFF)
    static let highlightWhite = ColorDef(r: 0xFF, g: 0xFF, b: 0xFF)
    static let highlightGray = ColorDef(r: 0x88, g: 0x88, b: 0x88)

    /// Returns the `ColorDef` for an `ANSIHighlight` case.
    static func color(for highlight: ANSIHighlight) -> ColorDef {
        switch highlight {
        case .red:     return highlightRed
        case .green:   return highlightGreen
        case .yellow:  return highlightYellow
        case .cyan:    return highlightCyan
        case .magenta: return highlightMagenta
        case .white:   return highlightWhite
        case .gray:    return highlightGray
        }
    }

    /// Returns the byte classification `ColorDef` for a byte value.
    static func byteColor(_ byte: UInt8) -> ColorDef {
        if (0x20...0x7E).contains(byte) {
            return bytePrint
        } else if byte < 0x20 || byte == 0x7F {
            return byteCtrl
        } else {
            return byteHigh
        }
    }
}
