//! PDU-level Modbus request dispatcher.
//!
//! Takes a raw PDU (`[fc][data...]`) and a reference to a `DataTable`,
//! returns a response PDU. Transport-agnostic — TCP (MBAP), RTU, ASCII,
//! and RTU-over-TCP all delegate to this, after stripping their
//! respective framing. Exception responses follow the Modbus spec: the
//! function code byte has bit 7 set, and the single-byte data field is
//! the exception code.
//!
//! Supported function codes: FC01, FC02, FC03, FC04, FC05, FC06, FC0F, FC10.
//! Every other function code produces exception 0x01 (Illegal Function).

use super::data_table::DataTable;

// Exception codes — Modbus spec §7.
pub const EXC_ILLEGAL_FUNCTION: u8 = 0x01;
pub const EXC_ILLEGAL_DATA_ADDRESS: u8 = 0x02;
pub const EXC_ILLEGAL_DATA_VALUE: u8 = 0x03;

/// Execute a request PDU against `table`, returning the response PDU.
/// Never panics — malformed inputs produce exception responses.
pub fn dispatch_pdu(table: &DataTable, request: &[u8]) -> Vec<u8> {
    if request.is_empty() {
        // Nothing to do — return an Illegal Function exception with FC 0.
        return exception_response(0x00, EXC_ILLEGAL_FUNCTION);
    }
    let fc = request[0];
    let data = &request[1..];

    match fc {
        0x01 => handle_read_bits(fc, data, |start, count| table.read_coils(start, count)),
        0x02 => handle_read_bits(fc, data, |start, count| table.read_discrete(start, count)),
        0x03 => handle_read_words(fc, data, |start, count| table.read_holding(start, count)),
        0x04 => handle_read_words(fc, data, |start, count| table.read_input(start, count)),
        0x05 => handle_write_single_coil(fc, data, table),
        0x06 => handle_write_single_register(fc, data, table),
        0x0F => handle_write_multiple_coils(fc, data, table),
        0x10 => handle_write_multiple_registers(fc, data, table),
        _ => exception_response(fc, EXC_ILLEGAL_FUNCTION),
    }
}

fn exception_response(fc: u8, exception_code: u8) -> Vec<u8> {
    vec![fc | 0x80, exception_code]
}

// ── FC01 / FC02 — read bits ─────────────────────────────────────────────────

fn handle_read_bits<F>(fc: u8, data: &[u8], read: F) -> Vec<u8>
where
    F: FnOnce(u16, u16) -> Option<Vec<bool>>,
{
    if data.len() != 4 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let (start, count) = parse_addr_quantity(data);
    // Spec limits: 1..=2000 bits per request.
    if count == 0 || count > 2000 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    match read(start, count) {
        Some(bits) => {
            let byte_count = (count as usize + 7) / 8;
            let mut response = Vec::with_capacity(2 + byte_count);
            response.push(fc);
            response.push(byte_count as u8);
            let mut packed = vec![0u8; byte_count];
            for (i, bit) in bits.iter().enumerate() {
                if *bit {
                    packed[i / 8] |= 1 << (i % 8);
                }
            }
            response.extend_from_slice(&packed);
            response
        }
        None => exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS),
    }
}

// ── FC03 / FC04 — read words ────────────────────────────────────────────────

fn handle_read_words<F>(fc: u8, data: &[u8], read: F) -> Vec<u8>
where
    F: FnOnce(u16, u16) -> Option<Vec<u16>>,
{
    if data.len() != 4 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let (start, count) = parse_addr_quantity(data);
    // Spec limits: 1..=125 registers per request.
    if count == 0 || count > 125 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    match read(start, count) {
        Some(words) => {
            let byte_count = (count as usize) * 2;
            let mut response = Vec::with_capacity(2 + byte_count);
            response.push(fc);
            response.push(byte_count as u8);
            for w in words {
                response.push((w >> 8) as u8);
                response.push((w & 0xFF) as u8);
            }
            response
        }
        None => exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS),
    }
}

