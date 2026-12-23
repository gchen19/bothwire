use super::{DecodedField, Direction, PerDirection};

/// Modbus CRC16: polynomial 0xA001, init 0xFFFF, reflected, little-endian result.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= byte as u16;
        for _ in 0..8 {
            if crc & 0x0001 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

/// Modbus ASCII LRC: two's complement of sum of bytes.
pub fn lrc(data: &[u8]) -> u8 {
    let mut sum: u8 = 0;
    for &byte in data {
        sum = sum.wrapping_add(byte);
    }
    (!sum).wrapping_add(1)
}

/// Function code name lookup
pub fn function_code_name(fc: u8) -> String {
    let base_fc = fc & 0x7F;
    let name = match base_fc {
        0x01 => "Read Coils",
        0x02 => "Read Discrete Inputs",
        0x03 => "Read Holding Registers",
        0x04 => "Read Input Registers",
        0x05 => "Write Single Coil",
        0x06 => "Write Single Register",
        0x07 => "Read Exception Status",
        0x0F => "Write Multiple Coils",
        0x10 => "Write Multiple Registers",
        _ => "",
    };

    if name.is_empty() {
        return format!("Unknown (0x{:02X})", fc);
    }

    if fc & 0x80 != 0 {
        format!("{} (Exception)", name)
    } else {
        name.to_string()
    }
}

/// Exception code name lookup
pub fn exception_code_name(code: u8) -> String {
    match code {
        0x01 => "Illegal Function".to_string(),
        0x02 => "Illegal Data Address".to_string(),
        0x03 => "Illegal Data Value".to_string(),
        0x04 => "Server Device Failure".to_string(),
        0x05 => "Acknowledge".to_string(),
        0x06 => "Server Device Busy".to_string(),
        0x08 => "Memory Parity Error".to_string(),
        0x0A => "Gateway Path Unavailable".to_string(),
        0x0B => "Gateway Target Device Failed to Respond".to_string(),
        _ => format!("Unknown (0x{:02X})", code),
    }
}

/// Determine if a PDU is likely a response based on function code and data length.
pub fn is_likely_response(function_code: u8, pdu_data: &[u8]) -> bool {
    // Exception responses are always responses
    if function_code & 0x80 != 0 {
        return true;
    }

    let base_fc = function_code & 0x7F;
    match base_fc {
        0x01..=0x04 => {
            if pdu_data.len() == 4 {
                return false; // request
            }
            if !pdu_data.is_empty() && pdu_data.len() >= 2 {
                let byte_count = pdu_data[0] as usize;
                if byte_count == pdu_data.len() - 1 {
                    return true;
                }
            }
            pdu_data.len() != 4
        }
        0x05 | 0x06 => false, // Request and response are identical echoes
        0x07 => !pdu_data.is_empty(), // The request is the function code alone
        0x0F | 0x10 => pdu_data.len() == 4, // Response is exactly 4 bytes
        _ => false,
    }
}

/// How many answers to the other direction take back that a direction asks.
const FORGET_AFTER: u8 = 8;

/// Which directions requests come in, learned from the frames that can only be one.
///
/// A direction asks from its first such frame until it has answered the other direction
/// [`FORGET_AFTER`] times without another. So a misread frame, or roles that change, need
/// not matter for the rest of the session. A response that follows a frame of its own
/// direction does not count: on a tap, or with an adapter that hears itself, that
/// direction carries the requests too.
///
/// Some frames fit both: the answer to a single write repeats it, and three bytes of
/// coils after their count look like an address and a quantity. Those are responses if
/// only the other direction has asked for anything. Otherwise they count as requests:
/// when nothing has told the two ends apart yet, on a tap, where both arrive in the same
/// direction, and with an adapter that hears itself.
///
/// While only the wrong direction counts as asking, after a misread frame or a change of
/// roles, such frames are labelled the wrong way round. A clear request ends that.
#[derive(Default)]
pub struct Roles {
    /// How many more responses until the direction no longer asks; 0 if it does not.
    asks: PerDirection<u8>,
    /// Where the last undamaged frame came from.
    last: Option<Direction>,
}

impl Roles {
    /// Whether an undamaged frame is a response.
    pub fn is_response(&mut self, function_code: u8, pdu_data: &[u8], from: Direction) -> bool {
        let to = match from {
            Direction::Tx => Direction::Rx,
            Direction::Rx => Direction::Tx,
        };
        let answers_other_side = self.last.replace(from) == Some(to);
        let fits_both = match function_code {
            0x05 | 0x06 | 0x16 => true,
            0x01 | 0x02 => pdu_data.len() == 4 && pdu_data[0] == 3,
            _ => false,
        };
        if fits_both {
            return *self.asks.get_mut(to) > 0 && *self.asks.get_mut(from) == 0;
        }
        let response = is_likely_response(function_code, pdu_data);
        let asks = self.asks.get_mut(from);
        if response {
            if answers_other_side {
                *asks = asks.saturating_sub(1);
            }
        } else if matches!(function_code, 0x01..=0x04 | 0x07 | 0x0F | 0x10) {
            // Of other codes nothing is known.
            *asks = FORGET_AFTER;
        }
        response
    }
}

/// Parse PDU fields into DecodedField array.
/// `pdu_data` is everything after unit ID and function code.
pub fn parse_pdu_fields(
    unit_id: u8,
    function_code: u8,
    pdu_data: &[u8],
    is_response: bool,
) -> Vec<DecodedField> {
    let mut fields = Vec::new();

    fields.push(DecodedField {
        name: "Unit ID".to_string(),
        value: format!("{} (0x{:02X})", unit_id, unit_id),
    });
    fields.push(DecodedField {
        name: "Function Code".to_string(),
        value: format!(
            "{} (0x{:02X})",
            function_code_name(function_code),
            function_code
        ),
    });

    // Exception response
    if function_code & 0x80 != 0 {
        if let Some(&exc_code) = pdu_data.first() {
            fields.push(DecodedField {
                name: "Exception Code".to_string(),
                value: format!("{} (0x{:02X})", exception_code_name(exc_code), exc_code),
            });
        }
        return fields;
    }

    let base_fc = function_code & 0x7F;
    match base_fc {
        0x01 | 0x02 => parse_read_coils_fields(pdu_data, is_response, &mut fields),
        0x03 | 0x04 => parse_read_registers_fields(pdu_data, is_response, &mut fields),
        0x05 => parse_write_single_coil_fields(pdu_data, &mut fields),
        0x06 => parse_write_single_register_fields(pdu_data, &mut fields),
        0x07 => {
            if is_response && !pdu_data.is_empty() {
                let binary = format!("{:08b}", pdu_data[0]);
                fields.push(DecodedField {
                    name: "Exception Status".to_string(),
                    value: format!("0b{} (0x{:02X})", binary, pdu_data[0]),
                });
            }
        }
        0x0F => parse_write_multiple_coils_fields(pdu_data, is_response, &mut fields),
        0x10 => parse_write_multiple_registers_fields(pdu_data, is_response, &mut fields),
        _ => {
            if !pdu_data.is_empty() {
                let hex_str: String = pdu_data
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect::<Vec<_>>()
                    .join(" ");
                fields.push(DecodedField {
                    name: "Data".to_string(),
                    value: hex_str,
                });
            }
        }
    }

    fields
}

fn parse_read_coils_fields(pdu_data: &[u8], is_response: bool, fields: &mut Vec<DecodedField>) {
    if !is_response && pdu_data.len() >= 4 {
        let start_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
        let quantity = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
        fields.push(DecodedField {
            name: "Start Address".to_string(),
            value: format!("{} (0x{:04X})", start_addr, start_addr),
        });
        fields.push(DecodedField {
            name: "Quantity".to_string(),
            value: format!("{}", quantity),
        });
    } else if is_response && !pdu_data.is_empty() {
        let byte_count = pdu_data[0];
        fields.push(DecodedField {
            name: "Byte Count".to_string(),
            value: format!("{}", byte_count),
        });
        if pdu_data.len() > 1 {
            let hex_str: String = pdu_data[1..]
                .iter()
                .map(|b| format!("{:02X}", b))
                .collect::<Vec<_>>()
                .join(" ");
            fields.push(DecodedField {
                name: "Status Bytes".to_string(),
                value: hex_str,
            });
        }
    }
}

fn parse_read_registers_fields(pdu_data: &[u8], is_response: bool, fields: &mut Vec<DecodedField>) {
    if !is_response && pdu_data.len() >= 4 {
        let start_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
        let quantity = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
        fields.push(DecodedField {
            name: "Start Address".to_string(),
            value: format!("{} (0x{:04X})", start_addr, start_addr),
        });
        fields.push(DecodedField {
            name: "Quantity".to_string(),
            value: format!("{}", quantity),
        });
    } else if is_response && !pdu_data.is_empty() {
        let byte_count = pdu_data[0];
        fields.push(DecodedField {
            name: "Byte Count".to_string(),
            value: format!("{}", byte_count),
        });
        if pdu_data.len() > 1 {
            let reg_data = &pdu_data[1..];
            let mut reg_index = 0;
            let mut offset = 0;
            while offset + 1 < reg_data.len() {
                let value = (reg_data[offset] as u16) << 8 | reg_data[offset + 1] as u16;
                fields.push(DecodedField {
                    name: format!("Register {}", reg_index),
                    value: format!("0x{:04X} ({})", value, value),
                });
                reg_index += 1;
                offset += 2;
            }
        }
    }
}

fn parse_write_single_coil_fields(pdu_data: &[u8], fields: &mut Vec<DecodedField>) {
    if pdu_data.len() < 4 {
        return;
    }
    let coil_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
    let value = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
    fields.push(DecodedField {
        name: "Coil Address".to_string(),
        value: format!("{} (0x{:04X})", coil_addr, coil_addr),
    });
    fields.push(DecodedField {
        name: "Value".to_string(),
        value: if value == 0xFF00 {
            "ON (0xFF00)".to_string()
        } else {
            "OFF (0x0000)".to_string()
        },
    });
}

fn parse_write_single_register_fields(pdu_data: &[u8], fields: &mut Vec<DecodedField>) {
    if pdu_data.len() < 4 {
        return;
    }
    let reg_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
    let value = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
    fields.push(DecodedField {
        name: "Register Address".to_string(),
        value: format!("{} (0x{:04X})", reg_addr, reg_addr),
    });
    fields.push(DecodedField {
        name: "Value".to_string(),
        value: format!("0x{:04X} ({})", value, value),
    });
}

fn parse_write_multiple_coils_fields(
    pdu_data: &[u8],
    is_response: bool,
    fields: &mut Vec<DecodedField>,
) {
    if pdu_data.len() < 4 {
        return;
    }
    let start_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
    let quantity = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
    fields.push(DecodedField {
        name: "Start Address".to_string(),
        value: format!("{} (0x{:04X})", start_addr, start_addr),
    });
    fields.push(DecodedField {
        name: "Quantity".to_string(),
        value: format!("{}", quantity),
    });

    if !is_response && pdu_data.len() > 4 {
        let byte_count = pdu_data[4];
        fields.push(DecodedField {
            name: "Byte Count".to_string(),
            value: format!("{}", byte_count),
        });
        if pdu_data.len() > 5 {
            let hex_str: String = pdu_data[5..]
                .iter()
                .map(|b| format!("{:02X}", b))
                .collect::<Vec<_>>()
                .join(" ");
            fields.push(DecodedField {
                name: "Coil Values".to_string(),
                value: hex_str,
            });
        }
    }
}

fn parse_write_multiple_registers_fields(
    pdu_data: &[u8],
    is_response: bool,
    fields: &mut Vec<DecodedField>,
) {
    if pdu_data.len() < 4 {
        return;
    }
    let start_addr = (pdu_data[0] as u16) << 8 | pdu_data[1] as u16;
    let quantity = (pdu_data[2] as u16) << 8 | pdu_data[3] as u16;
    fields.push(DecodedField {
        name: "Start Address".to_string(),
        value: format!("{} (0x{:04X})", start_addr, start_addr),
    });
    fields.push(DecodedField {
        name: "Quantity".to_string(),
        value: format!("{}", quantity),
    });

    if !is_response && pdu_data.len() > 4 {
        let byte_count = pdu_data[4];
        fields.push(DecodedField {
            name: "Byte Count".to_string(),
            value: format!("{}", byte_count),
        });
        if pdu_data.len() > 5 {
            let reg_data = &pdu_data[5..];
            let mut reg_index = 0;
            let mut offset = 0;
            while offset + 1 < reg_data.len() {
                let value = (reg_data[offset] as u16) << 8 | reg_data[offset + 1] as u16;
                fields.push(DecodedField {
                    name: format!("Register {}", reg_index),
                    value: format!("0x{:04X} ({})", value, value),
                });
                reg_index += 1;
                offset += 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // CRC16 tests
    #[test]
    fn test_crc16_known_vector() {
        let data: [u8; 6] = [0x11, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let crc = crc16(&data);
        assert_eq!(crc, 0x8776, "CRC16 should match Modbus spec example");
        let lo = (crc & 0xFF) as u8;
        let hi = ((crc >> 8) & 0xFF) as u8;
        assert_eq!(lo, 0x76);
        assert_eq!(hi, 0x87);
    }

    #[test]
    fn test_crc16_empty_data() {
        assert_eq!(crc16(&[]), 0xFFFF);
    }

    #[test]
    fn test_crc16_single_byte() {
        let crc = crc16(&[0x01]);
        assert_ne!(crc, 0xFFFF);
    }

    #[test]
    fn test_crc16_simple_request() {
        let data: [u8; 6] = [0x01, 0x01, 0x00, 0x00, 0x00, 0x0A];
        let crc = crc16(&data);
        let mut frame = data.to_vec();
        frame.push((crc & 0xFF) as u8);
        frame.push(((crc >> 8) & 0xFF) as u8);
        let check_crc = crc16(&frame[0..6]);
        let received_crc = frame[6] as u16 | (frame[7] as u16) << 8;
        assert_eq!(check_crc, received_crc);
    }

    // LRC tests
    #[test]
    fn test_lrc_known_vector() {
        let data: [u8; 6] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        assert_eq!(lrc(&data), 0x8E);
    }

    #[test]
    fn test_lrc_zero_data() {
        assert_eq!(lrc(&[0x00]), 0x00);
    }

    #[test]
    fn test_lrc_validation() {
        let data: [u8; 6] = [0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let l = lrc(&data);
        let mut sum: u8 = 0;
        for &b in &data {
            sum = sum.wrapping_add(b);
        }
        sum = sum.wrapping_add(l);
        assert_eq!(sum, 0);
    }

    // Function code name tests
    #[test]
    fn test_function_code_names() {
        assert_eq!(function_code_name(0x01), "Read Coils");
        assert_eq!(function_code_name(0x02), "Read Discrete Inputs");
        assert_eq!(function_code_name(0x03), "Read Holding Registers");
        assert_eq!(function_code_name(0x04), "Read Input Registers");
        assert_eq!(function_code_name(0x05), "Write Single Coil");
        assert_eq!(function_code_name(0x06), "Write Single Register");
        assert_eq!(function_code_name(0x07), "Read Exception Status");
        assert_eq!(function_code_name(0x0F), "Write Multiple Coils");
        assert_eq!(function_code_name(0x10), "Write Multiple Registers");
    }

    #[test]
    fn test_function_code_name_unknown() {
        let name = function_code_name(0x2B);
        assert!(name.contains("Unknown"));
        assert!(name.contains("0x2B"));
    }

    #[test]
    fn test_exception_function_code_name() {
        let name = function_code_name(0x83);
        assert!(name.contains("Read Holding Registers"));
        assert!(name.contains("Exception"));
    }

    // Exception code name tests
    #[test]
    fn test_exception_code_names() {
        assert_eq!(exception_code_name(0x01), "Illegal Function");
        assert_eq!(exception_code_name(0x02), "Illegal Data Address");
        assert_eq!(exception_code_name(0x03), "Illegal Data Value");
        assert_eq!(exception_code_name(0x04), "Server Device Failure");
    }

    #[test]
    fn test_exception_code_name_unknown() {
        let name = exception_code_name(0xFF);
        assert!(name.contains("Unknown"));
    }

    // PDU field parsing tests
    #[test]
    fn test_fc01_request_parsing() {
        let pdu_data: [u8; 4] = [0x00, 0x13, 0x00, 0x25];
        let fields = parse_pdu_fields(1, 0x01, &pdu_data, false);
        let start = fields.iter().find(|f| f.name == "Start Address").unwrap();
        assert!(start.value.contains("19"));
        let qty = fields.iter().find(|f| f.name == "Quantity").unwrap();
        assert!(qty.value.contains("37"));
    }

    #[test]
    fn test_fc01_response_parsing() {
        let pdu_data: [u8; 6] = [0x05, 0xCD, 0x6B, 0xB2, 0x0E, 0x1B];
        let fields = parse_pdu_fields(1, 0x01, &pdu_data, true);
        let bc = fields.iter().find(|f| f.name == "Byte Count").unwrap();
        assert!(bc.value.contains("5"));
        let status = fields.iter().find(|f| f.name == "Status Bytes");
        assert!(status.is_some());
    }

    #[test]
    fn test_fc03_request_parsing() {
        let pdu_data: [u8; 4] = [0x00, 0x6B, 0x00, 0x03];
        let fields = parse_pdu_fields(1, 0x03, &pdu_data, false);
        let start = fields.iter().find(|f| f.name == "Start Address").unwrap();
        assert!(start.value.contains("107"));
        let qty = fields.iter().find(|f| f.name == "Quantity").unwrap();
        assert!(qty.value.contains("3"));
    }

    #[test]
    fn test_fc03_response_parsing() {
        let pdu_data: [u8; 7] = [0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66];
        let fields = parse_pdu_fields(1, 0x03, &pdu_data, true);
        let bc = fields.iter().find(|f| f.name == "Byte Count").unwrap();
        assert!(bc.value.contains("6"));
        let reg_fields: Vec<_> = fields
            .iter()
            .filter(|f| f.name.starts_with("Register"))
            .collect();
        assert_eq!(reg_fields.len(), 3);
        assert!(reg_fields[0].value.contains("100"));
        assert!(reg_fields[1].value.contains("101"));
        assert!(reg_fields[2].value.contains("102"));
    }

    #[test]
    fn test_fc05_write_single_coil() {
        let pdu_on: [u8; 4] = [0x00, 0x0A, 0xFF, 0x00];
        let fields_on = parse_pdu_fields(1, 0x05, &pdu_on, false);
        let addr = fields_on.iter().find(|f| f.name == "Coil Address").unwrap();
        assert!(addr.value.contains("10"));
        let val = fields_on.iter().find(|f| f.name == "Value").unwrap();
        assert!(val.value.contains("ON"));

        let pdu_off: [u8; 4] = [0x00, 0x0A, 0x00, 0x00];
        let fields_off = parse_pdu_fields(1, 0x05, &pdu_off, false);
        let val_off = fields_off.iter().find(|f| f.name == "Value").unwrap();
        assert!(val_off.value.contains("OFF"));
    }

    #[test]
    fn test_fc06_write_single_register() {
        let pdu_data: [u8; 4] = [0x00, 0x01, 0x00, 0x03];
        let fields = parse_pdu_fields(1, 0x06, &pdu_data, false);
        let addr = fields
            .iter()
            .find(|f| f.name == "Register Address")
            .unwrap();
        assert!(addr.value.contains("1"));
        let val = fields.iter().find(|f| f.name == "Value").unwrap();
        assert!(val.value.contains("3"));
    }

    #[test]
    fn test_fc10_write_multiple_registers_request() {
        let pdu_data: [u8; 9] = [0x00, 0x01, 0x00, 0x02, 0x04, 0x00, 0x0A, 0x01, 0x02];
        let fields = parse_pdu_fields(1, 0x10, &pdu_data, false);
        let start = fields.iter().find(|f| f.name == "Start Address").unwrap();
        assert!(start.value.contains("1"));
        let qty = fields.iter().find(|f| f.name == "Quantity").unwrap();
        assert!(qty.value.contains("2"));
        let bc = fields.iter().find(|f| f.name == "Byte Count");
        assert!(bc.is_some());
        let reg_fields: Vec<_> = fields
            .iter()
            .filter(|f| f.name.starts_with("Register"))
            .collect();
        assert_eq!(reg_fields.len(), 2);
        assert!(reg_fields[0].value.contains("10"));
        assert!(reg_fields[1].value.contains("258"));
    }

    #[test]
    fn test_fc10_write_multiple_registers_response() {
        let pdu_data: [u8; 4] = [0x00, 0x01, 0x00, 0x02];
        let fields = parse_pdu_fields(1, 0x10, &pdu_data, true);
        let start = fields.iter().find(|f| f.name == "Start Address");
        assert!(start.is_some());
        let qty = fields.iter().find(|f| f.name == "Quantity");
        assert!(qty.is_some());
        let bc = fields.iter().find(|f| f.name == "Byte Count");
        assert!(bc.is_none());
    }

    #[test]
    fn test_exception_response_parsing() {
        let pdu_data: [u8; 1] = [0x02];
        let fields = parse_pdu_fields(1, 0x83, &pdu_data, true);
        let exc = fields.iter().find(|f| f.name == "Exception Code").unwrap();
        assert!(exc.value.contains("Illegal Data Address"));
    }

    // Request/response heuristic tests
    #[test]
    fn test_is_likely_response_fc03_request() {
        let pdu_data: [u8; 4] = [0x00, 0x6B, 0x00, 0x03];
        assert!(!is_likely_response(0x03, &pdu_data));
    }

    #[test]
    fn test_is_likely_response_fc03_response() {
        let pdu_data: [u8; 7] = [0x06, 0x00, 0x64, 0x00, 0x65, 0x00, 0x66];
        assert!(is_likely_response(0x03, &pdu_data));
    }

    #[test]
    fn test_is_likely_response_exception() {
        assert!(is_likely_response(0x83, &[0x02]));
    }

    #[test]
    fn test_is_likely_response_fc10_request() {
        let pdu_data: [u8; 9] = [0x00, 0x01, 0x00, 0x02, 0x04, 0x00, 0x0A, 0x01, 0x02];
        assert!(!is_likely_response(0x10, &pdu_data));
    }

    #[test]
    fn test_is_likely_response_fc10_response() {
        let pdu_data: [u8; 4] = [0x00, 0x01, 0x00, 0x02];
        assert!(is_likely_response(0x10, &pdu_data));
    }
}

/// Property tests (gh #317): CRC-16/MODBUS against an independent bit-serial
/// reference, the LRC's defining identity, and no panics from the PDU field
/// parsers on any function code / payload.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, reference_crc};

    #[test]
    fn prop_modbus_crc16_matches_reference() {
        check("prop_modbus_crc16_matches_reference", 300, |rng| {
            let len = rng.len_upto(300);
            let data = rng.bytes(len);
            let want = reference_crc(16, 0x8005, 0xFFFF, true, 0, &data) as u16;
            assert_eq!(crc16(&data), want, "data: {}", hex(&data));
        });
    }

    #[test]
    fn prop_modbus_crc16_residue_is_zero() {
        // Appending the CRC low byte first (the RTU wire order) gives a frame
        // whose CRC is zero — the identity an RTU receiver relies on.
        check("prop_modbus_crc16_residue_is_zero", 300, |rng| {
            let len = rng.len_upto(256);
            let mut frame = rng.bytes(len);
            let crc = crc16(&frame);
            frame.push((crc & 0xFF) as u8);
            frame.push((crc >> 8) as u8);
            assert_eq!(crc16(&frame), 0, "frame: {}", hex(&frame));
        });
    }

    #[test]
    fn prop_modbus_lrc_sums_to_zero() {
        check("prop_modbus_lrc_sums_to_zero", 300, |rng| {
            let len = rng.len_upto(256);
            let data = rng.bytes(len);
            let sum = data.iter().fold(0u32, |a, &b| a + b as u32);
            let l = lrc(&data);
            assert_eq!((sum + l as u32) % 256, 0, "data: {}", hex(&data));
        });
    }

    #[test]
    fn prop_modbus_pdu_parsers_never_panic() {
        const FCS: &[u8] = &[
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0F, 0x10, 0x81, 0x83, 0x90, 0x00, 0x2B,
            0x7F, 0xFF,
        ];
        check("prop_modbus_pdu_parsers_never_panic", 500, |rng| {
            let unit = rng.byte();
            let fc = if rng.bool() {
                *rng.pick(FCS)
            } else {
                rng.byte()
            };
            let len = rng.len_upto(260);
            let pdu = rng.bytes(len);
            let is_response = is_likely_response(fc, &pdu);
            for flag in [is_response, !is_response] {
                let fields = parse_pdu_fields(unit, fc, &pdu, flag);
                assert!(fields.len() >= 2, "unit/function fields always present");
            }
            let _ = function_code_name(fc);
            let _ = exception_code_name(rng.byte());
        });
    }
}
