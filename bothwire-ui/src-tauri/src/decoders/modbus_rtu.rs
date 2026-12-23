use super::modbus_pdu::{self, Roles};
use super::{
    now_millis, DecodedField, DecodedMessage, Direction, MessageColor, PerDirection,
    ProtocolDecoder,
};

/// The largest RTU frame: address + 253-byte PDU + CRC.
const MAX_FRAME: usize = 256;

/// While resynchronising, how many bytes may wait for a frame before the
/// oldest `MAX_FRAME` of them are reported as unframed and dropped. Two frames'
/// worth, so every frame that could start in the dropped part has been tried.
const RESYNC_WINDOW: usize = 2 * MAX_FRAME;

/// Modbus RTU decoder — a passive sniffer that frames by content.
///
/// RTU marks frame boundaries only by 3.5 characters of line silence, and the
/// decoder never sees timing: it gets whatever each serial read returned,
/// which at any baud can be part of a frame or several frames (gh #336). So it
/// buffers across reads and works out where each frame ends from its bytes:
///
/// - **In step** (at the start, and after every frame), the next byte begins a
///   frame. The function code gives the possible lengths — fixed for most
///   requests, from the byte count for most responses — and the shortest one
///   whose CRC checks is the frame.
/// - **Out of step** (no length checked out), the decoder takes the frame with
///   a known function code that *ends* first in the stream, wherever it
///   starts, and reports the bytes before it as one unframed message (a
///   damaged frame shows as a CRC error, as before). Ending first, rather than
///   starting first, means a stray header claiming a long frame cannot hold
///   up the real frames behind it.
/// - A function code with no length rule (diagnostics, vendor codes, or a
///   capture that started mid-frame) is taken in step at the shortest length
///   whose CRC checks, unless a known-code frame further on ends first.
///
/// Every decision depends only on the bytes up to the point it is made, so
/// the output is the same however the stream was split into reads. The cost
/// of having no timing: a frame is reported only once it is complete, a CRC
/// can (rarely, ~1 in 65 536 per candidate) check at a wrong length, and an
/// unknown function code is recognised only in step.
///
/// Sent and received bytes are framed apart, each with its own buffer and step.
/// They share only what tells requests from responses, see [`Roles`].
#[derive(Default)]
pub struct ModbusRTUDecoder {
    framers: PerDirection<Framer>,
    roles: Roles,
}

/// Finds the frames in the bytes of one direction.
struct Framer {
    buffer: Vec<u8>,
    /// `buffer[0]` is believed to start a frame.
    in_step: bool,
    /// While scanning for the first frame to end: every candidate ending at or
    /// before this offset in `buffer` has been checked and failed.
    checked_end: usize,
}

/// What the decoder found at the front of its buffer.
enum Scan {
    /// A frame of `len` bytes at `start`; any bytes before it are unframed.
    Frame {
        start: usize,
        len: usize,
    },
    /// Report the first `n` bytes as unframed and drop them.
    Unframed(usize),
    /// In step, no frame starts at `buffer[0]`: fall out of step.
    LostStep,
    NeedMore,
}

/// The lengths a frame starting at `frame[0]` can have, judged from its
/// function code and, where one is needed, a byte count inside `frame`.
enum Lengths {
    /// Shortest first; empty if no frame can start here.
    Known([Option<usize>; 2]),
    /// A byte count the length depends on has not arrived.
    NeedHeader,
    /// A function code this decoder has no length rule for.
    Unknown,
}

fn frame_lengths(frame: &[u8]) -> Lengths {
    let Some(&fc) = frame.get(1) else {
        return Lengths::NeedHeader;
    };
    let byte = |i: usize| frame.get(i).map(|&b| b as usize);
    let (a, b) = match fc {
        0x00 => (None, None), // not a function code
        // Exception response: unit + fc + exception code + CRC.
        fc if fc & 0x80 != 0 => (Some(5), None),
        // Read coils / discrete inputs / holding / input registers: an 8-byte
        // request, or a response of unit + fc + count + data + CRC.
        0x01..=0x04 => match byte(2) {
            Some(bc) => (Some(8), Some(5 + bc)),
            None => return Lengths::NeedHeader,
        },
        // Write single coil / register: request and echo are 8 bytes.
        0x05 | 0x06 => (Some(8), None),
        // Read exception status / report server id: a 4-byte request, or a
        // 5-byte / byte-counted response.
        0x07 => (Some(4), Some(5)),
        0x11 => match byte(2) {
            Some(bc) => (Some(4), Some(5 + bc)),
            None => return Lengths::NeedHeader,
        },
        // Write multiple coils / registers: an 8-byte response, or a request
        // of unit + fc + address + quantity + count + data + CRC.
        0x0F | 0x10 => match byte(6) {
            Some(bc) => (Some(8), Some(9 + bc)),
            None => return Lengths::NeedHeader,
        },
        // Mask write register: request and echo are 10 bytes.
        0x16 => (Some(10), None),
        _ => return Lengths::Unknown,
    };
    let fits = |l: Option<usize>| l.filter(|&l| l <= MAX_FRAME);
    let (a, b) = (fits(a), fits(b));
    Lengths::Known(match (a, b) {
        (Some(x), Some(y)) if y < x => [Some(y), Some(x)],
        (Some(x), Some(y)) if y == x => [Some(x), None],
        (None, y) => [y, None],
        (x, y) => [x, y],
    })
}

