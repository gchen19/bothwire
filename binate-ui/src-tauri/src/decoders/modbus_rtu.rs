use super::modbus_pdu;
use super::{now_millis, DecodedMessage, Direction, MessageColor, ProtocolDecoder};

/// Modbus RTU decoder — detects binary frames with CRC16 validation
pub struct ModbusRTUDecoder {
    buffer: Vec<u8>,
}

impl ModbusRTUDecoder {
    pub fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    /// Decode a complete frame immediately (no buffering/timeout).
    /// Used for testing and when frame boundaries are known.
    pub fn decode_immediate(&self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        if data.len() < 4 {
            return Vec::new(); // Minimum: unit(1) + FC(1) + CRC(2)
        }

        let unit_id = data[0];
        let function_code = data[1];
        let frame_without_crc = &data[..data.len() - 2];
        let received_crc =
            data[data.len() - 2] as u16 | (data[data.len() - 1] as u16) << 8;
        let computed_crc = modbus_pdu::crc16(frame_without_crc);

        let crc_valid = computed_crc == received_crc;
        let pdu_data = &data[2..data.len() - 2];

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

        let (summary, color) = if !crc_valid {
            (
                format!("[RTU] {} — CRC ERROR", fc_name),
                MessageColor::Red,
            )
        } else if is_exception {
            (
                format!("[RTU] {} {}", fc_name, role),
                MessageColor::Yellow,
            )
        } else if is_response {
            (
                format!("[RTU] {} {}", fc_name, role),
                MessageColor::Green,
            )
        } else {
            (
                format!("[RTU] {} {}", fc_name, role),
                MessageColor::Cyan,
            )
        };

        let fields = modbus_pdu::parse_pdu_fields(unit_id, function_code, pdu_data, is_response);

        let raw = data
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");

        vec![DecodedMessage {
            decoder_name: "Modbus RTU".to_string(),
            summary,
            raw,
            fields,
            direction,
            timestamp: now_millis(),
            color,
        }]
    }
}

impl ProtocolDecoder for ModbusRTUDecoder {
    fn name(&self) -> &str {
        "Modbus RTU"
    }

    fn id(&self) -> &str {
        "modbus-rtu"
    }

    fn process(&mut self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        self.buffer.extend_from_slice(data);

        // Try to decode the buffer as a complete frame
        // In real use, RTU framing uses inter-character timeout (3.5 char times)
        // For simplicity, we try to decode the entire buffer as one frame
        if self.buffer.len() >= 4 {
            let frame = self.buffer.clone();
            self.buffer.clear();
            return self.decode_immediate(&frame, direction);
        }

        Vec::new()
    }

    fn reset(&mut self) {
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_rtu_frame(data: &[u8]) -> Vec<u8> {
        let crc = modbus_pdu::crc16(data);
        let mut frame = data.to_vec();
        frame.push((crc & 0xFF) as u8);
        frame.push(((crc >> 8) & 0xFF) as u8);
        frame
    }

    #[test]
    fn test_rtu_valid_fc03_request() {
        let decoder = ModbusRTUDecoder::new();
        let frame = make_rtu_frame(&[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03]);
        let msgs = decoder.decode_immediate(&frame, Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Cyan);
        assert!(msgs[0].summary.contains("Read Holding Registers"));
        assert!(msgs[0].summary.contains("Request"));
        assert!(!msgs[0].summary.contains("CRC ERROR"));
    }

    #[test]
    fn test_rtu_valid_fc03_response() {
        let decoder = ModbusRTUDecoder::new();
        let frame = make_rtu_frame(&[0x01, 0x03, 0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66]);
        let msgs = decoder.decode_immediate(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Green);
        assert!(msgs[0].summary.contains("Response"));
        let reg_fields: Vec<_> = msgs[0]
            .fields
            .iter()
            .filter(|f| f.name.starts_with("Register"))
            .collect();
        assert_eq!(reg_fields.len(), 3);
    }

    #[test]
    fn test_rtu_exception_response() {
        let decoder = ModbusRTUDecoder::new();
        let frame = make_rtu_frame(&[0x01, 0x83, 0x02]);
        let msgs = decoder.decode_immediate(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Yellow);
        assert!(msgs[0].summary.contains("Exception"));
        let exc_field = msgs[0]
            .fields
            .iter()
            .find(|f| f.name == "Exception Code")
            .unwrap();
        assert!(exc_field.value.contains("Illegal Data Address"));
    }

    #[test]
    fn test_rtu_crc_error() {
        let decoder = ModbusRTUDecoder::new();
        let frame: [u8; 8] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03, 0xFF, 0xFF];
        let msgs = decoder.decode_immediate(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert!(msgs[0].summary.contains("CRC ERROR"));
    }

    #[test]
    fn test_rtu_incomplete_frame() {
        let decoder = ModbusRTUDecoder::new();
        let msgs = decoder.decode_immediate(&[0x01, 0x03, 0x00], Direction::Rx);
        assert_eq!(msgs.len(), 0);
    }

    #[test]
    fn test_rtu_two_frames_in_sequence() {
        let decoder = ModbusRTUDecoder::new();
        let frame1 = make_rtu_frame(&[0x01, 0x01, 0x00, 0x00, 0x00, 0x0A]);
        let frame2 = make_rtu_frame(&[0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]);
        let msgs1 = decoder.decode_immediate(&frame1, Direction::Tx);
        let msgs2 = decoder.decode_immediate(&frame2, Direction::Tx);
        assert_eq!(msgs1.len() + msgs2.len(), 2);
    }

    #[test]
    fn test_rtu_reset() {
        let mut decoder = ModbusRTUDecoder::new();
        decoder.process(&[0x01, 0x03], Direction::Rx);
        decoder.reset();
        let frame = make_rtu_frame(&[0x01, 0x01, 0x00, 0x00, 0x00, 0x0A]);
        let msgs = decoder.decode_immediate(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn test_fc_name_lookup() {
        assert_eq!(modbus_pdu::function_code_name(0x01), "Read Coils");
        assert_eq!(modbus_pdu::function_code_name(0x03), "Read Holding Registers");
        assert_eq!(modbus_pdu::function_code_name(0x05), "Write Single Coil");
        assert_eq!(modbus_pdu::function_code_name(0x10), "Write Multiple Registers");
    }
}
