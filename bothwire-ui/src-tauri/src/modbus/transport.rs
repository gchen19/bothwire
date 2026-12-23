//! Modbus transport layer — abstract trait plus Serial RTU implementation.
//!
//! Ported from `legacy/swift/Binate/Models/ModbusTransport.swift`. The Swift version uses
//! async/await with `CheckedContinuation`; the Rust version is synchronous and
//! polls the receive buffer with a framing-silence gap, matching Modbus RTU's
//! timer-based framing rules (≥3.5 character silence = frame boundary).

use crate::decoders::modbus_pdu;
use crate::serial::SerialSession;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Response from a Modbus transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModbusResponse {
    pub unit_id: u8,
    pub function_code: u8,
    pub data: Vec<u8>,
}

/// Errors that can occur during Modbus transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModbusTransportError {
    Timeout,
    CrcError { expected: u16, received: u16 },
    LrcError { expected: u8, received: u8 },
    FrameTooShort(usize),
    NotConnected,
    SendFailed(String),
    InvalidResponse,
    ConnectionLost,
}

impl fmt::Display for ModbusTransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => write!(f, "Response timeout"),
            Self::CrcError { expected, received } => {
                write!(
                    f,
                    "CRC error: expected 0x{:04X}, received 0x{:04X}",
                    expected, received
                )
            }
            Self::LrcError { expected, received } => {
                write!(
                    f,
                    "LRC error: expected 0x{:02X}, received 0x{:02X}",
                    expected, received
                )
            }
            Self::FrameTooShort(n) => write!(f, "Frame too short: {} bytes", n),
            Self::NotConnected => write!(f, "Transport not connected"),
            Self::SendFailed(msg) => write!(f, "Send failed: {}", msg),
            Self::InvalidResponse => write!(f, "Invalid response frame"),
            Self::ConnectionLost => write!(f, "Connection lost"),
        }
    }
}

impl std::error::Error for ModbusTransportError {}

/// A Modbus exception returned by a server device (function-code bit 7 set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModbusException {
    pub function_code: u8,
    pub exception_code: u8,
}

impl fmt::Display for ModbusException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fc_name = modbus_pdu::function_code_name(self.function_code & 0x7F);
        let ex_name = modbus_pdu::exception_code_name(self.exception_code);
        write!(
            f,
            "{}: {} (0x{:02X})",
            fc_name, ex_name, self.exception_code
        )
    }
}

impl std::error::Error for ModbusException {}

/// Observer for raw wire frames (for the Raw Frame Log UI).
pub type FrameObserver = Box<dyn Fn(&[u8]) + Send + Sync>;

/// Turnaround delay the master waits after a serial broadcast before issuing
/// the next request (Modbus over Serial Line spec §2.4.1). It gives every slave
/// time to apply the broadcast, and lets any bytes a non-conformant slave may
/// (wrongly) send back land so they can be discarded before the next request.
pub const BROADCAST_TURNAROUND: Duration = Duration::from_millis(100);

/// Abstract transport for Modbus requests.
pub trait ModbusTransport: Send {
    fn send_request(
        &mut self,
        unit_id: u8,
        function_code: u8,
        data: &[u8],
        timeout: Duration,
    ) -> Result<ModbusResponse, ModbusTransportError>;

    /// Send a broadcast request (unit id 0) and return **without** waiting for
    /// a response — Modbus servers do not reply to broadcasts. Used by write
    /// function codes; `function_code`/`data` are the same PDU bytes
    /// `send_request` would carry, with the unit id forced to 0.
    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError>;

    fn is_connected(&self) -> bool;

    fn set_on_frame_sent(&mut self, observer: Option<FrameObserver>);
    fn set_on_frame_received(&mut self, observer: Option<FrameObserver>);
}

/// Modbus RTU transport over a `SerialSession`.
///
/// Frame: `[unit_id(1)] [fc(1)] [data(N)] [crc_lo(1)] [crc_hi(1)]`
///
/// The transport owns its `SerialSession` (installs the reader callback at
/// first use — `SerialSession::start_reader` can only be called once). Assume
/// a dedicated serial port for the Modbus client.
pub struct SerialRTUTransport {
    session: Arc<SerialSession>,
    framing_delay: Duration,
    rx_buffer: Arc<Mutex<Vec<u8>>>,
    reader_started: bool,
    on_sent: Option<FrameObserver>,
    on_received: Option<FrameObserver>,
}

