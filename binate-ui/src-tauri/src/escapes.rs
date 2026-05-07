//! C-style backslash-escape interpretation for `binate send` (CLI) and
//! the MCP `serial_send` tool. Mirrors the legacy Swift CLI behavior.
//!
//! Recognized escapes: `\r \n \t \0 \\ \xNN`. Unknown escapes pass through
//! literally (e.g., `\q` becomes `\q`), matching the Swift implementation.

pub fn interpret_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            None => {
                out.push('\\');
            }
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('x') => {
                let h1 = chars.next();
                let h2 = chars.next();
                match (h1, h2) {
                    (Some(a), Some(b)) => {
                        let hex: String = [a, b].iter().collect();
                        if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                            out.push(byte as char);
                        } else {
                            out.push('\\');
                            out.push('x');
                            out.push(a);
                            out.push(b);
                        }
                    }
                    (Some(a), None) => {
                        out.push('\\');
                        out.push('x');
                        out.push(a);
                    }
                    _ => {
                        out.push('\\');
                        out.push('x');
                    }
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::interpret_escapes;

    #[test]
    fn simple_escapes() {
        assert_eq!(interpret_escapes(r"AT\r\n"), "AT\r\n");
        assert_eq!(interpret_escapes(r"a\tb"), "a\tb");
        assert_eq!(interpret_escapes(r"x\0y"), "x\0y");
    }

    #[test]
    fn double_backslash() {
        assert_eq!(interpret_escapes(r"a\\b"), r"a\b");
        assert_eq!(interpret_escapes(r"\\\\"), r"\\");
    }

    #[test]
    fn hex_escape() {
        assert_eq!(interpret_escapes(r"\x41"), "A");
        assert_eq!(interpret_escapes(r"\xff"), "\u{ff}");
        assert_eq!(interpret_escapes(r"pre\x0Apost"), "pre\npost");
    }

    #[test]
    fn malformed_hex_passes_through() {
        // Non-hex digits — preserve the original literal characters.
        assert_eq!(interpret_escapes(r"\xZZ"), r"\xZZ");
        // Only one hex digit available.
        assert_eq!(interpret_escapes(r"\xA"), r"\xA");
        // No hex digits at all.
        assert_eq!(interpret_escapes(r"\x"), r"\x");
    }

    #[test]
    fn trailing_backslash() {
        assert_eq!(interpret_escapes(r"abc\"), r"abc\");
    }

    #[test]
    fn unknown_escape_passes_through() {
        assert_eq!(interpret_escapes(r"\q"), r"\q");
        assert_eq!(interpret_escapes(r"path\foo"), r"path\foo");
    }

    #[test]
    fn mixed() {
        // Real CR/LF (already-interpreted by JSON, etc.) survive untouched.
        assert_eq!(interpret_escapes("AT\r\n"), "AT\r\n");
        // Backslash sequence + literal newline: only the escape is converted.
        assert_eq!(interpret_escapes("AT\\r\n"), "AT\r\n");
        // Hex + simple + literal.
        assert_eq!(interpret_escapes(r"\x48i\n!"), "Hi\n!");
    }

    #[test]
    fn empty_input() {
        assert_eq!(interpret_escapes(""), "");
    }

    #[test]
    fn no_escapes() {
        assert_eq!(interpret_escapes("plain text"), "plain text");
    }
}