/// Appending the CRC (low byte first) to a message brings its Modbus CRC to
/// zero, so a frame checks out exactly when the CRC of all of it is zero.
fn crc_ok(frame: &[u8]) -> bool {
    frame.len() >= 4 && modbus_pdu::crc16(frame) == 0
}

impl Default for Framer {
    fn default() -> Self {
        Self {
            buffer: Vec::new(),
            in_step: true,
            checked_end: 0,
        }
    }
}

impl Framer {
    fn scan(&mut self) -> Scan {
        if self.in_step {
            self.scan_in_step()
        } else {
            self.scan_out_of_step()
        }
    }

    fn scan_in_step(&mut self) -> Scan {
        let buf = &self.buffer;
        if buf.len() < 4 {
            return Scan::NeedMore;
        }
        match frame_lengths(buf) {
            Lengths::NeedHeader => Scan::NeedMore,
            Lengths::Known(lengths) => {
                for len in lengths.into_iter().flatten() {
                    if buf.len() < len {
                        return Scan::NeedMore;
                    }
                    if crc_ok(&buf[..len]) {
                        return Scan::Frame { start: 0, len };
                    }
                }
                Scan::LostStep
            }
            Lengths::Unknown => match self.first_frame_to_end(true, MAX_FRAME) {
                Some(scan) => scan,
                None if self.buffer.len() >= MAX_FRAME => Scan::LostStep,
                None => Scan::NeedMore,
            },
        }
    }

    fn scan_out_of_step(&mut self) -> Scan {
        match self.first_frame_to_end(false, RESYNC_WINDOW) {
            Some(scan) => scan,
            None if self.buffer.len() >= RESYNC_WINDOW => Scan::Unframed(MAX_FRAME),
            None => Scan::NeedMore,
        }
    }

    /// The frame that ends first in `buffer[..limit]`, ties going to the one
    /// that starts first: a known-function-code frame anywhere, or, with
    /// `any_length_at_zero`, a frame of any length at offset 0.
    fn first_frame_to_end(&mut self, any_length_at_zero: bool, limit: usize) -> Option<Scan> {
        let limit = self.buffer.len().min(limit);
        for end in (self.checked_end + 1).max(4)..=limit {
            for start in 0..=end - 4 {
                let frame = &self.buffer[start..end];
                let ends_here = (start == 0 && any_length_at_zero)
                    || match frame_lengths(frame) {
                        Lengths::Known(lengths) => lengths.contains(&Some(frame.len())),
                        _ => false,
                    };
                if ends_here && crc_ok(frame) {
                    return Some(Scan::Frame {
                        start,
                        len: end - start,
                    });
                }
            }
            self.checked_end = end;
        }
        None
    }
}