impl SerialRTUTransport {
    /// Create a new RTU transport wrapping an existing `SerialSession`.
    /// `framing_delay` is the silence window (default 5 ms) used to detect the
    /// end of a response frame.
    pub fn new(session: Arc<SerialSession>, framing_delay: Duration) -> Self {
        Self {
            session,
            framing_delay,
            rx_buffer: Arc::new(Mutex::new(Vec::new())),
            reader_started: false,
            on_sent: None,
            on_received: None,
        }
    }

    /// Default framing delay of 5 ms — roughly 3.5 character times at
    /// 9600 baud (≈3.65 ms) and generous at higher rates.
    pub fn with_default_framing(session: Arc<SerialSession>) -> Self {
        Self::new(session, Duration::from_millis(5))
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

/// Length (including the 2-byte CRC) of the first complete RTU response frame
/// at the start of `buf`, derived from the response function code.
///
/// A faulty or chatty server may emit its response twice back-to-back, or
/// append stray bytes after the CRC; both land inside one silence window as
/// `[frame][trailing…]`. Knowing the frame length lets us accept the first
/// frame and ignore the trailing bytes (per the Modbus spec) instead of
/// CRC-ing the concatenation and failing.
///
/// Returns `None` when `buf` is too short to determine the length yet (the
/// caller should keep waiting), or for an unrecognized function code (the
/// caller should fall back to silence-delimited framing).
fn rtu_first_frame_len(buf: &[u8]) -> Option<usize> {
    if buf.len() < 2 {
        return None;
    }
    let fc = buf[1];
    // Exception response: unit + (fc | 0x80) + exception_code + crc(2) = 5.
    if fc & 0x80 != 0 {
        return Some(5);
    }
    match fc {
        // Read coils / discrete inputs / holding / input registers: the third
        // byte is the data byte count, so the frame is
        // unit + fc + byte_count + data(byte_count) + crc(2).
        0x01..=0x04 => buf.get(2).map(|&bc| 3 + bc as usize + 2),
        // Read exception status: unit + fc + status(1) + crc(2) = 5.
        0x07 => Some(5),
        // Write single coil / register and write multiple coils / registers
        // all echo a fixed unit + fc + addr(2) + value-or-qty(2) + crc(2) = 8.
        0x05 | 0x06 | 0x0F | 0x10 => Some(8),
        // Unknown function code — let the caller use the whole silence-delimited
        // blob as the frame (legacy behavior).
        _ => None,
    }
}

/// The wire form of one RTU frame: unit_id + fc + data + CRC-16 (low byte first).
fn encode_rtu_frame(unit_id: u8, function_code: u8, data: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(4 + data.len());
    frame.push(unit_id);
    frame.push(function_code);
    frame.extend_from_slice(data);
    let crc = modbus_pdu::crc16(&frame);
    frame.push((crc & 0xFF) as u8);
    frame.push(((crc >> 8) & 0xFF) as u8);
    frame
}

/// Decode the response frame at the start of one silence-delimited read.
///
/// Isolates the first complete frame: a duplicated response or stray trailing
/// bytes share the silence window with the real frame, and CRC-ing the whole
/// blob would fail. Length-aware framing keeps just the first frame and drops
/// the rest (Modbus spec); an unrecognized function code falls back to the
/// whole blob.
fn decode_rtu_frame(bytes: &[u8]) -> Result<ModbusResponse, ModbusTransportError> {
    if bytes.len() < 4 {
        return Err(ModbusTransportError::FrameTooShort(bytes.len()));
    }

    let frame_len = rtu_first_frame_len(bytes).unwrap_or(bytes.len());
    if frame_len < 4 || frame_len > bytes.len() {
        // The declared length is implausibly short, or the frame didn't
        // fully arrive within this window — treat as a short frame.
        return Err(ModbusTransportError::FrameTooShort(bytes.len()));
    }
    let frame = &bytes[..frame_len];

    let payload = &frame[..frame.len() - 2];
    let received_crc = (frame[frame.len() - 2] as u16) | ((frame[frame.len() - 1] as u16) << 8);
    let computed_crc = modbus_pdu::crc16(payload);

    if received_crc != computed_crc {
        return Err(ModbusTransportError::CrcError {
            expected: computed_crc,
            received: received_crc,
        });
    }

    Ok(ModbusResponse {
        unit_id: frame[0],
        function_code: frame[1],
        data: frame[2..frame.len() - 2].to_vec(),
    })
}

impl ModbusTransport for SerialRTUTransport {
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

        // Drop any stale bytes before sending.
        self.rx_buffer.lock().unwrap().clear();

        // Build RTU frame: unit_id + fc + data + crc(lo, hi).
        let frame = encode_rtu_frame(unit_id, function_code, data);

        self.session
            .write(&frame)
            .map_err(ModbusTransportError::SendFailed)?;
        if let Some(cb) = &self.on_sent {
            cb(&frame);
        }

        // Wait for a complete frame: keep sampling until the buffer has been
        // stable for `framing_delay`, or the overall timeout elapses. A
        // well-formed response addressed to a *different* unit id is discarded
        // and we keep waiting until the deadline (matrix §6) — on a shared
        // RS485 bus another slave's frame must not be mistaken for our answer.
        let deadline = Instant::now() + timeout;

        loop {
            let mut prev_len: usize = 0;
            let mut last_change = Instant::now();

            // Inner loop: accumulate one silence-delimited frame, or time out.
            loop {
                let now = Instant::now();
                if now >= deadline {
                    // Collect whatever came in for the error observer, then bail.
                    let stale: Vec<u8> = std::mem::take(&mut *self.rx_buffer.lock().unwrap());
                    if !stale.is_empty() {
                        if let Some(cb) = &self.on_received {
                            cb(&stale);
                        }
                    }
                    return Err(ModbusTransportError::Timeout);
                }

                let curr_len = self.rx_buffer.lock().unwrap().len();
                if curr_len != prev_len {
                    prev_len = curr_len;
                    last_change = now;
                }

                if curr_len > 0 && now.duration_since(last_change) >= self.framing_delay {
                    break;
                }

                std::thread::sleep(Duration::from_millis(1));
            }

            let bytes: Vec<u8> = std::mem::take(&mut *self.rx_buffer.lock().unwrap());

            if let Some(cb) = &self.on_received {
                cb(&bytes);
            }

            let response = decode_rtu_frame(&bytes)?;

            // Discard a well-formed frame meant for another unit and keep
            // waiting for ours. A broadcast request (unit 0) expects no reply,
            // so don't filter in that case.
            if unit_id != 0 && response.unit_id != unit_id {
                continue;
            }

            return Ok(response);
        }
    }

    fn send_broadcast(
        &mut self,
        function_code: u8,
        data: &[u8],
    ) -> Result<(), ModbusTransportError> {
        if !self.session.is_connected() {
            return Err(ModbusTransportError::NotConnected);
        }

        // Broadcast frame: unit_id 0 + fc + data + crc(lo, hi). Write it and
        // return — the spec says servers must not reply to a broadcast.
        let frame = encode_rtu_frame(0, function_code, data);

        self.session
            .write(&frame)
            .map_err(ModbusTransportError::SendFailed)?;
        if let Some(cb) = &self.on_sent {
            cb(&frame);
        }

        // Honour the broadcast turnaround delay, then drop anything a
        // non-conformant slave may have echoed so the next request starts clean.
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
    fn test_error_display() {
        assert_eq!(
            ModbusTransportError::Timeout.to_string(),
            "Response timeout"
        );
        assert_eq!(
            ModbusTransportError::CrcError {
                expected: 0x1234,
                received: 0xABCD
            }
            .to_string(),
            "CRC error: expected 0x1234, received 0xABCD"
        );
        assert_eq!(
            ModbusTransportError::LrcError {
                expected: 0xAB,
                received: 0xCD
            }
            .to_string(),
            "LRC error: expected 0xAB, received 0xCD"
        );
        assert_eq!(
            ModbusTransportError::FrameTooShort(3).to_string(),
            "Frame too short: 3 bytes"
        );
        assert_eq!(
            ModbusTransportError::NotConnected.to_string(),
            "Transport not connected"
        );
        assert_eq!(
            ModbusTransportError::SendFailed("port closed".into()).to_string(),
            "Send failed: port closed"
        );
        assert_eq!(
            ModbusTransportError::InvalidResponse.to_string(),
            "Invalid response frame"
        );
        assert_eq!(
            ModbusTransportError::ConnectionLost.to_string(),
            "Connection lost"
        );
    }

    #[test]
    fn test_exception_display() {
        let ex = ModbusException {
            function_code: 0x83,
            exception_code: 0x02,
        };
        // FC 0x83 => 0x03 after masking => "Read Holding Registers"
        let s = ex.to_string();
        assert!(s.starts_with("Read Holding Registers"));
        assert!(s.contains("(0x02)"));
    }

    // PTY-backed loopback tests — mirror the pattern in `serial::tests`.
    #[cfg(target_os = "linux")]
    mod pty_tests {
        use super::*;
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

                // Put the master fd in non-blocking mode so tests that poll
                // the master for the client's request don't hang.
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

        /// Drain the master side until at least `want` bytes have arrived
        /// or `timeout` elapses. Returns the collected bytes.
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

        /// Build a valid RTU response frame with the given payload.
        fn build_rtu_frame(unit_id: u8, fc: u8, data: &[u8]) -> Vec<u8> {
            let mut frame = vec![unit_id, fc];
            frame.extend_from_slice(data);
            let crc = modbus_pdu::crc16(&frame);
            frame.push((crc & 0xFF) as u8);
            frame.push(((crc >> 8) & 0xFF) as u8);
            frame
        }

        #[test]
        fn test_rtu_request_response_roundtrip() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            // Run the request in a thread; simulate server replies on the master.
            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x11,
                    0x03,
                    &[0x00, 0x6B, 0x00, 0x03],
                    Duration::from_secs(2),
                )
            });

