use super::{
    now_millis, DecodedField, DecodedMessage, Direction, MessageColor, PerDirection,
    ProtocolDecoder,
};

/// AT Command decoder — detects AT commands, responses (OK/ERROR), and URCs (+...)
pub struct ATCommandDecoder {
    buffers: PerDirection<Vec<u8>>,
}

impl Default for ATCommandDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ATCommandDecoder {
    pub fn new() -> Self {
        Self {
            buffers: PerDirection::default(),
        }
    }

    fn classify_line(&self, line: &str, direction: Direction) -> DecodedMessage {
        let trimmed = line.trim();
        let (summary, color, msg_type) = if trimmed.eq_ignore_ascii_case("OK") {
            ("OK".to_string(), MessageColor::Green, "Response")
        } else if trimmed.eq_ignore_ascii_case("ERROR") {
            ("Error: ERROR".to_string(), MessageColor::Red, "Response")
        } else if trimmed.starts_with("+CME ERROR:") || trimmed.starts_with("+CMS ERROR:") {
            (format!("Error: {}", trimmed), MessageColor::Red, "Response")
        } else if trimmed.starts_with('+')
            && !trimmed.starts_with("+CME")
            && !trimmed.starts_with("+CMS")
        {
            // URC: unsolicited result code like +CREG: 1,5
            let urc_summary = format!("URC: {}", trimmed);
            (urc_summary, MessageColor::Yellow, "URC")
        } else if trimmed.starts_with("AT") || trimmed.starts_with("at") {
            (
                format!("Command: {}", trimmed),
                MessageColor::Cyan,
                "Command",
            )
        } else {
            (trimmed.to_string(), MessageColor::Gray, "Response")
        };

        let mut fields = Vec::new();

        // Parse URC fields: +CMD: param1,param2
        if msg_type == "URC" && trimmed.contains(':') {
            let parts: Vec<&str> = trimmed.splitn(2, ':').collect();
            fields.push(DecodedField {
                name: "Command".to_string(),
                value: parts[0].to_string(),
            });
            if let Some(params) = parts.get(1) {
                let params = params.trim();
                for (i, param) in params.split(',').enumerate() {
                    fields.push(DecodedField {
                        name: format!("Param {}", i + 1),
                        value: param.trim().to_string(),
                    });
                }
            }
        }

        DecodedMessage {
            decoder_name: self.name().to_string(),
            summary,
            raw: trimmed.to_string(),
            fields,
            direction,
            timestamp: now_millis(),
            color,
        }
    }
}

impl ProtocolDecoder for ATCommandDecoder {
    fn name(&self) -> &str {
        "AT Commands"
    }

    fn id(&self) -> &str {
        "at-commands"
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        let buffer = self.buffers.get_mut(direction);
        buffer.extend_from_slice(data);
        let mut lines = Vec::new();

        loop {
            // Find line ending (CR, LF, or CRLF)
            let pos = buffer.iter().position(|&b| b == b'\n' || b == b'\r');
            match pos {
                Some(p) => {
                    let line_bytes: Vec<u8> = buffer.drain(..p).collect();
                    // Skip the line ending character(s)
                    if !buffer.is_empty() {
                        let ch = buffer.remove(0);
                        // If CR followed by LF, also consume the LF
                        if ch == b'\r' && buffer.first() == Some(&b'\n') {
                            buffer.remove(0);
                        }
                    }
                    let line = String::from_utf8_lossy(&line_bytes).to_string();
                    if !line.trim().is_empty() {
                        lines.push(line);
                    }
                }
                None => break,
            }
        }

        lines
            .iter()
            .map(|line| self.classify_line(line, direction))
            .collect()
    }

    fn reset(&mut self) {
        self.buffers = PerDirection::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_at_command_detection() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"AT\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
        assert!(msgs[0].summary.contains("Command"));
    }