// ── FC05 — write single coil ────────────────────────────────────────────────

fn handle_write_single_coil(fc: u8, data: &[u8], table: &DataTable) -> Vec<u8> {
    if data.len() != 4 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let address = u16::from_be_bytes([data[0], data[1]]);
    let value_field = u16::from_be_bytes([data[2], data[3]]);
    let value = match value_field {
        0xFF00 => true,
        0x0000 => false,
        _ => return exception_response(fc, EXC_ILLEGAL_DATA_VALUE),
    };
    if !table.write_coils(address, &[value]) {
        return exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS);
    }
    // Echo the request verbatim — spec requirement.
    let mut response = Vec::with_capacity(5);
    response.push(fc);
    response.extend_from_slice(data);
    response
}

// ── FC06 — write single register ────────────────────────────────────────────

fn handle_write_single_register(fc: u8, data: &[u8], table: &DataTable) -> Vec<u8> {
    if data.len() != 4 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let address = u16::from_be_bytes([data[0], data[1]]);
    let value = u16::from_be_bytes([data[2], data[3]]);
    if !table.write_holding(address, &[value]) {
        return exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS);
    }
    let mut response = Vec::with_capacity(5);
    response.push(fc);
    response.extend_from_slice(data);
    response
}

// ── FC0F — write multiple coils ─────────────────────────────────────────────

fn handle_write_multiple_coils(fc: u8, data: &[u8], table: &DataTable) -> Vec<u8> {
    if data.len() < 5 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let start = u16::from_be_bytes([data[0], data[1]]);
    let quantity = u16::from_be_bytes([data[2], data[3]]);
    let byte_count = data[4] as usize;

    // Spec limits: 1..=1968 coils per request.
    let expected_byte_count = (quantity as usize + 7) / 8;
    if quantity == 0
        || quantity > 1968
        || byte_count != expected_byte_count
        || data.len() != 5 + byte_count
    {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let packed = &data[5..5 + byte_count];
    let mut values = Vec::with_capacity(quantity as usize);
    for i in 0..(quantity as usize) {
        let byte = packed[i / 8];
        values.push(byte & (1 << (i % 8)) != 0);
    }
    if !table.write_coils(start, &values) {
        return exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS);
    }
    // Response is `[fc][start_hi][start_lo][qty_hi][qty_lo]`.
    vec![
        fc,
        data[0],
        data[1],
        data[2],
        data[3],
    ]
}

// ── FC10 — write multiple registers ─────────────────────────────────────────