            // Expected request: unit=0x11, fc=0x03, data=[0x00,0x6B,0x00,0x03], CRC.
            let expected_req = build_rtu_frame(0x11, 0x03, &[0x00, 0x6B, 0x00, 0x03]);
            let got = drain_master(&mut master, expected_req.len(), Duration::from_secs(2));
            assert_eq!(got, expected_req, "request frame mismatch");

            // Server replies: byte_count=6, then 3x u16 values.
            let resp_payload = vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64];
            let resp = build_rtu_frame(0x11, 0x03, &resp_payload);
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            let result = t.join().unwrap().expect("request should succeed");
            assert_eq!(result.unit_id, 0x11);
            assert_eq!(result.function_code, 0x03);
            assert_eq!(result.data, resp_payload);

            session.close();
        }

        #[test]
        fn test_rtu_crc_error() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_secs(2),
                )
            });

            // Drain the request (content doesn't matter for this test).
            drain_master(&mut master, 8, Duration::from_secs(2));

            // Send a frame with a corrupted CRC.
            let mut bad = build_rtu_frame(0x01, 0x03, &[0x02, 0x00, 0x2A]);
            let last = bad.len() - 1;
            bad[last] ^= 0xFF;
            master.write_all(&bad).unwrap();
            master.flush().unwrap();

            let err = t.join().unwrap().expect_err("should be CRC error");
            match err {
                ModbusTransportError::CrcError { .. } => {}
                other => panic!("unexpected error: {:?}", other),
            }

            session.close();
        }

        #[test]
        fn test_rtu_timeout() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_millis(200),
                )
            });

            // Drain the request but never reply.
            drain_master(&mut master, 8, Duration::from_secs(1));

            let err = t.join().unwrap().expect_err("should time out");
            assert_eq!(err, ModbusTransportError::Timeout);

            session.close();
        }

        #[test]
        fn test_rtu_frame_too_short() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_secs(1),
                )
            });

            drain_master(&mut master, 8, Duration::from_secs(1));

            // Send only 2 bytes then stop — silence will trigger frame completion.
            master.write_all(&[0xAA, 0xBB]).unwrap();
            master.flush().unwrap();

            let err = t.join().unwrap().expect_err("should be FrameTooShort");
            match err {
                ModbusTransportError::FrameTooShort(n) => assert_eq!(n, 2),
                other => panic!("unexpected error: {:?}", other),
            }

            session.close();
        }

        // A broadcast (unit 0) write must go out on the wire and return
        // promptly without waiting for any reply (issue #82).
        #[test]
        fn test_rtu_send_broadcast_writes_and_returns() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            // FC06 write single register to broadcast address.
            let data = [0x00, 0x05, 0x12, 0x34];
            let t = std::thread::spawn(move || transport.send_broadcast(0x06, &data));

            let expected = build_rtu_frame(0x00, 0x06, &data);
            let got = drain_master(&mut master, expected.len(), Duration::from_secs(2));
            assert_eq!(got, expected, "broadcast frame mismatch");

            // The call must return Ok without any server reply.
            t.join().unwrap().expect("broadcast should return Ok");

            session.close();
        }

        #[test]
        fn test_rtu_not_connected() {
            let (_master, slave) = create_pty_pair();
            let session = open_session(&slave);
            session.close();

            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));
            let err = transport
                .send_request(0x01, 0x03, &[], Duration::from_secs(1))
                .expect_err("should be NotConnected");
            assert_eq!(err, ModbusTransportError::NotConnected);
        }

        #[test]
        fn test_rtu_frame_observers_fire() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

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

            let expected_req = build_rtu_frame(0x01, 0x03, &[0x00, 0x00, 0x00, 0x01]);
            drain_master(&mut master, expected_req.len(), Duration::from_secs(2));

            let resp = build_rtu_frame(0x01, 0x03, &[0x02, 0x00, 0x2A]);
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            t.join().unwrap().unwrap();

            assert_eq!(sent_frames.lock().unwrap().len(), 1);
            assert_eq!(sent_frames.lock().unwrap()[0], expected_req);
            assert_eq!(recv_frames.lock().unwrap().len(), 1);
            assert_eq!(recv_frames.lock().unwrap()[0], resp);

            session.close();
        }

        // A faulty server emits the FC03 response twice back-to-back; both
        // frames land in one silence window. Length-aware framing must accept
        // the first frame and ignore the duplicate instead of CRC-failing the
        // concatenation (issue #80).
        #[test]
        fn test_rtu_duplicate_response_accepts_first() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x11,
                    0x03,
                    &[0x00, 0x6B, 0x00, 0x03],
                    Duration::from_secs(2),
                )
            });

            let expected_req = build_rtu_frame(0x11, 0x03, &[0x00, 0x6B, 0x00, 0x03]);
            drain_master(&mut master, expected_req.len(), Duration::from_secs(2));

            let resp_payload = vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64];
            let resp = build_rtu_frame(0x11, 0x03, &resp_payload);
            // Write the same frame twice with no gap between them.
            master.write_all(&resp).unwrap();
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            let result = t
                .join()
                .unwrap()
                .expect("duplicate response should succeed");
            assert_eq!(result.unit_id, 0x11);
            assert_eq!(result.function_code, 0x03);
            assert_eq!(result.data, resp_payload);

            session.close();
        }

        // Stray bytes after a valid frame's CRC must be ignored (Modbus spec):
        // accept the frame, drop the trailing junk.
        #[test]
        fn test_rtu_trailing_bytes_ignored() {
            let (mut master, slave) = create_pty_pair();
            let session = open_session(&slave);
            let mut transport = SerialRTUTransport::new(session.clone(), Duration::from_millis(5));

            let t = std::thread::spawn(move || {
                transport.send_request(
                    0x01,
                    0x03,
                    &[0x00, 0x00, 0x00, 0x01],
                    Duration::from_secs(2),
                )
            });

            let expected_req = build_rtu_frame(0x01, 0x03, &[0x00, 0x00, 0x00, 0x01]);
            drain_master(&mut master, expected_req.len(), Duration::from_secs(2));

            let resp_payload = vec![0x02, 0x00, 0x2A];
            let mut resp = build_rtu_frame(0x01, 0x03, &resp_payload);
            resp.extend_from_slice(&[0xDE, 0xAD, 0xBE]); // trailing junk
            master.write_all(&resp).unwrap();
            master.flush().unwrap();

            let result = t.join().unwrap().expect("trailing bytes should be ignored");
            assert_eq!(result.unit_id, 0x01);
            assert_eq!(result.function_code, 0x03);
            assert_eq!(result.data, resp_payload);

            session.close();
        }
    }

    #[test]
    fn test_rtu_first_frame_len() {
        // Too short to decide yet.
        assert_eq!(rtu_first_frame_len(&[0x01]), None);
        // Read holding registers: unit + fc + bc + data(bc) + crc(2).
        assert_eq!(rtu_first_frame_len(&[0x01, 0x03, 0x06]), Some(3 + 6 + 2));
        assert_eq!(rtu_first_frame_len(&[0x01, 0x04, 0x02]), Some(3 + 2 + 2));
        // Read FC with the byte-count byte not yet present.
        assert_eq!(rtu_first_frame_len(&[0x01, 0x03]), None);
        // Exception response (fc | 0x80): fixed 5.
        assert_eq!(rtu_first_frame_len(&[0x01, 0x83, 0x02]), Some(5));
        // Read exception status (FC07): fixed 5.
        assert_eq!(rtu_first_frame_len(&[0x01, 0x07]), Some(5));
        // Write single / multiple echo a fixed 8-byte frame.
        for fc in [0x05u8, 0x06, 0x0F, 0x10] {
            assert_eq!(rtu_first_frame_len(&[0x01, fc]), Some(8));
        }
        // Unrecognized function code → caller falls back to silence framing.
        assert_eq!(rtu_first_frame_len(&[0x01, 0x42]), None);
    }
}

