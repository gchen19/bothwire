//! Modbus ASCII transport over a `SerialSession`.
//!
//! Wire format: `: HH HH … HH \r \n` where each `HH` is the upper-case
//! hex encoding of one byte (unit ID, function code, data bytes, LRC).
//! Unlike RTU's inter-frame silence gap, ASCII frames are delimited by
//! the CRLF terminator, so no framing-delay heuristic is needed.
//!
//! Ported from `legacy/swift/Binate/Models/ModbusTransport.swift` (`ModbusSerialASCIITransport`).

use crate::decoders::modbus_pdu;
use crate::modbus::transport::{
    FrameObserver, ModbusResponse, ModbusTransport, ModbusTransportError, BROADCAST_TURNAROUND,
};
use crate::serial::SerialSession;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Modbus ASCII transport.
///
/// Owns the reader callback on its `SerialSession` (installed on first
/// `send_request`). Assumes a dedicated serial port for the Modbus client —
/// same ownership model as `SerialRTUTransport`.
pub struct SerialASCIITransport {
    session: Arc<SerialSession>,
    rx_buffer: Arc<Mutex<Vec<u8>>>,
    reader_started: bool,
    on_sent: Option<FrameObserver>,
    on_received: Option<FrameObserver>,
}

impl SerialASCIITransport {
    pub fn new(session: Arc<SerialSession>) -> Self {
        Self {
            session,
            rx_buffer: Arc::new(Mutex::new(Vec::new())),
            reader_started: false,
            on_sent: None,
            on_received: None,
        }
    }

    fn ensure_reader(&mut self) {
        if self.reader_started {
            return;
        }
        let buf = self.rx_buffer.clone();
        self.session.start_reader(move |data| {
            buf.lock().unwrap().extend_from_slice(data);
        });
        self.reader_started = true;
    }
}

/// Upper-case hex-encode a byte slice (each byte → two ASCII chars).
fn hex_encode_upper(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push_str(&format!("{:02X}", b));
    }
    s
}

/// Hex-decode a string of `2N` upper/lower case hex chars. Returns `None` on
/// odd length or any non-hex character. An empty string returns `Some(vec![])`.
fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_nibble(bytes[i])?;
        let lo = hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The wire form of one ASCII frame: `:<HEX(unit_id, fc, data, lrc)>\r\n`.
fn encode_frame(unit_id: u8, function_code: u8, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(3 + data.len());
    payload.push(unit_id);
    payload.push(function_code);
    payload.extend_from_slice(data);
    let lrc = modbus_pdu::lrc(&payload);
    payload.push(lrc);
    format!(":{}\r\n", hex_encode_upper(&payload)).into_bytes()
}

/// Decode a frame line as [`find_complete_frame`] returns it (`:` then hex,
/// whitespace trimmed): strip the `:`, hex-decode, split off and verify the LRC.
fn decode_frame(line: &str) -> Result<ModbusResponse, ModbusTransportError> {
    let hex_part = line
        .strip_prefix(':')
        .ok_or(ModbusTransportError::InvalidResponse)?;
    let bytes = hex_decode(hex_part).ok_or(ModbusTransportError::InvalidResponse)?;
    // Need at least unit_id + fc + lrc.
    if bytes.len() < 3 {
        return Err(ModbusTransportError::FrameTooShort(bytes.len()));
    }

    let received_lrc = *bytes.last().unwrap();
    let body = &bytes[..bytes.len() - 1];
    let computed_lrc = modbus_pdu::lrc(body);
    if received_lrc != computed_lrc {
        return Err(ModbusTransportError::LrcError {
            expected: computed_lrc,
            received: received_lrc,
        });
    }

    Ok(ModbusResponse {
        unit_id: bytes[0],
        function_code: bytes[1],
        data: bytes[2..bytes.len() - 1].to_vec(),
    })
}

