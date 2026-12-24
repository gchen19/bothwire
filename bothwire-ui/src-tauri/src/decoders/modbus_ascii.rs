use super::modbus_pdu::{self, Roles};
use super::{now_millis, DecodedMessage, Direction, MessageColor, PerDirection, ProtocolDecoder};

/// Modbus ASCII decoder — detects :XX...XX\r\n frames with LRC validation
pub struct ModbusASCIIDecoder {
    buffers: PerDirection<Vec<u8>>,
    roles: Roles,
}

impl Default for ModbusASCIIDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ModbusASCIIDecoder {
    pub fn new() -> Self {
        Self {
            buffers: PerDirection::default(),
            roles: Roles::default(),
        }
    }

    fn decode_frame(&mut self, line: &str, direction: Direction) -> Option<DecodedMessage> {
        let trimmed = line.trim_end_matches(['\r', '\n']);

        // Must start with ':'
        if !trimmed.starts_with(':') {
            return None;
        }

        let hex_str = &trimmed[1..];
        if hex_str.len() < 4 || !hex_str.len().is_multiple_of(2) {
            return None;
        }

        // Parse hex bytes pairwise from the raw bytes. Slicing the str at
        // `i..i + 2` panicked on a multi-byte char (line noise arrives as
        // U+FFFD after the lossy conversion), and `from_str_radix` would also
        // have taken a `+` sign as a digit (gh #317).
        let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let bytes: Vec<u8> = hex_str
            .as_bytes()
            .chunks(2)
            .map(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?))
            .collect::<Option<Vec<u8>>>()?;

        // Unit id + function code + LRC. Two bytes (`:XXXX`, which the hex
        // length check lets through) left no function code to index (gh #317).
        if bytes.len() < 3 {
            return None;
        }

        // Last byte is LRC, validate
        let data_bytes = &bytes[..bytes.len() - 1];
        let received_lrc = bytes[bytes.len() - 1];
        let computed_lrc = modbus_pdu::lrc(data_bytes);
        let lrc_valid = computed_lrc == received_lrc;

        let unit_id = data_bytes[0];
        let function_code = data_bytes[1];
        let pdu_data = if data_bytes.len() > 2 {
            &data_bytes[2..]
        } else {
            &[]
        };

        let is_exception = function_code & 0x80 != 0;
        let is_response = if lrc_valid {
            self.roles.is_response(function_code, pdu_data, direction)
        } else {
            modbus_pdu::is_likely_response(function_code, pdu_data)
        };

        let fc_name = modbus_pdu::function_code_name(function_code);
        let role = if is_exception {
            "Exception"
        } else if is_response {
            "Response"
        } else {
            "Request"
        };

        let (summary, color) = if !lrc_valid {
            (
                format!("[ASCII] {} — LRC ERROR", fc_name),
                MessageColor::Red,
            )
        } else if is_exception {
            (
                format!("[ASCII] {} {}", fc_name, role),
                MessageColor::Yellow,
            )
        } else if is_response {
            (format!("[ASCII] {} {}", fc_name, role), MessageColor::Green)
        } else {
            (format!("[ASCII] {} {}", fc_name, role), MessageColor::Cyan)
        };

        let fields = modbus_pdu::parse_pdu_fields(unit_id, function_code, pdu_data, is_response);

        Some(DecodedMessage {
            decoder_name: "Modbus ASCII".to_string(),
            summary,
            raw: trimmed.to_string(),
            fields,
            direction,
            timestamp: now_millis(),
            color,
        })
    }
}

impl ProtocolDecoder for ModbusASCIIDecoder {
    fn name(&self) -> &str {
        "Modbus ASCII"
    }

    fn id(&self) -> &str {
        "modbus-ascii"
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        let buffer = self.buffers.get_mut(direction);
        buffer.extend_from_slice(data);
        let mut lines = Vec::new();

        // A line ends at the CR, not the LF: Enter in the terminal sends CR alone. The
        // LF is then an empty line, which is not a frame.
        while let Some(end) = buffer.iter().position(|&b| b == b'\r' || b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            lines.push(String::from_utf8_lossy(&line).to_string());
        }

        lines
            .iter()
            .filter_map(|line| self.decode_frame(line, direction))
            .collect()
    }

    fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{:02X}", b)).collect()
    }

    #[test]
    fn test_ascii_valid_frame() {
        let mut decoder = ModbusASCIIDecoder::new();
        let msgs = decoder.process(b":0103006B00038E\r\n", Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0].summary.contains("Read Holding Registers"));
        assert!(msgs[0].summary.contains("Request"));
        assert!(!msgs[0].summary.contains("LRC ERROR"));
        assert_eq!(msgs[0].color, MessageColor::Cyan);
    }

    /// As in the RTU decoder: a write comes back unchanged as its response. A damaged
    /// frame does not say who asks.
    #[test]
    fn test_ascii_the_echo_of_a_write_is_its_response() {
        let mut decoder = ModbusASCIIDecoder::new();
        decoder.process(b":0103006B00038F\r\n", Direction::Rx);
        decoder.process(b":0103006B00038E\r\n", Direction::Tx);
        let write = b":010600010003F5\r\n";
        let sent = decoder.process(write, Direction::Tx);
        let received = decoder.process(write, Direction::Rx);
        assert_eq!(sent[0].summary, "[ASCII] Write Single Register Request");
        assert_eq!(
            received[0].summary,
            "[ASCII] Write Single Register Response"
        );
    }

    #[test]
    fn test_ascii_lrc_error() {
        let mut decoder = ModbusASCIIDecoder::new();
        let msgs = decoder.process(b":0103006B0003FF\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("LRC ERROR"));
    }

    #[test]
    fn test_ascii_incomplete_frame() {
        let mut decoder = ModbusASCIIDecoder::new();
        let msgs = decoder.process(b":0103006B00038E", Direction::Rx);
        assert_eq!(msgs.len(), 0);
    }

    #[test]
    fn test_ascii_multiple_frames() {
        let mut decoder = ModbusASCIIDecoder::new();
        let lrc2 = modbus_pdu::lrc(&[0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]);
        let frame2_hex = format_hex(&[0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00, lrc2]);
        let data = format!(":0103006B00038E\r\n:{}\r\n", frame2_hex);
        let msgs = decoder.process(data.as_bytes(), Direction::Rx);
        assert_eq!(msgs.len(), 2);
    }

    #[test]
    fn test_ascii_non_modbus_lines_ignored() {
        let mut decoder = ModbusASCIIDecoder::new();
        let msgs = decoder.process(b"Hello World\r\nNot a Modbus frame\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 0);
    }

    #[test]
    fn test_ascii_reset() {
        let mut decoder = ModbusASCIIDecoder::new();
        decoder.process(b":0103006B00038E", Direction::Rx);
        decoder.reset();
        let msgs = decoder.process(b":0103006B00038E\r\n", Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_ascii_exception_response() {
        let mut decoder = ModbusASCIIDecoder::new();
        let bytes: [u8; 3] = [0x01, 0x83, 0x02];
        let l = modbus_pdu::lrc(&bytes);
        let hex = format_hex(&[bytes[0], bytes[1], bytes[2], l]);
        let frame = format!(":{}\r\n", hex);
        let msgs = decoder.process(frame.as_bytes(), Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Yellow);
        assert!(msgs[0].summary.contains("Exception"));
    }

    #[test]
    fn test_lrc_computation() {
        let data: [u8; 6] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        assert_eq!(modbus_pdu::lrc(&data), 0x8E);
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::modbus_rtu::ModbusRTUDecoder;
    use crate::decoders::prop_support::{
        assert_chunking_invariant, assert_survives, keys, modbus_parts,
    };
    use crate::test_rng::{check, hex, Rng};

    fn ascii_frame(rng: &mut Rng, unit: u8, fc: u8, data: &[u8]) -> String {
        let mut bytes = vec![unit, fc];
        bytes.extend_from_slice(data);
        bytes.push(modbus_pdu::lrc(&bytes));
        let lower = rng.one_in(4);
        let hex: String = bytes
            .iter()
            .map(|b| {
                if lower {
                    format!("{b:02x}")
                } else {
                    format!("{b:02X}")
                }
            })
            .collect();
        format!(":{hex}\r\n")
    }

    fn stream(rng: &mut Rng) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(6) {
            match rng.below(4) {
                0 => {
                    let len = rng.len_upto(40);
                    out.extend(rng.bytes_biased(len, b":0123456789ABCDEF\r\n\xC3\xA9"));
                }
                1 => {
                    // A runt: `:` and a few hex digits.
                    out.push(b':');
                    for _ in 0..rng.below(9) {
                        out.push(*rng.pick(b"0123456789ABCDEF"));
                    }
                    out.extend_from_slice(b"\r\n");
                }
                _ => {
                    let (unit, fc, data) = modbus_parts(rng);
                    let mut f = ascii_frame(rng, unit, fc, &data).into_bytes();
                    if rng.one_in(3) {
                        rng.mutate(&mut f);
                    }
                    out.extend(f);
                }
            }
        }
        out
    }

    /// The cases the properties found: a multi-byte char inside the hex digits
    /// made `&hex_str[i..i + 2]` slice into it, and a 4-digit frame indexed a
    /// function code it did not have.
    #[test]
    fn non_ascii_in_hex_digits_does_not_panic() {
        let mut decoder = ModbusASCIIDecoder::new();
        assert!(decoder.process(b":\xFF010\r\n", Direction::Rx).is_empty());
        assert!(decoder
            .process(":0\u{e9}103\r\n".as_bytes(), Direction::Rx)
            .is_empty());
        // Two bytes is unit id + LRC with no function code.
        assert!(decoder.process(b":0102\r\n", Direction::Rx).is_empty());
        // A sign is not a hex digit either.
        assert!(decoder.process(b":+1+3FC\r\n", Direction::Rx).is_empty());
    }

    #[test]
    fn prop_ascii_arbitrary_bytes_never_panic() {
        check("prop_ascii_arbitrary_bytes_never_panic", 400, |rng| {
            let len = rng.len_upto(300);
            let input = if rng.bool() {
                rng.bytes(len)
            } else {
                rng.bytes_biased(len, b":0A\r\n\xE2\x82\xAC")
            };
            assert_survives(rng, &mut ModbusASCIIDecoder::new(), &input);
        });
    }

    #[test]
    fn prop_ascii_chunking_invariance() {
        check("prop_ascii_chunking_invariance", 300, |rng| {
            let input = stream(rng);
            assert_chunking_invariant(rng, &input, Direction::Rx, &|| {
                Box::new(ModbusASCIIDecoder::new())
            });
        });
    }

    /// encode → decode: a frame with a correct LRC decodes as valid, and its
    /// PDU fields are exactly what the RTU decoder reports for the same PDU —
    /// the two framings must agree on everything above the framing.
    #[test]
    fn prop_ascii_frame_roundtrip_agrees_with_rtu() {
        check("prop_ascii_frame_roundtrip_agrees_with_rtu", 400, |rng| {
            let (unit, fc, data) = modbus_parts(rng);
            let wire = ascii_frame(rng, unit, fc, &data);
            let msgs = ModbusASCIIDecoder::new().process(wire.as_bytes(), Direction::Rx);
            assert_eq!(msgs.len(), 1, "{wire:?}");
            let m = &msgs[0];
            assert!(!m.summary.contains("LRC ERROR"), "{wire:?} → {}", m.summary);
            assert_eq!(m.raw, wire.trim_end());

            let mut rtu = vec![unit, fc];
            rtu.extend_from_slice(&data);
            let crc = modbus_pdu::crc16(&rtu);
            rtu.extend_from_slice(&crc.to_le_bytes());
            let via_rtu = ModbusRTUDecoder::new().decode_immediate(&rtu, Direction::Rx);
            let fields = |k: &[crate::decoders::prop_support::MsgKey]| k[0].3.clone();
            assert_eq!(
                fields(&keys(&msgs)),
                fields(&keys(&via_rtu)),
                "PDU {}",
                hex(&rtu)
            );
            assert_eq!(m.color, via_rtu[0].color);
        });
    }

    /// The LRC catches any single-byte change, so replacing one hex digit with
    /// a different one must decode as an LRC error.
    #[test]
    fn prop_ascii_changed_digit_is_detected() {
        check("prop_ascii_changed_digit_is_detected", 300, |rng| {
            let (unit, fc, data) = modbus_parts(rng);
            let mut wire = ascii_frame(rng, unit, fc, &data).into_bytes();
            let i = rng.range(1, wire.len() - 3); // a hex digit, not ':' or CRLF
            let old = (wire[i] as char).to_digit(16).unwrap();
            let new = (old + rng.range(1, 15) as u32) % 16;
            wire[i] = std::char::from_digit(new, 16).unwrap().to_ascii_uppercase() as u8;
            let msgs = ModbusASCIIDecoder::new().process(&wire, Direction::Rx);
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].color, MessageColor::Red, "{}", hex(&wire));
        });
    }
}