    #[test]
    fn test_at_command_with_params() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"AT+CGMI\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
        assert!(msgs[0].summary.contains("AT+CGMI"));
    }

    #[test]
    fn test_at_ok_response() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Green);
        assert_eq!(msgs[0].summary, "OK");
    }

    #[test]
    fn test_at_error_response() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"ERROR\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("Error"));
    }

    #[test]
    fn test_at_cme_error() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"+CME ERROR: 10\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
    }

    #[test]
    fn test_at_cms_error() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"+CMS ERROR: 500\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
    }

    #[test]
    fn test_at_urc() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"+CREG: 1,5\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Yellow);
        assert!(msgs[0].summary.contains("URC"));
    }

    #[test]
    fn test_at_plain_response() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"SAMSUNG\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Gray);
    }

    #[test]
    fn test_at_buffering() {
        let mut decoder = ATCommandDecoder::new();
        let msgs1 = decoder.process(b"AT+CG", Direction::Tx);
        assert!(
            msgs1.is_empty(),
            "Partial line should not produce a message"
        );

        let msgs2 = decoder.process(b"MI\r\n", Direction::Tx);
        assert_eq!(msgs2.len(), 1);
        assert!(msgs2[0].summary.contains("AT+CGMI"));
    }

    #[test]
    fn test_at_multiple_lines() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"OK\r\n+CREG: 1\r\nERROR\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].color, MessageColor::Green); // OK
        assert_eq!(msgs[1].color, MessageColor::Yellow); // +CREG URC
        assert_eq!(msgs[2].color, MessageColor::Red); // ERROR
    }

    #[test]
    fn test_at_urc_field_parsing() {
        let mut decoder = ATCommandDecoder::new();
        let msgs = decoder.process(b"+CSQ: 15,99\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        let fields = &msgs[0].fields;
        assert!(fields.len() >= 2);
        assert_eq!(fields[0].name, "Command");
        assert_eq!(fields[0].value, "+CSQ");
    }

    #[test]
    fn test_at_direction_tracking() {
        let mut decoder = ATCommandDecoder::new();
        let tx_msgs = decoder.process(b"AT\r\n", Direction::Tx);
        let rx_msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(tx_msgs[0].direction, Direction::Tx);
        assert_eq!(rx_msgs[0].direction, Direction::Rx);
    }

    #[test]
    fn test_at_reset_clears_buffers() {
        let mut decoder = ATCommandDecoder::new();
        decoder.process(b"AT+CG", Direction::Tx);
        decoder.reset();
        let msgs = decoder.process(b"OK\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "OK");
    }

    #[test]
    fn test_at_metadata() {
        let decoder = ATCommandDecoder::new();
        assert_eq!(decoder.name(), "AT Commands");
        assert_eq!(decoder.id(), "at-commands");
    }
}

/// Property tests (gh #317): arbitrary bytes never panic and chunking never
/// changes what is decoded — in particular a CRLF split across two reads.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::{assert_chunking_invariant, assert_survives};
    use crate::test_rng::{check, Rng};

    const LINES: &[&str] = &[
        "AT",
        "at+cgmi",
        "ATI",
        "OK",
        "ok",
        "ERROR",
        "+CME ERROR: 10",
        "+CMS ERROR: 300",
        "+CREG: 1,5",
        "+CSQ: 21,99",
        "+QIURC: \"recv\",0",
        "+",
        "+:",
        ":",
        "RING",
        "  OK  ",
        "AT+CMGS=\"+15551234567\"",
        "é€",
        "\u{FFFD}",
        "",
    ];

    fn stream(rng: &mut Rng) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(10) {
            match rng.below(3) {
                0 => {
                    let len = rng.len_upto(30);
                    out.extend(rng.bytes_biased(len, b"\r\n+:,AT"));
                }
                _ => out.extend_from_slice(rng.pick(LINES).as_bytes()),
            }
            out.extend_from_slice(rng.pick(&[&b"\r\n"[..], b"\r", b"\n", b"\n\r", b"\r\r\n", b""]));
        }
        if rng.one_in(4) {
            rng.mutate(&mut out);
        }
        out
    }

    #[test]
    fn prop_at_arbitrary_bytes_never_panic() {
        check("prop_at_arbitrary_bytes_never_panic", 400, |rng| {
            let len = rng.len_upto(300);
            let input = if rng.bool() {
                rng.bytes(len)
            } else {
                rng.bytes_biased(len, b"\r\n+:,ATOK")
            };
            assert_survives(rng, &mut ATCommandDecoder::new(), &input);
        });
    }

    #[test]
    fn prop_at_chunking_invariance() {
        check("prop_at_chunking_invariance", 300, |rng| {
            let input = stream(rng);
            assert_chunking_invariant(rng, &input, Direction::Rx, &|| {
                Box::new(ATCommandDecoder::new())
            });
        });
    }
}