fn handle_write_multiple_registers(fc: u8, data: &[u8], table: &DataTable) -> Vec<u8> {
    if data.len() < 5 {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let start = u16::from_be_bytes([data[0], data[1]]);
    let quantity = u16::from_be_bytes([data[2], data[3]]);
    let byte_count = data[4] as usize;

    // Spec limits: 1..=123 registers per request.
    let expected_byte_count = (quantity as usize) * 2;
    if quantity == 0
        || quantity > 123
        || byte_count != expected_byte_count
        || data.len() != 5 + byte_count
    {
        return exception_response(fc, EXC_ILLEGAL_DATA_VALUE);
    }
    let mut values = Vec::with_capacity(quantity as usize);
    for i in 0..(quantity as usize) {
        let hi = data[5 + i * 2];
        let lo = data[5 + i * 2 + 1];
        values.push(u16::from_be_bytes([hi, lo]));
    }
    if !table.write_holding(start, &values) {
        return exception_response(fc, EXC_ILLEGAL_DATA_ADDRESS);
    }
    vec![fc, data[0], data[1], data[2], data[3]]
}

fn parse_addr_quantity(data: &[u8]) -> (u16, u16) {
    (
        u16::from_be_bytes([data[0], data[1]]),
        u16::from_be_bytes([data[2], data[3]]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─── FC03 Read Holding Registers ────────────────────────────────────────

    #[test]
    fn fc03_read_returns_seeded_registers() {
        let t = DataTable::new();
        t.write_holding(100, &[0x1234, 0x5678, 0xAABB]);
        // Request: fc=03, start=0x0064, qty=0x0003
        let req = vec![0x03, 0x00, 0x64, 0x00, 0x03];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(
            resp,
            vec![0x03, 0x06, 0x12, 0x34, 0x56, 0x78, 0xAA, 0xBB]
        );
    }

    #[test]
    fn fc03_out_of_range_returns_illegal_address() {
        let t = DataTable::new();
        // start=0xFFFE, qty=0x0005 → overflows
        let req = vec![0x03, 0xFF, 0xFE, 0x00, 0x05];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x83, EXC_ILLEGAL_DATA_ADDRESS]);
    }

    #[test]
    fn fc03_zero_quantity_returns_illegal_data_value() {
        let t = DataTable::new();
        let req = vec![0x03, 0x00, 0x00, 0x00, 0x00];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x83, EXC_ILLEGAL_DATA_VALUE]);
    }

    #[test]
    fn fc03_quantity_above_125_returns_illegal_data_value() {
        let t = DataTable::new();
        let req = vec![0x03, 0x00, 0x00, 0x00, 0x7E]; // 126 regs
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x83, EXC_ILLEGAL_DATA_VALUE]);
    }

    #[test]
    fn fc03_truncated_request_returns_illegal_data_value() {
        let t = DataTable::new();
        let req = vec![0x03, 0x00]; // missing data
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x83, EXC_ILLEGAL_DATA_VALUE]);
    }

    // ─── FC04 Read Input Registers ──────────────────────────────────────────

    #[test]
    fn fc04_reads_input_registers_only() {
        let t = DataTable::new();
        t.seed_input(0, &[11, 22, 33]);
        t.write_holding(0, &[77, 88, 99]); // different values
        let req = vec![0x04, 0x00, 0x00, 0x00, 0x03];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(
            resp,
            vec![0x04, 0x06, 0x00, 0x0B, 0x00, 0x16, 0x00, 0x21]
        );
    }

    // ─── FC01 Read Coils ────────────────────────────────────────────────────

    #[test]
    fn fc01_packs_bits_into_bytes_lsb_first() {
        let t = DataTable::new();
        t.write_coils(
            0,
            &[true, false, true, true, false, false, true, false, true],
        );
        // Request 9 coils from address 0.
        let req = vec![0x01, 0x00, 0x00, 0x00, 0x09];
        let resp = dispatch_pdu(&t, &req);
        // 9 bits → 2 bytes. First byte: 0b01001101 = 0x4D. Second byte: 0x01.
        assert_eq!(resp, vec![0x01, 0x02, 0x4D, 0x01]);
    }

    #[test]
    fn fc01_quantity_above_2000_is_illegal_data_value() {
        let t = DataTable::new();
        let req = vec![0x01, 0x00, 0x00, 0x07, 0xD1]; // 2001
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x81, EXC_ILLEGAL_DATA_VALUE]);
    }

    // ─── FC02 Read Discrete Inputs ──────────────────────────────────────────

    #[test]
    fn fc02_reads_discrete_inputs_only() {
        let t = DataTable::new();
        t.seed_discrete(0, &[false, true, false, true]);
        t.write_coils(0, &[true, false, true, false]); // different bits
        let req = vec![0x02, 0x00, 0x00, 0x00, 0x04];
        let resp = dispatch_pdu(&t, &req);
        // 0b1010 = 0x0A.
        assert_eq!(resp, vec![0x02, 0x01, 0x0A]);
    }

    // ─── FC05 Write Single Coil ─────────────────────────────────────────────

    #[test]
    fn fc05_writes_coil_and_echoes_request() {
        let t = DataTable::new();
        // Write coil at 0x0042 → ON (0xFF00)
        let req = vec![0x05, 0x00, 0x42, 0xFF, 0x00];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, req);
        assert_eq!(t.read_coils(0x0042, 1).unwrap(), vec![true]);
    }

    #[test]
    fn fc05_rejects_invalid_value() {
        let t = DataTable::new();
        let req = vec![0x05, 0x00, 0x42, 0x12, 0x34];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x85, EXC_ILLEGAL_DATA_VALUE]);
    }

    // ─── FC06 Write Single Register ─────────────────────────────────────────

    #[test]
    fn fc06_writes_register_and_echoes_request() {
        let t = DataTable::new();
        let req = vec![0x06, 0x00, 0x10, 0xAB, 0xCD];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, req);
        assert_eq!(t.read_holding(0x0010, 1).unwrap(), vec![0xABCD]);
    }

    // ─── FC0F Write Multiple Coils ──────────────────────────────────────────

    #[test]
    fn fc0f_writes_packed_coils() {
        let t = DataTable::new();
        // Write 10 coils at address 0x0020 with pattern [T F T F T F T F T F]
        // Byte 0 (lsb=coil 0): 0b01010101 = 0x55. Byte 1: 0b00000001 = 0x01
        let req = vec![
            0x0F, 0x00, 0x20, 0x00, 0x0A, 0x02, 0x55, 0x01,
        ];
        let resp = dispatch_pdu(&t, &req);
        // Response echoes fc + start + quantity.
        assert_eq!(resp, vec![0x0F, 0x00, 0x20, 0x00, 0x0A]);
        assert_eq!(
            t.read_coils(0x0020, 10).unwrap(),
            vec![true, false, true, false, true, false, true, false, true, false]
        );
    }

    #[test]
    fn fc0f_mismatched_byte_count_is_illegal_data_value() {
        let t = DataTable::new();
        // Claim 10 coils (needs 2 bytes) but provide 3.
        let req = vec![0x0F, 0x00, 0x00, 0x00, 0x0A, 0x03, 0xFF, 0xFF, 0xFF];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x8F, EXC_ILLEGAL_DATA_VALUE]);
    }

    // ─── FC10 Write Multiple Registers ──────────────────────────────────────

    #[test]
    fn fc10_writes_registers_and_echoes_start_plus_quantity() {
        let t = DataTable::new();
        let req = vec![
            0x10, 0x00, 0x00, 0x00, 0x02, 0x04, 0x00, 0x01, 0x00, 0x02,
        ];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x10, 0x00, 0x00, 0x00, 0x02]);
        assert_eq!(t.read_holding(0, 2).unwrap(), vec![0x0001, 0x0002]);
    }

    #[test]
    fn fc10_out_of_range_returns_illegal_address() {
        let t = DataTable::new();
        // Write 2 registers starting at 0xFFFF → 0xFFFF + 2 overflows.
        let req = vec![
            0x10, 0xFF, 0xFF, 0x00, 0x02, 0x04, 0x00, 0x01, 0x00, 0x02,
        ];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x90, EXC_ILLEGAL_DATA_ADDRESS]);
    }

    #[test]
    fn fc10_quantity_above_123_is_illegal_data_value() {
        let t = DataTable::new();
        // Quantity 124, with 248 bytes of data.
        let mut req = vec![0x10, 0x00, 0x00, 0x00, 0x7C, 0xF8];
        req.extend(std::iter::repeat(0).take(248));
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x90, EXC_ILLEGAL_DATA_VALUE]);
    }

    // ─── Unsupported / malformed ────────────────────────────────────────────

    #[test]
    fn unsupported_fc_returns_illegal_function() {
        let t = DataTable::new();
        // FC07 Read Exception Status is not implemented by the simulator.
        let req = vec![0x07];
        let resp = dispatch_pdu(&t, &req);
        assert_eq!(resp, vec![0x87, EXC_ILLEGAL_FUNCTION]);
    }

    #[test]
    fn empty_pdu_returns_illegal_function_on_fc_zero() {
        let t = DataTable::new();
        let resp = dispatch_pdu(&t, &[]);
        assert_eq!(resp, vec![0x80, EXC_ILLEGAL_FUNCTION]);
    }
}