impl ModbusRTUDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// A message for bytes that are not part of any frame: a damaged frame,
    /// line noise, or the tail of a frame the capture started in the middle
    /// of. Always red.
    fn unframed_message(&self, bytes: &[u8], direction: Direction) -> DecodedMessage {
        if bytes.len() >= 4 {
            let mut msg = self
                .decode_immediate(bytes, direction)
                .pop()
                .expect("decode_immediate decodes 4 or more bytes");
            if msg.color != MessageColor::Red {
                // Its CRC checks, but its length does not fit its function code.
                msg.summary = format!(
                    "[RTU] {} — BAD LENGTH",
                    modbus_pdu::function_code_name(bytes[1])
                );
                msg.color = MessageColor::Red;
            }
            return msg;
        }
        DecodedMessage {
            decoder_name: "Modbus RTU".to_string(),
            summary: "[RTU] Unframed bytes".to_string(),
            raw: spaced_hex(bytes),
            fields: vec![DecodedField {
                name: "Length".to_string(),
                value: format!("{} bytes", bytes.len()),
            }],
            direction,
            timestamp: now_millis(),
            color: MessageColor::Red,
        }
    }

    /// Decode a complete frame immediately (no buffering/timeout).
    /// Used for testing and when frame boundaries are known. Looks at this frame alone,
    /// not at who has asked before.
    pub fn decode_immediate(&self, data: &[u8], direction: Direction) -> Vec<DecodedMessage> {
        if data.len() < 4 {
            return Vec::new(); // Minimum: unit(1) + FC(1) + CRC(2)
        }
        let is_response = modbus_pdu::is_likely_response(data[1], &data[2..data.len() - 2]);
        vec![self.describe_frame(data, is_response, direction)]
    }

    /// The message for a frame of at least four bytes.
    fn describe_frame(
        &self,
        data: &[u8],
        is_response: bool,
        direction: Direction,
    ) -> DecodedMessage {
        let unit_id = data[0];
        let function_code = data[1];
        let frame_without_crc = &data[..data.len() - 2];
        let received_crc = data[data.len() - 2] as u16 | (data[data.len() - 1] as u16) << 8;
        let computed_crc = modbus_pdu::crc16(frame_without_crc);

        let crc_valid = computed_crc == received_crc;
        let pdu_data = &data[2..data.len() - 2];

        let is_exception = function_code & 0x80 != 0;

        let fc_name = modbus_pdu::function_code_name(function_code);
        let role = if is_exception {
            "Exception"
        } else if is_response {
            "Response"
        } else {
            "Request"
        };

        let (summary, color) = if !crc_valid {
            (format!("[RTU] {} — CRC ERROR", fc_name), MessageColor::Red)
        } else if is_exception {
            (format!("[RTU] {} {}", fc_name, role), MessageColor::Yellow)
        } else if is_response {
            (format!("[RTU] {} {}", fc_name, role), MessageColor::Green)
        } else {
            (format!("[RTU] {} {}", fc_name, role), MessageColor::Cyan)
        };

        let fields = modbus_pdu::parse_pdu_fields(unit_id, function_code, pdu_data, is_response);

        let raw = spaced_hex(data);

        DecodedMessage {
            decoder_name: "Modbus RTU".to_string(),
            summary,
            raw,
            fields,
            direction,
            timestamp: now_millis(),
            color,
        }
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
        // Taken out while its frames are described, and put back below.
        let mut framer = std::mem::take(self.framers.get_mut(direction));
        framer.buffer.extend_from_slice(data);
        let mut messages = Vec::new();
        loop {
            match framer.scan() {
                Scan::Frame { start, len } => {
                    if start > 0 {
                        messages.push(self.unframed_message(&framer.buffer[..start], direction));
                    }
                    let end = start + len;
                    let frame = &framer.buffer[start..end];
                    let is_response =
                        self.roles
                            .is_response(frame[1], &frame[2..len - 2], direction);
                    messages.push(self.describe_frame(frame, is_response, direction));
                    framer.buffer.drain(..end);
                    framer.in_step = true;
                    framer.checked_end = 0;
                }
                Scan::Unframed(n) => {
                    messages.push(self.unframed_message(&framer.buffer[..n], direction));
                    framer.buffer.drain(..n);
                    framer.checked_end = framer.checked_end.saturating_sub(n);
                }
                Scan::LostStep => {
                    framer.in_step = false;
                    framer.checked_end = 0;
                }
                Scan::NeedMore => break,
            }
        }
        *self.framers.get_mut(direction) = framer;
        messages
    }

    fn reset(&mut self) {
        *self = Self::new();
    }
}