/// Scan `buf` for a completed frame line: the first newline-terminated line
/// whose content (after stripping whitespace) starts with `:` and is at least
/// 5 chars long. Returns the trimmed frame string if found, else `None`.
///
/// Note: the buffer is *not* drained here — the next `send_request` clears it
/// before the new request, so leaving it around for the duration of this call
/// is fine and mirrors the Swift implementation's re-scan-on-each-chunk shape.
fn find_complete_frame(buf: &[u8]) -> Option<String> {
    // Only lines that have their newline. Splitting the whole buffer also
    // yielded the unterminated tail, so once any earlier line had ended (a
    // stray CRLF, a noise line) a response still arriving was taken as a
    // complete frame, cut short — an LRC error or a bogus decode (gh #317).
    let end = buf.iter().rposition(|&b| b == b'\n')?;
    let text = String::from_utf8_lossy(&buf[..end]);
    for line in text.split('\n') {
        let trimmed = line.trim_matches(|c: char| c.is_whitespace());
        if trimmed.starts_with(':') && trimmed.len() >= 5 {
            return Some(trimmed.to_string());
        }
    }
    None
}

impl ModbusTransport for SerialASCIITransport {
    fn send_request(
        &mut self,
        unit_id: u8,
        function_code: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<ModbusResponse, ModbusTransportError> {
        if !self.session.is_connected() {
            return Err(ModbusTransportError::NotConnected);
        }

        self.ensure_reader();

        // Discard any stale bytes before the request.
        self.rx_buffer.lock().unwrap().clear();

        // Build the ASCII frame: `:<hex(unit_id, fc, data, lrc)>\r\n`
        let frame_bytes = encode_frame(unit_id, function_code, data);

        self.session
            .write(&frame_bytes)
            .map_err(ModbusTransportError::SendFailed)?;
        if let Some(cb) = &self.on_sent {
            cb(&frame_bytes);
        }

        // Wait for a CRLF-terminated line beginning with ':'. Poll the buffer
        // on a 1ms cadence; bail on `timeout`.
        let deadline = Instant::now() + timeout;
        let frame_line = loop {
            if Instant::now() >= deadline {
                let stale: Vec<u8> = std::mem::take(&mut *self.rx_buffer.lock().unwrap());
                if !stale.is_empty() {
                    if let Some(cb) = &self.on_received {
                        cb(&stale);
                    }
                }
                return Err(ModbusTransportError::Timeout);
            }

            let snapshot = { self.rx_buffer.lock().unwrap().clone() };
            if let Some(line) = find_complete_frame(&snapshot) {
                break line;
            }

            std::thread::sleep(Duration::from_millis(1));
        };

        if let Some(cb) = &self.on_received {
            cb(frame_line.as_bytes());
        }

        decode_frame(&frame_line)
    }

    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError> {
        if !self.session.is_connected() {
            return Err(ModbusTransportError::NotConnected);
        }

        // Broadcast frame: `:<hex(0, fc, data, lrc)>\r\n`. Write and return —
        // a broadcast expects no reply.
        let frame_bytes = encode_frame(0, function_code, data);

        self.session
            .write(&frame_bytes)
            .map_err(ModbusTransportError::SendFailed)?;
        if let Some(cb) = &self.on_sent {
            cb(&frame_bytes);
        }

        // Broadcast turnaround, then discard any non-conformant echo.
        std::thread::sleep(BROADCAST_TURNAROUND);
        self.rx_buffer.lock().unwrap().clear();
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.session.is_connected()
    }

    fn set_on_frame_sent(&mut self, observer: Option<FrameObserver>) {
        self.on_sent = observer;
    }

    fn set_on_frame_received(&mut self, observer: Option<FrameObserver>) {
        self.on_received = observer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hex_encode_upper_basic() {
        assert_eq!(hex_encode_upper(&[0x00]), "00");
        assert_eq!(hex_encode_upper(&[0xFF]), "FF");
        assert_eq!(hex_encode_upper(&[0x11, 0x03, 0x00, 0x6B]), "1103006B");
        assert_eq!(hex_encode_upper(&[]), "");
    }

    #[test]
    fn test_hex_decode_basic() {
        assert_eq!(hex_decode("00"), Some(vec![0x00]));
        assert_eq!(hex_decode("FF"), Some(vec![0xFF]));
        assert_eq!(hex_decode("ff"), Some(vec![0xFF]));
        assert_eq!(hex_decode("1103006B"), Some(vec![0x11, 0x03, 0x00, 0x6B]));
        assert_eq!(hex_decode(""), Some(vec![]));
    }

    #[test]
    fn test_hex_decode_rejects_odd_length() {
        assert_eq!(hex_decode("A"), None);
        assert_eq!(hex_decode("ABC"), None);
    }

    #[test]
    fn test_hex_decode_rejects_non_hex() {
        assert_eq!(hex_decode("ZZ"), None);
        assert_eq!(hex_decode("1G"), None);
        assert_eq!(hex_decode("0x"), None);
    }

    #[test]
    fn test_find_complete_frame_plain() {
        let buf = b":0103020064B6\r\n";
        assert_eq!(find_complete_frame(buf), Some(":0103020064B6".to_string()));
    }

    #[test]
    fn test_find_complete_frame_skips_garbage_lines() {
        // Noisy bus: random line before the valid frame.
        let buf = b"noise\n:0103020064B6\r\n";
        assert_eq!(find_complete_frame(buf), Some(":0103020064B6".to_string()));
    }

    #[test]
    fn test_find_complete_frame_incomplete_returns_none() {
        assert_eq!(find_complete_frame(b":0103"), None); // no newline yet
    }

    #[test]
    fn test_find_complete_frame_newline_without_colon_returns_none() {
        assert_eq!(find_complete_frame(b"noise\n"), None);
    }

    #[test]
    fn test_find_complete_frame_too_short_returns_none() {
        // `:XX` (4 chars) is under the minimum length heuristic of 5.
        assert_eq!(find_complete_frame(b":AB\r\n"), None);
    }

    // PTY-backed loopback tests — mirror the RTU tests' pattern.
    #[cfg(target_os = "linux")]
    mod pty_tests {
        use super::super::*;
        use crate::serial::{SerialConfig, SerialSession};
        use std::io::{Read, Write};
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::sync::{Arc, Mutex};

        fn create_pty_pair() -> (std::fs::File, String) {
            use std::ffi::CStr;
            unsafe {
                let mut master: libc::c_int = 0;
                let mut slave: libc::c_int = 0;
                let mut name_buf = [0u8; 256];
                let ret = libc::openpty(
                    &mut master,
                    &mut slave,
                    name_buf.as_mut_ptr() as *mut libc::c_char,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                assert_eq!(ret, 0, "openpty failed");
                let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
                    .to_str()
                    .unwrap()
                    .to_string();
                libc::close(slave);
                let master_file = std::fs::File::from_raw_fd(master);

                let flags = libc::fcntl(master_file.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(
                    master_file.as_raw_fd(),
                    libc::F_SETFL,
                    flags | libc::O_NONBLOCK,
                );

                (master_file, slave_name)
            }
        }

        fn open_session(slave_path: &str) -> Arc<SerialSession> {
            let cfg = SerialConfig::default();
            Arc::new(SerialSession::open(slave_path, &cfg).unwrap())
        }

        fn drain_master(master: &mut std::fs::File, want: usize, timeout: Duration) -> Vec<u8> {
            let deadline = Instant::now() + timeout;
            let mut got = Vec::new();
            let mut buf = [0u8; 256];
            while Instant::now() < deadline && got.len() < want {
                match master.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                    _ => std::thread::sleep(Duration::from_millis(1)),
                }
            }
            got
        }

        /// Build a valid ASCII response frame for the given payload.
        fn build_ascii_frame(unit_id: u8, fc: u8, data: &[u8]) -> Vec<u8> {
            let mut payload = vec![unit_id, fc];
            payload.extend_from_slice(data);
            let lrc = crate::decoders::modbus_pdu::lrc(&payload);
            payload.push(lrc);
            let hex = super::hex_encode_upper(&payload);
            format!(":{}\r\n", hex).into_bytes()
        }

        #[test]
        fn test_ascii_request_response_roundtrip() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialASCIITransport::new(session.clone());

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x11,
                    0x03,
                    &[0x00, 0x6B, 0x00, 0x03],
                    Duration::from_secs(2),
                )
            });

            // Expected request on the wire:
            //   ":" + hex(unit=11, fc=03, data=00 6B 00 03, lrc) + "\r\n"
            let expected_req = build_ascii_frame(0x11, 0x03, &[0x00, 0x6B, 0x00, 0x03]);
            let got = drain_master(&mut master, expected_req.len(), Duration::from_secs(2));
            assert_eq!(got, expected_req, "request frame mismatch");

            // Server reply: byte_count=6 + three register values.
            let resp_payload = vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64];
            let resp = build_ascii_frame(0x11, 0x03, &resp_payload);
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            let result = t.join().unwrap().expect("request should succeed");
            assert_eq!(result.unit_id, 0x11);
            assert_eq!(result.function_code, 0x03);
            assert_eq!(result.data, resp_payload);

