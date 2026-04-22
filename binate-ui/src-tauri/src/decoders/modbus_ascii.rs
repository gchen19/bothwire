use super::modbus_pdu;
use super::{now_millis, DecodedMessage, Direction, MessageColor, ProtocolDecoder};

/// Modbus ASCII decoder — detects :XX...XX\r\n frames with LRC validation
pub struct ModbusASCIIDecoder {
    buffer: Vec<u8>,
}

impl ModbusASCIIDecoder {
    pub fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    fn decode_frame(&self, line: &str, direction: Direction) -> Option<DecodedMessage> {
        let trimmed = line.trim_end_matches(|c| c == '\r' || c == '\n');

        // Must start with ':'
        if !trimmed.starts_with(':') {
            return None;
        }

        let hex_str = &trimmed[1..];
        if hex_str.len() < 4 || hex_str.len() % 2 != 0 {
            return None;
        }

        // Parse hex bytes
        let bytes: Vec<u8> = match (0..hex_str.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex_str[i..i + 2], 16))
            .collect::<Result<Vec<u8>, _>>()
        {
            Ok(b) => b,
            Err(_) => return None,
        };

        if bytes.len() < 2 {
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
        let is_response = modbus_pdu::is_likely_response(function_code, pdu_data);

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
            (
                format!("[ASCII] {} {}", fc_name, role),
                MessageColor::Green,
            )
        } else {
            (
                format!("[ASCII] {} {}", fc_name, role),
                MessageColor::Cyan,
            )
        };

        let fields =
            modbus_pdu::parse_pdu_fields(unit_id, function_code, pdu_data, is_response);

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
        self.buffer.extend_from_slice(data);
        let mut messages = Vec::new();

        loop {
            // Find line ending
            let newline_pos = match self.buffer.iter().position(|&b| b == b'\n') {
                Some(p) => p,
                None => break,
            };

            let line_bytes: Vec<u8> = self.buffer.drain(..=newline_pos).collect();
            let line = String::from_utf8_lossy(&line_bytes).to_string();

            if let Some(msg) = self.decode_frame(&line, direction) {
                messages.push(msg);
            }
        }

        messages
    }

    fn reset(&mut self) {
        self.buffer.clear();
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