fn spaced_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ")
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
        assert_eq!(
            modbus_pdu::function_code_name(0x03),
            "Read Holding Registers"
        );
        assert_eq!(modbus_pdu::function_code_name(0x05), "Write Single Coil");
        assert_eq!(
            modbus_pdu::function_code_name(0x10),
            "Write Multiple Registers"
        );
    }

    fn feed(decoder: &mut ModbusRTUDecoder, reads: &[&[u8]]) -> Vec<DecodedMessage> {
        reads
            .iter()
            .flat_map(|r| decoder.process(r, Direction::Rx))
            .collect()
    }

    /// The #336 repro: an 8-byte request split 4+4 used to decode as two CRC
    /// errors.
    #[test]
    fn test_rtu_frame_split_across_reads() {
        let frame = [0x01, 0x03, 0x00, 0x00, 0x00, 0x01, 0x84, 0x0A];
        let msgs = feed(&mut ModbusRTUDecoder::new(), &[&frame[..4], &frame[4..]]);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "[RTU] Read Holding Registers Request");
        assert_eq!(msgs[0].raw, "01 03 00 00 00 01 84 0A");
    }

    /// Request and response in one read come out as two frames.
    #[test]
    fn test_rtu_two_frames_in_one_read() {
        let mut wire = make_rtu_frame(&[0x11, 0x03, 0x00, 0x6B, 0x00, 0x01]);
        wire.extend(make_rtu_frame(&[0x11, 0x03, 0x02, 0x00, 0x2A]));
        let msgs = ModbusRTUDecoder::new().process(&wire, Direction::Rx);
        let summaries: Vec<_> = msgs.iter().map(|m| m.summary.as_str()).collect();
        assert_eq!(
            summaries,
            [
                "[RTU] Read Holding Registers Request",
                "[RTU] Read Holding Registers Response"
            ]
        );
    }

    /// A damaged frame is reported as a CRC error, and the decoder gets back in
    /// step on the next frame even though a byte inside the damage looks like
    /// the header of a 245-byte response.
    #[test]
    fn test_rtu_resyncs_after_a_damaged_frame() {
        let damaged = [0x11, 0x03, 0x03, 0xF0, 0x00, 0x02, 0xAB, 0xCD];
        let good = make_rtu_frame(&[0x11, 0x03, 0x02, 0x00, 0x2A]);
        let mut wire = damaged.to_vec();
        wire.extend(&good);
        let msgs = ModbusRTUDecoder::new().process(&wire, Direction::Rx);
        assert_eq!(msgs.len(), 2, "{msgs:?}");
        assert_eq!(msgs[0].raw, "11 03 03 F0 00 02 AB CD");
        assert!(msgs[0].summary.contains("CRC ERROR"));
        assert_eq!(msgs[0].color, MessageColor::Red);
        assert_eq!(msgs[1].summary, "[RTU] Read Holding Registers Response");
    }

    /// Stray bytes before a frame (a capture started mid-frame) are reported,
    /// not silently dropped, and do not cost the frame behind them.
    #[test]
    fn test_rtu_stray_bytes_before_a_frame() {
        let mut wire = vec![0x00, 0x2A];
        wire.extend(make_rtu_frame(&[0x01, 0x06, 0x00, 0x01, 0x00, 0x03]));
        let msgs = ModbusRTUDecoder::new().process(&wire, Direction::Rx);
        assert_eq!(msgs.len(), 2, "{msgs:?}");
        assert_eq!(msgs[0].summary, "[RTU] Unframed bytes");
        assert_eq!(msgs[0].raw, "00 2A");
        assert!(msgs[1].summary.starts_with("[RTU] Write Single Register"));
    }

    /// A function code with no length rule is framed by its CRC while in step.
    #[test]
    fn test_rtu_unknown_function_code_in_step() {
        let frame = make_rtu_frame(&[0x01, 0x41, 0xDE, 0xAD, 0xBE, 0xEF]);
        let msgs = feed(&mut ModbusRTUDecoder::new(), &[&frame[..3], &frame[3..]]);
        assert_eq!(msgs.len(), 1);
        assert!(
            !msgs[0].summary.contains("CRC ERROR"),
            "{}",
            msgs[0].summary
        );
    }

    /// A frame is reported only once complete: the first part is held.
    #[test]
    fn test_rtu_incomplete_frame_is_held() {
        let frame = make_rtu_frame(&[0x01, 0x10, 0x00, 0x01, 0x00, 0x02, 0x04, 1, 2, 3, 4]);
        let mut decoder = ModbusRTUDecoder::new();
        assert!(decoder.process(&frame[..10], Direction::Tx).is_empty());
        let msgs = decoder.process(&frame[10..], Direction::Tx);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].summary, "[RTU] Write Multiple Registers Request");
    }

    /// Decode `(data, direction)` frames in order; returns the summaries.
    fn exchange(frames: &[(&[u8], Direction)]) -> Vec<String> {
        let mut decoder = ModbusRTUDecoder::new();
        frames
            .iter()
            .flat_map(|(data, direction)| decoder.process(&make_rtu_frame(data), *direction))
            .map(|m| m.summary)
            .collect()
    }

    /// The answer to a single write is a copy of it. Which is which follows from who
    /// asks for everything else.
    #[test]
    fn test_rtu_the_echo_of_a_write_is_its_response() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let read: &[u8] = &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let request = "[RTU] Write Single Register Request";
        let response = "[RTU] Write Single Register Response";
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        // The answer first: the decoder was turned on just before it. The same write
        // again and again must not turn the two around.
        for (us, them) in [(tx, rx), (rx, tx)] {
            let got = exchange(&[
                (read, us),
                (write, them),
                (write, us),
                (write, them),
                (write, us),
                (write, them),
            ]);
            assert_eq!(got[1..], [response, request, response, request, response]);
        }
        for function_code in [0x05, 0x16] {
            let write = [0x01, function_code, 0x00, 0x04, 0x00, 0x00, 0x00, 0x25];
            let write = &write[..if function_code == 0x05 { 6 } else { 8 }];
            let got = exchange(&[(read, tx), (write, tx), (write, rx)]);
            assert!(got[1].ends_with("Request"), "{got:?}");
            assert!(got[2].ends_with("Response"), "{got:?}");
        }
    }

    /// Nothing but single writes, a tap that sees both ends in one direction, and an
    /// adapter that hears itself: the frames do not say who asks, so neither do we.
    #[test]
    fn test_rtu_a_write_counts_as_a_request_when_the_ends_are_not_known() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let read: &[u8] = &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let answer: &[u8] = &[0x01, 0x03, 0x02, 0x00, 0x2A];
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        for before in [
            &[][..],
            &[(read, rx), (answer, rx)],
            &[(answer, rx)],
            &[(read, tx), (read, rx), (answer, rx)],
        ] {
            let frames = [before, &[(write, rx), (write, tx), (write, rx)]].concat();
            let got = exchange(&frames);
            let written = &got[before.len()..];
            assert_eq!(written[0], "[RTU] Write Single Register Request");
            assert_eq!(written[2], "[RTU] Write Single Register Request");
        }
    }

    /// Every kind of request that cannot be a response tells who asks. A code the
    /// decoder does not know, here the echo of a diagnostics frame, does not.
    #[test]
    fn test_rtu_which_frames_tell_who_asks() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        let request = "[RTU] Write Single Register Request";
        let response = "[RTU] Write Single Register Response";
        let requests: [&[u8]; 7] = [
            &[0x01, 0x01, 0x00, 0x13, 0x00, 0x13],
            &[0x01, 0x02, 0x00, 0x13, 0x00, 0x13],
            &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03],
            &[0x01, 0x04, 0x00, 0x6B, 0x00, 0x03],
            &[0x01, 0x07],
            &[0x01, 0x0F, 0x00, 0x13, 0x00, 0x0A, 0x02, 0xCD, 0x01],
            &[0x01, 0x10, 0x00, 0x01, 0x00, 0x01, 0x02, 0x00, 0x0A],
        ];
        let diagnostics: &[u8] = &[0x01, 0x08, 0x00, 0x00, 0xA5, 0x37];
        for ask in requests {
            let got = exchange(&[(diagnostics, rx), (ask, tx), (write, tx), (write, rx)]);
            assert_eq!(got[2..], [request, response], "{got:?}");
        }
    }

    /// Two frames that say the wrong side asks: a response whose first eight bytes
    /// happen to be a whole request, and a real one from before the roles changed. A
    /// few exchanges later a write and its answer are told apart again. Until then both
    /// are requests, because the side that really asks has sent a clear request.
    #[test]
    fn test_rtu_who_asks_can_change() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let read: &[u8] = &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let answer: &[u8] = &[0x01, 0x03, 0x02, 0x00, 0x2A];
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        let misread: &[u8] = &[
            0x01, 0x03, 0x08, 0x01, 0x02, 0x03, 0x57, 0x0B, 0x11, 0x22, 0x33,
        ];
        let request = "[RTU] Write Single Register Request";
        let response = "[RTU] Write Single Register Response";
        for (before, us, them) in [
            (&[(read, tx), (misread, rx)][..], tx, rx),
            (&[(read, tx), (answer, rx)], rx, tx),
        ] {
            let mut decoder = ModbusRTUDecoder::new();
            let mut say = |data: &[u8], direction| -> String {
                let msgs = decoder.process(&make_rtu_frame(data), direction);
                msgs[0].summary.clone()
            };
            let first: Vec<_> = before.iter().map(|&(data, d)| say(data, d)).collect();
            if before[1].0 == misread {
                assert_eq!(first[1], "[RTU] Read Holding Registers Request");
            }
            let answers: Vec<_> = (0..12)
                .map(|_| {
                    say(read, us);
                    say(answer, them);
                    assert_eq!(say(write, us), request);
                    say(write, them)
                })
                .collect();
            assert_eq!(answers[0], request);
            assert_eq!(answers[11], response);
        }
    }

    /// Where one direction carries both ends, that does not wear off, even when some of
    /// the requests are lost.
    #[test]
    fn test_rtu_a_tap_stays_a_tap() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let read: &[u8] = &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let answer: &[u8] = &[0x01, 0x03, 0x02, 0x00, 0x2A];
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        let mut frames = vec![(read, tx)];
        for _ in 0..20 {
            frames.extend([(read, rx), (answer, rx), (answer, rx), (answer, rx)]);
        }
        frames.extend([(write, rx), (write, rx)]);
        let got = exchange(&frames);
        for written in &got[frames.len() - 2..] {
            assert_eq!(written, "[RTU] Write Single Register Request");
        }
    }

    /// Nor when the requests do not tell who asks and only their answers are clear: writes
    /// the device refuses, coils read from 0x0300, and another master's diagnostics.
    #[test]
    fn test_rtu_answers_on_the_side_of_their_requests_do_not_count() {
        let (tx, rx) = (Direction::Tx, Direction::Rx);
        let read: &[u8] = &[0x01, 0x03, 0x00, 0x6B, 0x00, 0x03];
        let answer: &[u8] = &[0x01, 0x03, 0x02, 0x00, 0x2A];
        let write: &[u8] = &[0x01, 0x06, 0x00, 0x01, 0x00, 0x03];
        let refused: &[u8] = &[0x01, 0x86, 0x02];
        let coils: &[u8] = &[0x01, 0x01, 0x03, 0x00, 0x00, 0x64];
        let coils_answer: &[u8] = &[0x01, 0x01, 0x0D, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let diagnostics: &[u8] = &[0x01, 0x08, 0x00, 0x00, 0xA5, 0x37];
        let diagnostics_refused: &[u8] = &[0x01, 0x88, 0x01];
        for round in [
            &[(write, tx), (write, rx), (refused, rx)][..],
            &[(coils, tx), (coils, rx), (coils_answer, rx)],
            &[(diagnostics, rx), (diagnostics_refused, rx)],
        ] {
            let mut frames = vec![(read, tx), (read, rx), (answer, rx)];
            for _ in 0..12 {
                frames.extend(round);
            }
            frames.extend([(write, rx), (write, rx)]);
            let got = exchange(&frames);
            assert_eq!(got.len(), frames.len());
            for (&(data, _), summary) in frames.iter().zip(&got) {
                if data == write || data == coils {
                    assert!(summary.ends_with("Request"), "{got:#?}");
                }
            }
        }
    }

    /// Seventeen to twenty-four coils come back as three bytes, which look like a
    /// request. After the request they are what they are.
    #[test]
    fn test_rtu_three_bytes_of_coils_are_a_response() {
        let ask: &[u8] = &[0x01, 0x01, 0x00, 0x13, 0x00, 0x13];
        let answer: &[u8] = &[0x01, 0x01, 0x03, 0xCD, 0x6B, 0x05];
        assert_eq!(
            exchange(&[(ask, Direction::Tx), (answer, Direction::Rx)]),
            ["[RTU] Read Coils Request", "[RTU] Read Coils Response"]
        );
    }

    /// Read Exception Status has no data in its request, one byte in its response.
    #[test]
    fn test_rtu_read_exception_status_request() {
        assert_eq!(
            exchange(&[
                (&[0x01, 0x07], Direction::Tx),
                (&[0x01, 0x07, 0x6D], Direction::Rx)
            ]),
            [
                "[RTU] Read Exception Status Request",
                "[RTU] Read Exception Status Response"
            ]
        );
    }

    #[test]
    fn test_rtu_reset_drops_a_partial_frame() {
        let frame = make_rtu_frame(&[0x01, 0x05, 0x00, 0x0A, 0xFF, 0x00]);
        let mut decoder = ModbusRTUDecoder::new();
        decoder.process(&[0x01, 0x03, 0x00], Direction::Rx);
        decoder.reset();
        let msgs = decoder.process(&frame, Direction::Rx);
        assert_eq!(msgs.len(), 1);
        assert!(!msgs[0].summary.contains("CRC ERROR"));
    }

    /// Traffic that is not Modbus at all is reported in bounded chunks, and the
    /// buffer never holds more than the resync window.
    #[test]
    fn test_rtu_non_modbus_traffic_stays_bounded() {
        let text = b"Hello from the console, this is not Modbus at all.\r\n".repeat(40);
        let mut decoder = ModbusRTUDecoder::new();
        let mut total = 0;
        for read in text.chunks(7) {
            for m in decoder.process(read, Direction::Rx) {
                assert_eq!(m.color, MessageColor::Red, "{}", m.summary);
                total += m.raw.split(' ').count();
            }
            assert!(decoder.framers.rx.buffer.len() < RESYNC_WINDOW);
        }
        assert_eq!(total + decoder.framers.rx.buffer.len(), text.len());
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::{
        assert_chunking_invariant, assert_survives, feed, keys, modbus_parts,
    };
    use crate::test_rng::{check, hex, Rng};

    fn rtu_frame(unit: u8, fc: u8, data: &[u8]) -> Vec<u8> {
        let mut frame = vec![unit, fc];
        frame.extend_from_slice(data);
        let crc = modbus_pdu::crc16(&frame);
        frame.push((crc & 0xFF) as u8);
        frame.push((crc >> 8) as u8);
        frame
    }

    fn frame(rng: &mut Rng) -> Vec<u8> {
        let (unit, fc, data) = modbus_parts(rng);
        let mut f = rtu_frame(unit, fc, &data);
        if rng.one_in(4) {
            rng.mutate(&mut f);
        }
        f
    }

    #[test]
    fn prop_rtu_arbitrary_bytes_never_panic() {
        check("prop_rtu_arbitrary_bytes_never_panic", 400, |rng| {
            let len = rng.len_upto(300);
            let input = rng.bytes(len);
            let _ = ModbusRTUDecoder::new().decode_immediate(&input, Direction::Rx);
            assert_survives(rng, &mut ModbusRTUDecoder::new(), &input);
        });
    }

    /// encode → decode: a frame built with the Modbus CRC decodes as valid, with
    /// exactly the PDU fields the shared parser gives for its parts.
    #[test]
    fn prop_rtu_frame_roundtrip() {
        check("prop_rtu_frame_roundtrip", 400, |rng| {
            let (unit, fc, data) = modbus_parts(rng);
            let wire = rtu_frame(unit, fc, &data);
            let msgs = ModbusRTUDecoder::new().decode_immediate(&wire, Direction::Rx);
            assert_eq!(msgs.len(), 1);
            let m = &msgs[0];
            assert!(
                !m.summary.contains("CRC ERROR"),
                "{} → {}",
                hex(&wire),
                m.summary
            );
            assert_ne!(m.color, MessageColor::Red);
            let spaced: Vec<String> = wire.iter().map(|b| format!("{b:02X}")).collect();
            assert_eq!(m.raw, spaced.join(" "));
            let want = modbus_pdu::parse_pdu_fields(
                unit,
                fc,
                &data,
                modbus_pdu::is_likely_response(fc, &data),
            );
            let got: Vec<_> = m.fields.iter().map(|f| (&f.name, &f.value)).collect();
            let want: Vec<_> = want.iter().map(|f| (&f.name, &f.value)).collect();
            assert_eq!(got, want, "frame: {}", hex(&wire));
        });
    }

    /// CRC-16 catches every single-bit error, so a one-bit flip anywhere in a
    /// frame must decode as a CRC error.
    #[test]
    fn prop_rtu_single_bit_error_is_detected() {
        check("prop_rtu_single_bit_error_is_detected", 300, |rng| {
            let (unit, fc, data) = modbus_parts(rng);
            let mut wire = rtu_frame(unit, fc, &data);
            let i = rng.below(wire.len());
            wire[i] ^= 1 << rng.below(8);
            let msgs = ModbusRTUDecoder::new().decode_immediate(&wire, Direction::Rx);
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].color, MessageColor::Red, "frame: {}", hex(&wire));
            assert!(msgs[0].summary.contains("CRC ERROR"));
        });
    }

    /// A frame as the spec defines it, valid CRC: a function code the decoder
    /// has a length rule for with data of that length (request or response
    /// form), or one it has no rule for with any data.
    fn spec_frame(rng: &mut Rng) -> Vec<u8> {
        fn counted(rng: &mut Rng, max: usize) -> Vec<u8> {
            let n = rng.len_upto(max);
            let mut d = vec![n as u8];
            d.extend(rng.bytes(n));
            d
        }
        let (fc, data) = match rng.below(10) {
            0 => (rng.range(0x01, 0x04) as u8, rng.bytes(4)),
            1 => (rng.range(0x01, 0x04) as u8, counted(rng, 251)),
            2 => (*rng.pick(&[0x05, 0x06]), rng.bytes(4)),
            3 => {
                let n = rng.below(2);
                (0x07, rng.bytes(n))
            }
            4 => (
                0x11,
                if rng.bool() {
                    Vec::new()
                } else {
                    counted(rng, 251)
                },
            ),
            5 => (*rng.pick(&[0x0F, 0x10]), rng.bytes(4)),
            6 => {
                let mut d = rng.bytes(4);
                d.extend(counted(rng, 247));
                (*rng.pick(&[0x0F, 0x10]), d)
            }
            7 => (0x16, rng.bytes(6)),
            8 => (0x80 | rng.range(0x01, 0x7F) as u8, vec![rng.byte()]),
            _ => {
                let fc = *rng.pick(&[0x08, 0x0B, 0x0C, 0x14, 0x17, 0x18, 0x2B, 0x41, 0x64]);
                let len = rng.len_upto(252);
                (fc, rng.bytes(len))
            }
        };
        rtu_frame(rng.byte(), fc, &data)
    }

    /// Without line timing a frame is ambiguous when a shorter prefix of it
    /// also carries a valid CRC (the decoder takes the prefix), or, for a
    /// function code with no length rule, when a frame inside it ends sooner
    /// with a valid CRC (the decoder takes that one). Each is about 1 in 65 536
    /// per candidate. Checked with the CRC-field comparison, independently of
    /// the decoder's own CRC test, over every slice.
    fn ambiguous(frame: &[u8]) -> bool {
        let known = !matches!(frame_lengths(frame), Lengths::Unknown);
        let crc_field_ok = |f: &[u8]| {
            let n = f.len();
            modbus_pdu::crc16(&f[..n - 2]) == u16::from_le_bytes([f[n - 2], f[n - 1]])
        };
        let starts = if known { 0..1 } else { 0..frame.len() };
        starts
            .flat_map(|s| (s + 4..frame.len()).map(move |e| (s, e)))
            .any(|(s, e)| crc_field_ok(&frame[s..e]))
    }

    fn spec_frames(rng: &mut Rng) -> Vec<Vec<u8>> {
        (0..rng.range(1, 6))
            .map(|_| spec_frame(rng))
            .filter(|f| !ambiguous(f))
            .collect()
    }

    /// When each read is exactly one well-formed frame, `process` decodes it
    /// in that read, as `decode_immediate` would.
    ///
    /// Before gh #336 this held for *any* read of four or more bytes, damaged
    /// or not, because `process` treated each read as one frame. That
    /// contract cannot coexist with chunking invariance: a frame truncated to
    /// `X` decodes as one CRC error, so `X` fed byte by byte must emit that
    /// error by its last byte, and then the complete frame `X ++ Y` fed byte
    /// by byte cannot decode as the one valid frame it is in one read.
    /// Damaged input is covered by the chunking property instead.
    #[test]
    fn prop_rtu_one_frame_per_read() {
        check("prop_rtu_one_frame_per_read", 300, |rng| {
            let mut decoder = ModbusRTUDecoder::new();
            for f in &spec_frames(rng) {
                assert!(decoder.framers.rx.buffer.is_empty());
                let got = keys(&decoder.process(f, Direction::Rx));
                let want = keys(&decoder.decode_immediate(f, Direction::Rx));
                assert_eq!(got, want, "frame: {}", hex(f));
            }
        });
    }

    /// Back-to-back well-formed frames decode one message each, whole and
    /// intact, however the stream is split into reads.
    #[test]
    fn prop_rtu_frames_decode_across_any_reads() {
        check("prop_rtu_frames_decode_across_any_reads", 300, |rng| {
            let frames = spec_frames(rng);
            let wire = frames.concat();
            let reads = rng.chunks(&wire);
            let want: Vec<_> = frames
                .iter()
                .flat_map(|f| keys(&ModbusRTUDecoder::new().decode_immediate(f, Direction::Rx)))
                .collect();
            let got = feed(&mut ModbusRTUDecoder::new(), &reads, Direction::Rx);
            assert_eq!(got, want, "wire: {}", hex(&wire));
        });
    }

    /// Any stream decodes the same in one read, byte by byte and in random
    /// reads (gh #336: a frame split across reads used to decode as CRC
    /// errors, since `process` took whatever had accumulated as one frame).
    #[test]
    fn prop_rtu_chunking_invariance() {
        check("prop_rtu_chunking_invariance", 300, |rng| {
            let mut input = Vec::new();
            for _ in 0..rng.range(1, 4) {
                input.extend(if rng.bool() {
                    frame(rng)
                } else {
                    spec_frame(rng)
                });
            }
            assert_chunking_invariant(rng, &input, Direction::Rx, &|| {
                Box::new(ModbusRTUDecoder::new())
            });
        });
    }

    /// Memory stays bounded and no byte is lost: whatever comes in, the buffer
    /// stays under the resync window, and every byte is either in a message or
    /// still buffered.
    #[test]
    fn prop_rtu_buffer_bounded_and_bytes_accounted() {
        check("prop_rtu_buffer_bounded_and_bytes_accounted", 200, |rng| {
            let mut input = Vec::new();
            for _ in 0..rng.range(1, 8) {
                match rng.below(3) {
                    0 => input.extend(frame(rng)),
                    1 => input.extend(spec_frame(rng)),
                    _ => {
                        let len = rng.len_upto(700);
                        input.extend(rng.bytes_biased(len, &[0x01, 0x03, 0x10, 0x83]));
                    }
                }
            }
            let mut decoder = ModbusRTUDecoder::new();
            let mut emitted = 0;
            for read in rng.chunks(&input) {
                for m in decoder.process(read, Direction::Rx) {
                    emitted += m.raw.split(' ').count();
                }
                assert!(
                    decoder.framers.rx.buffer.len() < RESYNC_WINDOW,
                    "{} buffered",
                    decoder.framers.rx.buffer.len()
                );
            }
            assert_eq!(
                emitted + decoder.framers.rx.buffer.len(),
                input.len(),
                "input: {}",
                hex(&input)
            );
        });
    }

    /// The decoder's zero-residue CRC test agrees with comparing the CRC field.
    #[test]
    fn prop_rtu_crc_residue_matches_crc_field() {
        check("prop_rtu_crc_residue_matches_crc_field", 400, |rng| {
            let mut f = if rng.bool() {
                spec_frame(rng)
            } else {
                let len = rng.len_upto(20);
                rng.bytes(len)
            };
            if rng.one_in(3) {
                rng.mutate(&mut f);
            }
            let by_field = f.len() >= 4 && {
                let n = f.len();
                modbus_pdu::crc16(&f[..n - 2]) == u16::from_le_bytes([f[n - 2], f[n - 1]])
            };
            assert_eq!(crc_ok(&f), by_field, "frame: {}", hex(&f));
        });
    }
}