            session.close();
        }

        #[test]
        fn test_ascii_lrc_error() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialASCIITransport::new(session.clone());

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_secs(2),
                )
            });

            drain_master(&mut master, 17, Duration::from_secs(2));

            // Hand-craft a frame with a bad LRC (flip the last byte).
            let mut bad = build_ascii_frame(0x01, 0x03, &[0x02, 0x00, 0x2A]);
            // Corrupt one of the hex LRC chars (the pair right before \r).
            // Frame layout: ":" + hex + "\r\n"  → LRC is the 2 hex chars
            // immediately before the \r.
            let cr_pos = bad.iter().position(|&b| b == b'\r').unwrap();
            bad[cr_pos - 1] = if bad[cr_pos - 1] == b'0' { b'1' } else { b'0' };
            master.write_all(&bad).unwrap();
            master.flush().unwrap();

            let err = t.join().unwrap().expect_err("should be LRC error");
            match err {
                ModbusTransportError::LrcError { .. } => {}
                other => panic!("unexpected error: {:?}", other),
            }

            session.close();
        }

        #[test]
        fn test_ascii_timeout() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialASCIITransport::new(session.clone());

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_millis(200),
                )
            });

            // Drain the request but never reply.
            drain_master(&mut master, 17, Duration::from_secs(1));

            let err = t.join().unwrap().expect_err("should time out");
            assert_eq!(err, ModbusTransportError::Timeout);

            session.close();
        }

        #[test]
        fn test_ascii_invalid_response_non_colon_prefix() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialASCIITransport::new(session.clone());

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_millis(300),
                )
            });

            drain_master(&mut master, 17, Duration::from_secs(1));

            // Send a newline-terminated line that does NOT start with ':'.
            // find_complete_frame will skip it; transport will time out.
            master.write_all(b"not-a-modbus-ascii-frame\r\n").unwrap();
            master.flush().unwrap();

            let err = t.join().unwrap().expect_err("should time out");
            assert_eq!(err, ModbusTransportError::Timeout);

            session.close();
        }

        #[test]
        fn test_ascii_not_connected() {
            let (_master, slave) = create_pty_pair();
            let session = open_session(&slave);
            session.close();

            let mut transport = SerialASCIITransport::new(session.clone());
            let err = transport
                .send_request(0x01, 0x03, &[], Duration::from_secs(1))
                .expect_err("should be NotConnected");
            assert_eq!(err, ModbusTransportError::NotConnected);
        }

        #[test]
        fn test_ascii_frame_observers_fire() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialASCIITransport::new(session.clone());

            let sent_frames = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
            let recv_frames = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
            {
                let sf = sent_frames.clone();
                transport.set_on_frame_sent(Some(Box::new(move |b| {
                    sf.lock().unwrap().push(b.to_vec());
                })));
                let rf = recv_frames.clone();
                transport.set_on_frame_received(Some(Box::new(move |b| {
                    rf.lock().unwrap().push(b.to_vec());
                })));
            }

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_secs(2),
                )
            });

            let expected_req = build_ascii_frame(0x01, 0x03, &[0x00, 0x00, 0x00, 0x01]);
            drain_master(&mut master, expected_req.len(), Duration::from_secs(2));

            let resp_payload = vec![0x02, 0x00, 0x2A];
            let resp = build_ascii_frame(0x01, 0x03, &resp_payload);
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            t.join().unwrap().unwrap();

            assert_eq!(sent_frames.lock().unwrap().len(), 1);
            assert_eq!(sent_frames.lock().unwrap()[0], expected_req);
            assert_eq!(recv_frames.lock().unwrap().len(), 1);
            // The received observer sees only the trimmed frame line
            // (`:...LRC`), not the trailing CRLF.
            let received = &recv_frames.lock().unwrap()[0];
            assert!(received.starts_with(b":"));
            assert!(!received.contains(&b'\r'));
            assert!(!received.contains(&b'\n'));

            session.close();
        }
    }
}

