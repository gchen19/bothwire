import Foundation
import SwiftUI

// MARK: - Data Direction

enum DataDirection: String, Codable {
    case tx = "TX"
    case rx = "RX"
}

// MARK: - ANSI Highlight Colors

/// Maps to both ANSI SGR escape codes (for terminal injection) and SwiftUI colors (for decoder pane).
enum ANSIHighlight: String, Codable, CaseIterable {
    case red
    case green
    case yellow
    case cyan
    case magenta
    case white
    case gray

    /// ANSI SGR code for the foreground color.
    var sgrCode: String {
        switch self {
        case .red:     return "\u{1B}[31m"
        case .green:   return "\u{1B}[32m"
        case .yellow:  return "\u{1B}[33m"
        case .cyan:    return "\u{1B}[36m"
        case .magenta: return "\u{1B}[35m"
        case .white:   return "\u{1B}[37m"
        case .gray:    return "\u{1B}[90m"
        }
    }

    /// ANSI SGR reset code.
    static let reset = "\u{1B}[0m"

    var swiftUIColor: Color {
        switch self {
        case .red:     return .red
        case .green:   return .green
        case .yellow:  return .yellow
        case .cyan:    return .cyan
        case .magenta: return .purple
        case .white:   return .white
        case .gray:    return .gray
        }
    }
}

// MARK: - Decoded Field

/// A single parsed field within a decoded message.
struct DecodedField: Identifiable {
    let id = UUID()
    let name: String
    let value: String
    let color: ANSIHighlight?
}

// MARK: - Decoded Message

/// A protocol-level message recognized by a decoder.
struct DecodedMessage: Identifiable {
    let id = UUID()
    let timestamp: Date
    let direction: DataDirection
    let decoderName: String
    let summary: String
    let color: ANSIHighlight
    let fields: [DecodedField]
    let rawBytes: Data
}

// MARK: - Protocol Decoder Protocol

/// Interface for all protocol decoders (AT, NMEA, Frame, JSON plugin).
protocol ProtocolDecoderType: AnyObject {
    /// Display name for this decoder.
    var name: String { get }

    /// Unique identifier for persistence.
    var decoderID: String { get }

    /// Process incoming data and return any decoded messages.
    /// The decoder should buffer incomplete data internally.
    func decode(_ data: Data, direction: DataDirection) -> [DecodedMessage]

    /// Colorize data with ANSI escape codes for terminal display.
    /// Returns nil if this decoder doesn't produce ANSI output for the given data.
    func colorize(_ data: Data, direction: DataDirection) -> Data?

    /// Whether this decoder supports ANSI color injection.
    var supportsANSIInjection: Bool { get }

    /// Reset internal buffers (e.g., on disconnect).
    func reset()
}
