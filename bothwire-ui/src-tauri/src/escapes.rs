//! C-style backslash-escape interpretation for `bothwire send` (CLI) and
//! the MCP `serial_send` tool. Mirrors the legacy Swift CLI behavior.
//!
//! Recognized escapes: `\r \n \t \0 \\ \xNN`. Unknown escapes pass through
//! literally (e.g., `\q` becomes `\q`), matching the Swift implementation.

/// The bytes `input` stands for. `\xNN` is one byte, whatever its value; text is
/// UTF-8 (gh #409).
pub fn interpret_escapes(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            push(&mut out, ch);
            continue;
        }
        match chars.next() {
            None => out.push(b'\\'),
            Some('r') => out.push(b'\r'),
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('0') => out.push(0),
            Some('\\') => out.push(b'\\'),
            Some('x') => {
                let digits: String = chars.by_ref().take(2).collect();
                match u8::from_str_radix(&digits, 16) {
                    Ok(byte) if digits.len() == 2 => out.push(byte),
                    _ => {
                        out.extend(b"\\x");
                        out.extend(digits.bytes());
                    }
                }
            }
            Some(other) => {
                out.push(b'\\');
                push(&mut out, other);
            }
        }
    }
    out
}

fn push(out: &mut Vec<u8>, ch: char) {
    out.extend(ch.encode_utf8(&mut [0; 4]).bytes());
}

/// The session command that sends the bytes `input` stands for.
pub fn send_command(input: &str) -> serde_json::Value {
    send_bytes_command(interpret_escapes(input))
}

/// The session command that sends `bytes`.
///
/// Commands are JSON, which carries text: bytes that aren't UTF-8 need
/// `send_hex`. Either way it is a single send. Text still goes as `send`, which
/// is all that some sessions and scripts look at.
pub fn send_bytes_command(bytes: Vec<u8>) -> serde_json::Value {
    match String::from_utf8(bytes) {
        Ok(text) => serde_json::json!({"cmd": "send", "data": text}),
        Err(e) => {
            let hex: Vec<String> = e.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
            serde_json::json!({"cmd": "send_hex", "data": hex.join(" ")})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::interpret_escapes;

    #[test]
    fn simple_escapes() {
        assert_eq!(interpret_escapes(r"AT\r\n"), b"AT\r\n");
        assert_eq!(interpret_escapes(r"a\tb"), b"a\tb");
        assert_eq!(interpret_escapes(r"x\0y"), b"x\0y");
    }

    #[test]
    fn double_backslash() {
        assert_eq!(interpret_escapes(r"a\\b"), br"a\b");
        assert_eq!(interpret_escapes(r"\\\\"), br"\\");
    }

    #[test]
    fn hex_escape() {
        assert_eq!(interpret_escapes(r"\x41"), b"A");
        assert_eq!(interpret_escapes(r"\xff"), [0xFF]);
        assert_eq!(interpret_escapes(r"pre\x0Apost"), b"pre\npost");
    }

    #[test]
    fn a_hex_escape_is_one_byte_and_other_text_is_utf8() {
        // gh #409
        for byte in 0..=255u8 {
            assert_eq!(interpret_escapes(&format!(r"\x{byte:02x}")), [byte]);
        }
        assert_eq!(interpret_escapes(r"é\xE9\é"), b"\xC3\xA9\xE9\\\xC3\xA9");
    }

    #[test]
    fn malformed_hex_passes_through() {
        // Non-hex digits — preserve the original literal characters.
        assert_eq!(interpret_escapes(r"\xZZ"), br"\xZZ");
        // Only one hex digit available.
        assert_eq!(interpret_escapes(r"\xA"), br"\xA");
        // No hex digits at all.
        assert_eq!(interpret_escapes(r"\x"), br"\x");
    }

    #[test]
    fn trailing_backslash() {
        assert_eq!(interpret_escapes(r"abc\"), br"abc\");
    }

    #[test]
    fn unknown_escape_passes_through() {
        assert_eq!(interpret_escapes(r"\q"), br"\q");
        assert_eq!(interpret_escapes(r"path\foo"), br"path\foo");
    }

    #[test]
    fn mixed() {
        // Real CR/LF (already-interpreted by JSON, etc.) survive untouched.
        assert_eq!(interpret_escapes("AT\r\n"), b"AT\r\n");
        // Backslash sequence + literal newline: only the escape is converted.
        assert_eq!(interpret_escapes("AT\\r\n"), b"AT\r\n");
        // Hex + simple + literal.
        assert_eq!(interpret_escapes(r"\x48i\n!"), b"Hi\n!");
    }

    #[test]
    fn empty_input() {
        assert_eq!(interpret_escapes(""), b"");
    }

    #[test]
    fn no_escapes() {
        assert_eq!(interpret_escapes("plain text"), b"plain text");
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::interpret_escapes;
    use crate::test_rng::{check, Rng};

    const CHARS: &[char] = &[
        'a',
        'Z',
        '0',
        'x',
        'r',
        'n',
        '\\',
        '\r',
        '\n',
        '\t',
        '\0',
        '\u{1}',
        '\u{7f}',
        '\u{80}',
        '\u{ff}',
        'é',
        '€',
        '日',
        '\u{1F600}',
        ' ',
        'G',
        'f',
    ];

    fn string(rng: &mut Rng) -> String {
        (0..rng.len_upto(40)).map(|_| *rng.pick(CHARS)).collect()
    }

    /// The inverse `interpret_escapes` is meant to have: every backslash
    /// escaped, the named controls written by name or as `\xNN`, any other
    /// char optionally as the `\xNN` of each of its bytes.
    fn escape(rng: &mut Rng, s: &str) -> String {
        let mut out = String::new();
        for c in s.chars() {
            let named = match c {
                '\\' => Some("\\\\"),
                '\r' => Some("\\r"),
                '\n' => Some("\\n"),
                '\t' => Some("\\t"),
                '\0' => Some("\\0"),
                _ => None,
            };
            match named {
                Some(e) if c == '\\' || rng.bool() => out.push_str(e),
                _ if rng.bool() => {
                    for b in c.to_string().bytes() {
                        if rng.bool() {
                            out.push_str(&format!("\\x{b:02X}"));
                        } else {
                            out.push_str(&format!("\\x{b:02x}"));
                        }
                    }
                }
                _ => out.push(c),
            }
        }
        out
    }

    #[test]
    fn prop_escapes_roundtrip() {
        check("prop_escapes_roundtrip", 500, |rng| {
            let s = string(rng);
            let escaped = escape(rng, &s);
            assert_eq!(
                interpret_escapes(&escaped),
                s.as_bytes(),
                "escaped form: {escaped:?}"
            );
        });
    }

    /// Arbitrary input — dense in backslashes, `x`, hex digits and multi-byte
    /// chars right after `\x` — never panics, and text with no backslash
    /// passes through untouched.
    #[test]
    fn prop_escapes_arbitrary_input_never_panics() {
        check("prop_escapes_arbitrary_input_never_panics", 500, |rng| {
            let s = string(rng);
            let _ = interpret_escapes(&s);
            let plain: String = s.chars().filter(|&c| c != '\\').collect();
            assert_eq!(interpret_escapes(&plain), plain.as_bytes());
        });
    }
}