/// Property tests (gh #317): framing round-trips, and a partly received
/// response is never mistaken for a complete one.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::decoders::prop_support::modbus_parts;
    use crate::test_rng::{check, hex, Rng};

    /// Lines a noisy bus might carry ahead of the response: no `:` in them.
    fn noise_lines(rng: &mut Rng) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(3) {
            let n = rng.len_upto(20);
            let mut line = rng.bytes_biased(n, b"0123456789ABCDEF\r \xC3\xA9");
            line.retain(|&b| b != b':' && b != b'\n');
            out.extend(line);
            out.extend_from_slice(rng.pick(&[&b"\r\n"[..], b"\n"]));
        }
        out
    }

    /// What `prop_ascii_transport_prefix_never_yields_partial_frame` found.
    #[test]
    fn partial_frame_after_a_finished_line_is_not_complete() {
        assert_eq!(find_complete_frame(b"\r\n:0103020064"), None);
        assert_eq!(
            find_complete_frame(b"\r\n:0103020064B6\r\n"),
            Some(":0103020064B6".to_string())
        );
    }

    #[test]
    fn prop_ascii_transport_frame_roundtrip() {
        check("prop_ascii_transport_frame_roundtrip", 400, |rng| {
            let (unit, fc, data) = modbus_parts(rng);
            let mut buf = noise_lines(rng);
            buf.extend(encode_frame(unit, fc, &data));
            let n = rng.len_upto(10);
            buf.extend(rng.bytes(n)); // whatever follows
            let line =
                find_complete_frame(&buf).unwrap_or_else(|| panic!("no frame in {}", hex(&buf)));
            assert_eq!(
                decode_frame(&line),
                Ok(ModbusResponse {
                    unit_id: unit,
                    function_code: fc,
                    data
                }),
                "buffer: {}",
                hex(&buf)
            );
        });
    }

    /// `send_request` re-scans the RX buffer as bytes trickle in, so every
    /// prefix of the incoming stream is seen. A prefix must yield either no
    /// frame yet or the frame the whole stream yields — never a cut-off one.
    #[test]
    fn prop_ascii_transport_prefix_never_yields_partial_frame() {
        check(
            "prop_ascii_transport_prefix_never_yields_partial_frame",
            300,
            |rng| {
                let (unit, fc, data) = modbus_parts(rng);
                let mut buf = noise_lines(rng);
                buf.extend(encode_frame(unit, fc, &data));
                let full = find_complete_frame(&buf);
                assert!(full.is_some());
                for end in 0..=buf.len() {
                    let partial = find_complete_frame(&buf[..end]);
                    assert!(
                        partial.is_none() || partial == full,
                        "after {end} of {} bytes: {partial:?}, complete: {full:?}\n  stream: {}",
                        buf.len(),
                        hex(&buf)
                    );
                }
            },
        );
    }

    /// LRC catches any single changed byte, so changing one hex digit of a
    /// frame to a different digit must be rejected.
    #[test]
    fn prop_ascii_transport_changed_digit_is_rejected() {
        check(
            "prop_ascii_transport_changed_digit_is_rejected",
            300,
            |rng| {
                let (unit, fc, data) = modbus_parts(rng);
                let mut wire = encode_frame(unit, fc, &data);
                let i = rng.range(1, wire.len() - 3);
                let old = (wire[i] as char).to_digit(16).unwrap();
                let new = (old + rng.range(1, 15) as u32) % 16;
                wire[i] = std::char::from_digit(new, 16).unwrap().to_ascii_uppercase() as u8;
                let line = find_complete_frame(&wire).unwrap();
                assert!(
                    matches!(
                        decode_frame(&line),
                        Err(ModbusTransportError::LrcError { .. })
                    ),
                    "{}",
                    hex(&wire)
                );
            },
        );
    }

    #[test]
    fn prop_ascii_transport_arbitrary_bytes_never_panic() {
        check(
            "prop_ascii_transport_arbitrary_bytes_never_panic",
            400,
            |rng| {
                let len = rng.len_upto(200);
                let buf = rng.bytes_biased(len, b":0123456789abcdefABCDEF\r\n \xE2\x82\xAC");
                if let Some(line) = find_complete_frame(&buf) {
                    let _ = decode_frame(&line);
                }
                let _ = decode_frame(&String::from_utf8_lossy(&buf));
                let _ = hex_decode(&String::from_utf8_lossy(&buf));
            },
        );
    }
}
