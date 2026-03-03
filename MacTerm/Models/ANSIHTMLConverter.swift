import Foundation

/// Converts raw bytes containing ANSI escape sequences into HTML strings with `<span>` elements.
/// Maintains state across incremental `convert(_:)` calls for streaming use.
class ANSIHTMLConverter {

    // MARK: - State Machine

    private enum State {
        case normal
        case escape      // saw ESC (0x1B)
        case csi         // saw ESC [
        case osc         // saw ESC ]
    }

    private var state: State = .normal
    private var csiParams: String = ""
    private var oscBuffer: String = ""

    // MARK: - Current Attributes

    private var bold = false
    private var dim = false
    private var italic = false
    private var underline = false
    private var fgClass: String? = nil      // e.g. "ansi-fg1"
    private var bgClass: String? = nil      // e.g. "ansi-bg1"
    private var fgStyle: String? = nil      // inline color for 256/truecolor
    private var bgStyle: String? = nil      // inline background for 256/truecolor

    private var spanOpen = false

    // MARK: - 256-Color Palette

    /// Standard xterm 256-color palette as hex strings.
    static let palette256: [String] = {
        var p = [String]()
        // 0-7: standard colors
        let std: [(UInt8,UInt8,UInt8)] = [
            (0,0,0), (0xaa,0,0), (0,0xaa,0), (0xaa,0x55,0),
            (0,0,0xaa), (0xaa,0,0xaa), (0,0xaa,0xaa), (0xaa,0xaa,0xaa)
        ]
        for (r,g,b) in std { p.append(String(format: "#%02x%02x%02x", r, g, b)) }
        // 8-15: bright colors
        let bright: [(UInt8,UInt8,UInt8)] = [
            (0x55,0x55,0x55), (0xff,0x55,0x55), (0x55,0xff,0x55), (0xff,0xff,0x55),
            (0x55,0x55,0xff), (0xff,0x55,0xff), (0x55,0xff,0xff), (0xff,0xff,0xff)
        ]
        for (r,g,b) in bright { p.append(String(format: "#%02x%02x%02x", r, g, b)) }
        // 16-231: 6x6x6 color cube
        for r in 0..<6 {
            for g in 0..<6 {
                for b in 0..<6 {
                    let rv = r == 0 ? 0 : 55 + r * 40
                    let gv = g == 0 ? 0 : 55 + g * 40
                    let bv = b == 0 ? 0 : 55 + b * 40
                    p.append(String(format: "#%02x%02x%02x", rv, gv, bv))
                }
            }
        }
        // 232-255: grayscale ramp
        for i in 0..<24 {
            let v = 8 + i * 10
            p.append(String(format: "#%02x%02x%02x", v, v, v))
        }
        return p
    }()

    // MARK: - Public API

    /// Convert a chunk of data incrementally. Maintains state across calls.
    func convert(_ data: Data) -> String {
        var out = ""
        for byte in data {
            switch state {
            case .normal:
                if byte == 0x1B {
                    state = .escape
                } else if byte == 0x0A { // newline
                    out += "\n"
                } else if byte == 0x09 { // tab
                    out += "\t"
                } else if byte == 0x0D { // CR — skip (usually paired with LF)
                    continue
                } else if byte < 0x20 || byte == 0x7F {
                    // Strip other control characters
                    continue
                } else {
                    out += openSpanIfNeeded()
                    out += escapeChar(byte)
                }

            case .escape:
                if byte == 0x5B { // '['
                    state = .csi
                    csiParams = ""
                } else if byte == 0x5D { // ']'
                    state = .osc
                    oscBuffer = ""
                } else {
                    // Other escape sequences (e.g. ESC c, ESC 7, ESC 8) — strip
                    state = .normal
                }

            case .csi:
                if (0x30...0x3F).contains(byte) {
                    // Parameter bytes: digits, semicolons, etc.
                    csiParams.append(Character(UnicodeScalar(byte)))
                } else if (0x20...0x2F).contains(byte) {
                    // Intermediate bytes — ignore
                } else if (0x40...0x7E).contains(byte) {
                    // Final byte
                    if byte == 0x6D { // 'm' — SGR
                        out += applySGR(csiParams)
                    }
                    // All other CSI sequences (cursor movement, clear, etc.) are stripped
                    state = .normal
                } else {
                    // Invalid — abort CSI
                    state = .normal
                }

            case .osc:
                if byte == 0x07 { // BEL terminates OSC
                    state = .normal
                } else if byte == 0x1B {
                    // ESC might start ST (ESC \)
                    state = .escape
                } else {
                    // Accumulate and discard OSC content
                }
            }
        }
        return out
    }

    /// Close any open `<span>` and return remaining output. Call when logging stops.
    func flush() -> String {
        var out = ""
        if spanOpen {
            out += "</span>"
            spanOpen = false
        }
        state = .normal
        csiParams = ""
        oscBuffer = ""
        return out
    }

    // MARK: - SGR Processing