/// Property tests (gh #317): RTU framing round-trips through the
/// length-aware response decoder, and a damaged frame is never accepted.
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, Rng};

    /// A response the decoder can frame by length (and so may be followed by
    /// trailing bytes), or one with an unknown function code (which it frames
    /// by the whole read). Returns (unit, fc, data, length_known).
    fn response(rng: &mut Rng) -> (u8, u8, Vec<u8>, bool) {
        let unit = rng.byte();
        match rng.below(6) {
            0 => {
                let fc = rng.range(1, 4) as u8;
                let bc = rng.len_upto(250);
                let mut data = vec![bc as u8];
                data.extend(rng.bytes(bc));
                (unit, fc, data, true)
            }
            1 => (unit, 0x80 | rng.byte(), vec![rng.byte()], true),
            2 => (unit, 0x07, vec![rng.byte()], true),
            3 => (
                unit,
                *rng.pick(&[0x05, 0x06, 0x0F, 0x10]),
                rng.bytes(4),
                true,
            ),
            _ => {
                let fc = *rng.pick(&[0x00, 0x08, 0x11, 0x2B, 0x42, 0x7F]);
                let n = rng.len_upto(250);
                (unit, fc, rng.bytes(n), false)
            }
        }
    }

    #[test]
    fn prop_rtu_transport_frame_roundtrip() {
        check("prop_rtu_transport_frame_roundtrip", 400, |rng| {
            let (unit, fc, data, length_known) = response(rng);
            let mut read = encode_rtu_frame(unit, fc, &data);
            if length_known && rng.bool() {
                // A duplicated response, or stray bytes, in the same window.
                let extra = if rng.bool() {
                    read.clone()
                } else {
                    let n = rng.range(1, 10);
                    rng.bytes(n)
                };
                read.extend(extra);
            }
            assert_eq!(
                decode_rtu_frame(&read),
                Ok(ModbusResponse {
                    unit_id: unit,
                    function_code: fc,
                    data
                }),
                "read: {}",
                hex(&read)
            );
        });
    }

    /// CRC-16 detects every single-bit error. Bits of the function code and
    /// byte count are left alone: they decide the frame's length, and a
    /// frame re-cut at another length is no longer a single-bit error.
    #[test]
    fn prop_rtu_transport_single_bit_error_is_rejected() {
        check(
            "prop_rtu_transport_single_bit_error_is_rejected",
            400,
            |rng| {
                let (unit, fc, data, _) = response(rng);
                let mut read = encode_rtu_frame(unit, fc, &data);
                let later = rng.range(3, read.len() - 1);
                let i = *rng.pick(&[0, later]);
                read[i] ^= 1 << rng.below(8);
                assert!(decode_rtu_frame(&read).is_err(), "accepted {}", hex(&read));
            },
        );
    }

    #[test]
    fn prop_rtu_transport_arbitrary_bytes_never_panic() {
        check(
            "prop_rtu_transport_arbitrary_bytes_never_panic",
            400,
            |rng| {
                let len = rng.len_upto(300);
                let read = rng.bytes(len);
                let _ = rtu_first_frame_len(&read);
                let _ = decode_rtu_frame(&read);
            },
        );
    }
}