    private func applySGR(_ params: String) -> String {
        var out = ""
        let codes = params.isEmpty ? [0] : parseSGRParams(params)
        var i = 0
        while i < codes.count {
            let code = codes[i]
            switch code {
            case 0:
                // Reset
                if spanOpen { out += "</span>"; spanOpen = false }
                bold = false; dim = false; italic = false; underline = false
                fgClass = nil; bgClass = nil; fgStyle = nil; bgStyle = nil
            case 1: if spanOpen { out += "</span>"; spanOpen = false }; bold = true
            case 2: if spanOpen { out += "</span>"; spanOpen = false }; dim = true
            case 3: if spanOpen { out += "</span>"; spanOpen = false }; italic = true
            case 4: if spanOpen { out += "</span>"; spanOpen = false }; underline = true
            case 22: if spanOpen { out += "</span>"; spanOpen = false }; bold = false; dim = false
            case 23: if spanOpen { out += "</span>"; spanOpen = false }; italic = false
            case 24: if spanOpen { out += "</span>"; spanOpen = false }; underline = false
            case 30...37:
                if spanOpen { out += "</span>"; spanOpen = false }
                fgClass = "ansi-fg\(code - 30)"; fgStyle = nil
            case 38:
                if spanOpen { out += "</span>"; spanOpen = false }
                if i + 1 < codes.count && codes[i + 1] == 5 && i + 2 < codes.count {
                    // 256-color: 38;5;N
                    let n = codes[i + 2]
                    if n < 16 {
                        fgClass = "ansi-fg\(n)"; fgStyle = nil
                    } else if n < 256 {
                        fgClass = nil; fgStyle = "color: \(Self.palette256[n])"
                    }
                    i += 2
                } else if i + 1 < codes.count && codes[i + 1] == 2 && i + 4 < codes.count {
                    // True color: 38;2;R;G;B
                    let r = min(codes[i + 2], 255)
                    let g = min(codes[i + 3], 255)
                    let b = min(codes[i + 4], 255)
                    fgClass = nil; fgStyle = String(format: "color: #%02x%02x%02x", r, g, b)
                    i += 4
                }
            case 39:
                if spanOpen { out += "</span>"; spanOpen = false }
                fgClass = nil; fgStyle = nil
            case 40...47:
                if spanOpen { out += "</span>"; spanOpen = false }
                bgClass = "ansi-bg\(code - 40)"; bgStyle = nil
            case 48:
                if spanOpen { out += "</span>"; spanOpen = false }
                if i + 1 < codes.count && codes[i + 1] == 5 && i + 2 < codes.count {
                    let n = codes[i + 2]
                    if n < 16 {
                        bgClass = "ansi-bg\(n)"; bgStyle = nil
                    } else if n < 256 {
                        bgClass = nil; bgStyle = "background: \(Self.palette256[n])"
                    }
                    i += 2
                } else if i + 1 < codes.count && codes[i + 1] == 2 && i + 4 < codes.count {
                    let r = min(codes[i + 2], 255)
                    let g = min(codes[i + 3], 255)
                    let b = min(codes[i + 4], 255)
                    bgClass = nil; bgStyle = String(format: "background: #%02x%02x%02x", r, g, b)
                    i += 4
                }
            case 49:
                if spanOpen { out += "</span>"; spanOpen = false }
                bgClass = nil; bgStyle = nil
            case 90...97:
                if spanOpen { out += "</span>"; spanOpen = false }
                fgClass = "ansi-fg\(code - 90 + 8)"; fgStyle = nil
            case 100...107:
                if spanOpen { out += "</span>"; spanOpen = false }
                bgClass = "ansi-bg\(code - 100 + 8)"; bgStyle = nil
            default:
                break
            }
            i += 1
        }
        return out
    }

    private func parseSGRParams(_ params: String) -> [Int] {
        params.split(separator: ";", omittingEmptySubsequences: false).compactMap { Int($0) }
    }

    // MARK: - Span Management

    private func openSpanIfNeeded() -> String {
        let hasAttrs = bold || dim || italic || underline ||
                       fgClass != nil || bgClass != nil ||
                       fgStyle != nil || bgStyle != nil
        guard hasAttrs else { return "" }
        // If span is already open with current attributes, no need to reopen
        if spanOpen { return "" }

        var classes = [String]()
        if let fg = fgClass { classes.append(fg) }
        if let bg = bgClass { classes.append(bg) }

        var styles = [String]()
        if bold { styles.append("font-weight:bold") }
        if dim { styles.append("opacity:0.5") }
        if italic { styles.append("font-style:italic") }
        if underline { styles.append("text-decoration:underline") }
        if let fs = fgStyle { styles.append(fs) }
        if let bs = bgStyle { styles.append(bs) }

        var tag = "<span"
        if !classes.isEmpty {
            tag += " class=\"\(classes.joined(separator: " "))\""
        }
        if !styles.isEmpty {
            tag += " style=\"\(styles.joined(separator: "; "))\""
        }
        tag += ">"
        spanOpen = true
        return tag
    }

    // MARK: - HTML Escaping

    private func escapeChar(_ byte: UInt8) -> String {
        switch byte {
        case 0x26: return "&amp;"   // &
        case 0x3C: return "&lt;"    // <
        case 0x3E: return "&gt;"    // >
        case 0x22: return "&quot;"  // "
        default:   return String(UnicodeScalar(byte))
        }
    }
}
