//! ZMODEM file transfer protocol.
//!
//! Features:
//! - Streaming data (no per-block ACK needed for ZCRCG subpackets)
//! - ZDLE escape encoding for control characters
//! - CRC-16 for headers, CRC-32 for data subpackets
//! - Crash recovery via ZRPOS
//! - Auto-start detection (ZRQINIT)
//! - Binary (ZBIN/ZBIN32) and hex (ZHEX) header formats

use super::crc::{crc16_xmodem, crc32};
use super::ReceivedFile;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

// Protocol constants
pub const ZPAD: u8 = 0x2A; // '*'
pub const ZDLE: u8 = 0x18; // Escape character
pub const ZHEX: u8 = 0x42; // 'B' -- hex header
pub const ZBIN: u8 = 0x41; // 'A' -- binary header (CRC-16)
pub const ZBIN32: u8 = 0x43; // 'C' -- binary header (CRC-32)

pub const XON: u8 = 0x11;
pub const XOFF: u8 = 0x13;
pub const CR: u8 = 0x0D;
pub const LF: u8 = 0x0A;

// Subpacket terminators
pub const ZCRCW: u8 = 0x6B; // 'k' -- end of frame, wait for response
pub const ZCRCE: u8 = 0x68; // 'h' -- end of frame, no response expected
pub const ZCRCG: u8 = 0x69; // 'i' -- streaming, no response needed
pub const ZCRCQ: u8 = 0x6A; // 'j' -- streaming, ZACK requested

pub const SUBPACKET_SIZE: usize = 1024;

// Bytes that must be ZDLE-escaped
const MUST_ESCAPE: &[u8] = &[
    0x00, 0x10, 0x11, 0x13, 0x0D, 0x18, 0x80, 0x8D, 0x90, 0x91, 0x93,
];

fn must_escape(byte: u8) -> bool {
    MUST_ESCAPE.contains(&byte)
}

/// Frame types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ZFrameType {
    ZRQINIT = 0,
    ZRINIT = 1,
    ZSINIT = 2,
    ZACK = 3,
    ZFILE = 4,
    ZSKIP = 5,
    ZNAK = 6,
    ZABORT = 7,
    ZFIN = 8,
    ZRPOS = 9,
    ZDATA = 10,
    ZEOF = 11,
    ZFERR = 12,
    ZCRC = 13,
    ZCHALLENGE = 14,
    ZCOMPL = 15,
    ZCAN = 16,
}

impl ZFrameType {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::ZRQINIT),
            1 => Some(Self::ZRINIT),
            2 => Some(Self::ZSINIT),
            3 => Some(Self::ZACK),
            4 => Some(Self::ZFILE),
            5 => Some(Self::ZSKIP),
            6 => Some(Self::ZNAK),
            7 => Some(Self::ZABORT),
            8 => Some(Self::ZFIN),
            9 => Some(Self::ZRPOS),
            10 => Some(Self::ZDATA),
            11 => Some(Self::ZEOF),
            12 => Some(Self::ZFERR),
            13 => Some(Self::ZCRC),
            14 => Some(Self::ZCHALLENGE),
            15 => Some(Self::ZCOMPL),
            16 => Some(Self::ZCAN),
            _ => None,
        }
    }
}

/// ZMODEM header.
#[derive(Debug, Clone, PartialEq)]
pub struct ZHeader {
    pub frame_type: ZFrameType,
    pub p0: u8, // position byte 0 (LSB)
    pub p1: u8,
    pub p2: u8,
    pub p3: u8, // position byte 3 (MSB)
}

impl ZHeader {
    pub fn new(frame_type: ZFrameType) -> Self {
        Self::with_position(frame_type, 0)
    }

    pub fn with_position(frame_type: ZFrameType, position: u32) -> Self {
        Self {
            frame_type,
            p0: (position & 0xFF) as u8,
            p1: ((position >> 8) & 0xFF) as u8,
            p2: ((position >> 16) & 0xFF) as u8,
            p3: ((position >> 24) & 0xFF) as u8,
        }
    }

    pub fn position(&self) -> u32 {
        (self.p0 as u32)
            | ((self.p1 as u32) << 8)
            | ((self.p2 as u32) << 16)
            | ((self.p3 as u32) << 24)
    }

    /// Generate hex header: ZPAD ZPAD ZDLE ZHEX type+flags(hex) CRC16(hex) CR LF XON
    pub fn to_hex(&self) -> Vec<u8> {
        let header_bytes = [self.frame_type as u8, self.p0, self.p1, self.p2, self.p3];
        let crc = crc16_xmodem(&header_bytes);

        let mut result = vec![ZPAD, ZPAD, ZDLE, ZHEX];
        // Encode type + 4 flag bytes as hex ASCII
        for &byte in &header_bytes {
            result.push(hex_nibble(byte >> 4));
            result.push(hex_nibble(byte & 0x0F));
        }
        // CRC as hex ASCII (big-endian)
        result.push(hex_nibble(((crc >> 12) & 0x0F) as u8));
        result.push(hex_nibble(((crc >> 8) & 0x0F) as u8));
        result.push(hex_nibble(((crc >> 4) & 0x0F) as u8));
        result.push(hex_nibble((crc & 0x0F) as u8));
        // Terminator
        result.push(CR);
        result.push(LF);
        result.push(XON);
        result
    }

    /// Parse hex header data (after ZPAD ZPAD ZDLE ZHEX).
    /// Expects 14 hex chars (5 bytes + 2 bytes CRC = 7 bytes = 14 hex chars).
    pub fn parse_hex(data: &[u8]) -> Option<Self> {
        if data.len() < 14 {
            return None;
        }

        let mut bytes = Vec::new();
        for i in (0..14).step_by(2) {
            let hi = unhex_char(data[i])?;
            let lo = unhex_char(data[i + 1])?;
            bytes.push((hi << 4) | lo);
        }

        // bytes: [type, p0, p1, p2, p3, crcHi, crcLo]
        let header_bytes = &bytes[0..5];
        let expected_crc = crc16_xmodem(header_bytes);
        let received_crc = ((bytes[5] as u16) << 8) | (bytes[6] as u16);

        if expected_crc != received_crc {
            return None;
        }

        let frame_type = ZFrameType::from_u8(bytes[0])?;
        Some(ZHeader {
            frame_type,
            p0: bytes[1],
            p1: bytes[2],
            p2: bytes[3],
            p3: bytes[4],
        })
    }

    /// Generate binary CRC-16 header: ZPAD ZDLE ZBIN [ZDLE-encoded type+flags+CRC16]
    pub fn to_binary16(&self) -> Vec<u8> {
        let header_bytes = [self.frame_type as u8, self.p0, self.p1, self.p2, self.p3];
        let crc = crc16_xmodem(&header_bytes);
        let crc_bytes = [(crc & 0xFF) as u8, (crc >> 8) as u8]; // little-endian

        let mut result = vec![ZPAD, ZDLE, ZBIN];
        result.extend_from_slice(&zdle_encode(&header_bytes));
        result.extend_from_slice(&zdle_encode(&crc_bytes));
        result
    }

    /// Parse binary CRC-16 header data (ZDLE-encoded, after ZPAD ZDLE ZBIN).
    pub fn parse_binary16(data: &[u8]) -> Option<Self> {
        let (decoded, _) = zdle_decode(data)?;
        Self::parse_binary16_from_decoded(&decoded)
    }

    /// Parse binary CRC-16 from already-decoded bytes.
    pub fn parse_binary16_from_decoded(decoded: &[u8]) -> Option<Self> {
        if decoded.len() < 7 {
            return None;
        } // 5 header + 2 CRC

        let header_bytes = &decoded[0..5];
        let expected_crc = crc16_xmodem(header_bytes);
        let received_crc = (decoded[5] as u16) | ((decoded[6] as u16) << 8); // little-endian

        if expected_crc != received_crc {
            return None;
        }

        let frame_type = ZFrameType::from_u8(decoded[0])?;
        Some(ZHeader {
            frame_type,
            p0: decoded[1],
            p1: decoded[2],
            p2: decoded[3],
            p3: decoded[4],
        })
    }

    /// Generate binary CRC-32 header: ZPAD ZDLE ZBIN32 [ZDLE-encoded type+flags+CRC32]
    pub fn to_binary32(&self) -> Vec<u8> {
        let header_bytes = [self.frame_type as u8, self.p0, self.p1, self.p2, self.p3];
        let crc = crc32(&header_bytes);
        let crc_bytes = [
            (crc & 0xFF) as u8,
            ((crc >> 8) & 0xFF) as u8,
            ((crc >> 16) & 0xFF) as u8,
            ((crc >> 24) & 0xFF) as u8,
        ];

        let mut result = vec![ZPAD, ZDLE, ZBIN32];
        result.extend_from_slice(&zdle_encode(&header_bytes));
        result.extend_from_slice(&zdle_encode(&crc_bytes));
        result
    }

    /// Parse binary CRC-32 header data (ZDLE-encoded, after ZPAD ZDLE ZBIN32).
    pub fn parse_binary32(data: &[u8]) -> Option<Self> {
        let (decoded, _) = zdle_decode(data)?;
        Self::parse_binary32_from_decoded(&decoded)
    }

    /// Parse binary CRC-32 from already-decoded bytes.
    pub fn parse_binary32_from_decoded(decoded: &[u8]) -> Option<Self> {
        if decoded.len() < 9 {
            return None;
        } // 5 header + 4 CRC

        let header_bytes = &decoded[0..5];
        let expected_crc = crc32(header_bytes);
        let received_crc = (decoded[5] as u32)
            | ((decoded[6] as u32) << 8)
            | ((decoded[7] as u32) << 16)
            | ((decoded[8] as u32) << 24);

        if expected_crc != received_crc {
            return None;
        }

        let frame_type = ZFrameType::from_u8(decoded[0])?;
        Some(ZHeader {
            frame_type,
            p0: decoded[1],
            p1: decoded[2],
            p2: decoded[3],
            p3: decoded[4],
        })
    }
}

// ---- ZDLE Codec ----

/// ZDLE-encode data: escape control characters.
pub fn zdle_encode(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    for &byte in data {
        if must_escape(byte) {
            result.push(ZDLE);
            result.push(byte ^ 0x40);
        } else {
            result.push(byte);
        }
    }
    result
}

/// ZDLE-decode data: unescape ZDLE sequences.
/// Returns (decoded data, bytes consumed from input).
/// Returns None if incomplete (ends mid-escape).
pub fn zdle_decode(data: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut result = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] == ZDLE {
            if i + 1 >= data.len() {
                return None; // incomplete
            }
            let next = data[i + 1];
            // Check for subpacket terminators
            if next == ZCRCW || next == ZCRCE || next == ZCRCG || next == ZCRCQ {
                return Some((result, i));
            }
            result.push(next ^ 0x40);
            i += 2;
        } else {
            result.push(data[i]);
            i += 1;
        }
    }
    Some((result, i))
}

// ---- File Metadata ----

/// Build ZMODEM file metadata: "filename\0size moddate mode serialno\0"
pub fn build_file_info(file_name: &str, file_size: usize) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(file_name.as_bytes());
    info.push(0x00); // null separator
    info.extend_from_slice(format!("{} 0 0 0", file_size).as_bytes());
    info.push(0x00); // null terminator
    info
}

/// Parse ZMODEM file metadata.
pub fn parse_file_info(data: &[u8]) -> Option<(String, usize)> {
    let first_null = data.iter().position(|&b| b == 0x00)?;
    let file_name = String::from_utf8_lossy(&data[..first_null]);
    if file_name.is_empty() {
        return None;
    }

    let after_null = first_null + 1;
    if after_null >= data.len() {
        return Some((file_name.to_string(), 0));
    }

    let remaining = &data[after_null..];
    // File size is the first space-separated field
    let size_end = remaining
        .iter()
        .position(|&b| b == 0x20 || b == 0x00)
        .unwrap_or(remaining.len());
    let size_str = std::str::from_utf8(&remaining[..size_end]).ok()?;
    let file_size = size_str.parse::<usize>().unwrap_or(0);

    Some((file_name.to_string(), file_size))
}

// ---- Data Subpacket ----

/// Build a ZMODEM data subpacket: ZDLE-encoded data + ZDLE + terminator + CRC-32 (ZDLE-encoded).
pub fn build_subpacket(data: &[u8], terminator: u8) -> Vec<u8> {
    // CRC covers: raw data + terminator byte
    let mut crc_input = data.to_vec();
    crc_input.push(terminator);
    let crc = crc32(&crc_input);

    let mut result = zdle_encode(data);
    result.push(ZDLE);
    result.push(terminator);

    // CRC-32, little-endian, ZDLE-encoded
    let crc_bytes = [
        (crc & 0xFF) as u8,
        ((crc >> 8) & 0xFF) as u8,
        ((crc >> 16) & 0xFF) as u8,
        ((crc >> 24) & 0xFF) as u8,
    ];
    result.extend_from_slice(&zdle_encode(&crc_bytes));
    result
}

// ---- Error type ----

#[derive(Debug, Clone)]
pub enum ZmodemError {
    Timeout(String),
    CancelledByRemote,
    SendFailed(String),
    CrcError,
    ProtocolError(String),
}

impl std::fmt::Display for ZmodemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(msg) => write!(f, "Timeout: {}", msg),
            Self::CancelledByRemote => write!(f, "Transfer cancelled by remote"),
            Self::SendFailed(msg) => write!(f, "Send failed: {}", msg),
            Self::CrcError => write!(f, "CRC error"),
            Self::ProtocolError(msg) => write!(f, "Protocol error: {}", msg),
        }
    }
}

// ---- Stream-based header and subpacket reading helpers ----

/// Read and parse a ZMODEM header from a stream.
/// `recv_fn` returns bytes from the stream.
fn read_header<R>(recv_fn: &mut R, timeout: std::time::Duration) -> Option<ZHeader>
where
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
{
    let deadline = std::time::Instant::now() + timeout;
    // A ZPAD read where a later header byte was expected may itself start the
    // real header — line noise ending in `*` or `* ZDLE` just before it — so
    // it is carried over rather than dropped, along with any run of ZPADs
    // (only one or two used to be accepted) (gh #317).
    let mut carried_zpad = false;

    loop {
        if !carried_zpad {
            if std::time::Instant::now() >= deadline {
                return None;
            }
            let remaining = deadline - std::time::Instant::now();

            let byte = match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() => b[0],
                _ => return None,
            };

            if byte != ZPAD {
                continue;
            }
        }
        carried_zpad = false;

        // Any further ZPADs, then ZDLE
        let next = loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() && b[0] == ZPAD => {}
                Some(b) if !b.is_empty() => break b[0],
                _ => return None,
            }
        };
        if next != ZDLE {
            continue;
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let format_byte = match recv_fn(1, remaining) {
            Some(b) if !b.is_empty() => b[0],
            _ => continue,
        };

        match format_byte {
            ZHEX => {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if let Some(hex_data) = recv_fn(16, remaining) {
                    if let Some(header) = ZHeader::parse_hex(&hex_data) {
                        // Consume optional XON
                        let _ = recv_fn(1, std::time::Duration::from_millis(50));
                        return Some(header);
                    }
                }
            }
            ZBIN => {
                if let Some(decoded) = read_zdle_bytes(recv_fn, 7, deadline) {
                    if let Some(header) = ZHeader::parse_binary16_from_decoded(&decoded) {
                        return Some(header);
                    }
                }
            }
            ZBIN32 => {
                if let Some(decoded) = read_zdle_bytes(recv_fn, 9, deadline) {
                    if let Some(header) = ZHeader::parse_binary32_from_decoded(&decoded) {
                        return Some(header);
                    }
                }
            }
            ZPAD => carried_zpad = true,
            _ => continue,
        }
    }
}

/// Read ZDLE-decoded bytes from a stream.
fn read_zdle_bytes<R>(
    recv_fn: &mut R,
    count: usize,
    deadline: std::time::Instant,
) -> Option<Vec<u8>>
where
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
{
    let mut decoded = Vec::new();
    while decoded.len() < count {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let byte = match recv_fn(1, remaining) {
            Some(b) if !b.is_empty() => b[0],
            _ => return None,
        };
        if byte == ZDLE {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let next = match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() => b[0],
                _ => return None,
            };
            decoded.push(next ^ 0x40);
        } else {
            decoded.push(byte);
        }
    }
    Some(decoded)
}

/// Read a data subpacket from the stream.
/// Returns (decoded data, terminator) or None on error.
fn read_subpacket<R>(recv_fn: &mut R, timeout: std::time::Duration) -> Option<(Vec<u8>, u8)>
where
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
{
    let deadline = std::time::Instant::now() + timeout;
    let mut decoded = Vec::new();

    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }

        let byte = match recv_fn(1, remaining) {
            Some(b) if !b.is_empty() => b[0],
            _ => return None,
        };

        if byte == ZDLE {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let next = match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() => b[0],
                _ => return None,
            };

            // Check for subpacket terminators
            if next == ZCRCW || next == ZCRCE || next == ZCRCG || next == ZCRCQ {
                // Read CRC-32 (4 ZDLE-decoded bytes)
                let mut crc_decoded = Vec::new();
                while crc_decoded.len() < 4 {
                    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                    let cb = match recv_fn(1, remaining) {
                        Some(b) if !b.is_empty() => b[0],
                        _ => return None,
                    };
                    if cb == ZDLE {
                        let remaining =
                            deadline.saturating_duration_since(std::time::Instant::now());
                        let cb2 = match recv_fn(1, remaining) {
                            Some(b) if !b.is_empty() => b[0],
                            _ => return None,
                        };
                        crc_decoded.push(cb2 ^ 0x40);
                    } else {
                        crc_decoded.push(cb);
                    }
                }

                // Validate CRC-32
                let mut crc_input = decoded.clone();
                crc_input.push(next); // terminator is part of CRC
                let expected_crc = crc32(&crc_input);
                let received_crc = (crc_decoded[0] as u32)
                    | ((crc_decoded[1] as u32) << 8)
                    | ((crc_decoded[2] as u32) << 16)
                    | ((crc_decoded[3] as u32) << 24);

                if expected_crc != received_crc {
                    return None; // CRC error
                }

                return Some((decoded, next));
            }

            // Regular ZDLE-escaped byte
            decoded.push(next ^ 0x40);
        } else {
            decoded.push(byte);
        }
    }
}

/// What the device sends, watched for a cancel: five CAN in a row. CAN is also ZDLE, but
/// in a header or in data another byte always follows that.
struct Incoming<R> {
    recv_fn: R,
    /// Received by [`look`](Self::look), and not read yet.
    ahead: VecDeque<u8>,
    cans: usize,
}

impl<R> Incoming<R>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    fn new(recv_fn: R) -> Self {
        Self {
            recv_fn,
            ahead: VecDeque::new(),
            cans: 0,
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cans >= 5
    }

    /// Take what is new from the line. Nothing more comes after a cancel.
    fn take(&mut self, count: usize, timeout: Duration) -> Option<Vec<u8>> {
        if self.is_cancelled() {
            return None;
        }
        let bytes = (self.recv_fn)(count, timeout)?;
        for &byte in &bytes {
            if !self.is_cancelled() {
                self.cans = if byte == ZDLE { self.cans + 1 } else { 0 };
            }
        }
        Some(bytes)
    }

    fn receive(&mut self, count: usize, timeout: Duration) -> Option<Vec<u8>> {
        let missing = count.saturating_sub(self.ahead.len());
        if missing > 0 {
            let bytes = self.take(missing, timeout)?;
            self.ahead.extend(bytes);
        }
        Some(self.ahead.drain(..count).collect())
    }

    fn header(&mut self, timeout: Duration) -> Option<ZHeader> {
        read_header(&mut |count, wait| self.receive(count, wait), timeout)
    }

    fn subpacket(&mut self, timeout: Duration) -> Option<(Vec<u8>, u8)> {
        read_subpacket(&mut |count, wait| self.receive(count, wait), timeout)
    }

    /// See whether the device has cancelled, without waiting. Anything else it said is
    /// kept.
    fn look(&mut self) -> Result<(), ZmodemError> {
        while let Some(bytes) = self.take(1, Duration::ZERO) {
            self.ahead.extend(bytes);
        }
        if self.is_cancelled() {
            Err(ZmodemError::CancelledByRemote)
        } else {
            Ok(())
        }
    }

    /// A transfer that failed because the device cancelled says so.
    fn explain<T>(&self, result: Result<T, ZmodemError>) -> Result<T, ZmodemError> {
        match result {
            Err(_) if self.is_cancelled() => Err(ZmodemError::CancelledByRemote),
            result => result,
        }
    }
}

// ---- Send ----

/// How often a file is offered to a receiver that does not get the offer.
const MAX_OFFERS: u32 = 5;
/// How long it has to answer after it has announced itself. Offered at once, it
/// would get the file twice and ask for the data twice.
const OFFER_INTERVAL: Duration = Duration::from_secs(5);

/// Send a file via ZMODEM.
pub fn send_zmodem<S, R, P>(
    data: &[u8],
    file_name: &str,
    send_fn: S,
    recv_fn: R,
    progress_fn: P,
) -> Result<(), ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64), // (bytes_transferred, total_bytes)
{
    let mut incoming = Incoming::new(recv_fn);
    let result = send_file(data, file_name, send_fn, &mut incoming, progress_fn);
    incoming.explain(result)
}

fn send_file<S, R, P>(
    data: &[u8],
    file_name: &str,
    mut send_fn: S,
    incoming: &mut Incoming<R>,
    mut progress_fn: P,
) -> Result<(), ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64),
{
    // Step 1: Send "rz\r" + ZRQINIT
    send_fn(b"rz\r").map_err(ZmodemError::SendFailed)?;
    let zrqinit = ZHeader::new(ZFrameType::ZRQINIT);
    send_fn(&zrqinit.to_hex()).map_err(ZmodemError::SendFailed)?;

    // Step 2: Wait for ZRINIT
    let rinit = incoming
        .header(std::time::Duration::from_secs(60))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZRINIT".into()))?;
    if rinit.frame_type != ZFrameType::ZRINIT {
        return Err(ZmodemError::ProtocolError("Expected ZRINIT".into()));
    }

    // Step 3: Send ZFILE + file info subpacket
    let mut offer = ZHeader::new(ZFrameType::ZFILE).to_binary32();
    offer.extend(build_subpacket(
        &build_file_info(file_name, data.len()),
        ZCRCW,
    ));
    send_fn(&offer).map_err(ZmodemError::SendFailed)?;

    // Step 4: Wait for ZRPOS. A receiver that announced itself before it saw our
    // ZRQINIT answers that with a second ZRINIT, as lrzsz's `rz` does when it
    // has just started; the ZFILE is already on its way (gh #392). If nothing
    // else follows, it did not arrive. ZNAK says the same.
    let mut offers = 1;
    let mut offer_again_at = None;
    let rpos = loop {
        let wait = offer_again_at.map_or(Duration::from_secs(30), |at: Instant| {
            at.saturating_duration_since(Instant::now())
        });
        match incoming.header(wait).map(|h| (h.frame_type, h)) {
            Some((ZFrameType::ZRPOS, header)) => break header,
            Some((ZFrameType::ZRINIT | ZFrameType::ZNAK, _)) => {
                offer_again_at.get_or_insert_with(|| Instant::now() + OFFER_INTERVAL);
            }
            Some(_) => return Err(ZmodemError::ProtocolError("Expected ZRPOS".into())),
            None if offer_again_at.is_some() && offers < MAX_OFFERS => {
                offers += 1;
                offer_again_at = None;
                send_fn(&offer).map_err(ZmodemError::SendFailed)?;
            }
            None => return Err(ZmodemError::Timeout("waiting for ZRPOS".into())),
        }
    };

    let mut offset = rpos.position() as usize;

    // Step 5: Send ZDATA + streaming data subpackets
    let zdata = ZHeader::with_position(ZFrameType::ZDATA, offset as u32);
    send_fn(&zdata.to_binary32()).map_err(ZmodemError::SendFailed)?;

    // ZDATA is always followed by at least one subpacket — an empty ZCRCE one
    // when there is nothing left to send, as lrzsz's `sz` does. Without it a
    // receiver reads our ZEOF header as subpacket data, and an empty file
    // failed to transfer (gh #317).
    if offset >= data.len() {
        send_fn(&build_subpacket(&[], ZCRCE)).map_err(ZmodemError::SendFailed)?;
    }

    while offset < data.len() {
        incoming.look()?;
        let chunk_end = std::cmp::min(offset + SUBPACKET_SIZE, data.len());
        let chunk = &data[offset..chunk_end];
        let is_last = chunk_end >= data.len();

        let terminator = if is_last { ZCRCE } else { ZCRCG };
        let subpacket = build_subpacket(chunk, terminator);
        send_fn(&subpacket).map_err(ZmodemError::SendFailed)?;

        offset = chunk_end;
        progress_fn(offset as u64, data.len() as u64);
    }

    // Step 6: Send ZEOF
    let zeof = ZHeader::with_position(ZFrameType::ZEOF, data.len() as u32);
    send_fn(&zeof.to_binary32()).map_err(ZmodemError::SendFailed)?;

    // Wait for ZRINIT
    let rinit2 = incoming
        .header(std::time::Duration::from_secs(30))
        .ok_or_else(|| ZmodemError::Timeout("No ZRINIT after ZEOF".into()))?;
    if rinit2.frame_type != ZFrameType::ZRINIT {
        return Err(ZmodemError::ProtocolError(
            "Expected ZRINIT after ZEOF".into(),
        ));
    }

    // Step 7: Send ZFIN
    let zfin = ZHeader::new(ZFrameType::ZFIN);
    if send_fn(&zfin.to_hex()).is_err() {
        // The device has the file and is gone.
        return Ok(());
    }

    // Wait for ZFIN response
    if let Some(fin_resp) = incoming.header(std::time::Duration::from_secs(10)) {
        if fin_resp.frame_type == ZFrameType::ZFIN {
            let _ = send_fn(b"OO");
        }
    }

    Ok(())
}

/// How long a sender has to speak first. One that was started before the transfer has
/// said its ZRQINIT to the terminal, and `sz` takes 20 s to say it again (gh #441).
const SPEAK_FIRST: Duration = Duration::from_millis(500);
/// How long it has to answer after we have announced ourselves.
const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(5);
/// How long we go on announcing ourselves.
const SENDER_TIMEOUT: Duration = Duration::from_secs(60);
/// The most headers that are read while waiting for a file, or for its data.
const MAX_HEADERS: usize = 30;

/// Receive a file via ZMODEM.
pub fn receive_zmodem<S, R, P>(
    send_fn: S,
    recv_fn: R,
    progress_fn: P,
) -> Result<ReceivedFile, ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64),
{
    let mut incoming = Incoming::new(recv_fn);
    let result = receive_file(send_fn, &mut incoming, progress_fn);
    incoming.explain(result)
}

fn receive_file<S, R, P>(
    mut send_fn: S,
    incoming: &mut Incoming<R>,
    mut progress_fn: P,
) -> Result<ReceivedFile, ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64),
{
    let zrinit = ZHeader {
        frame_type: ZFrameType::ZRINIT,
        p0: 0,
        p1: 0,
        p2: 0,
        p3: 0x23, // CANFDX | CANOVIO | CANFC32
    };

    // Steps 1 to 3: ZRQINIT from the sender, ZRINIT from us, ZFILE from the sender. We
    // do not wait for the first for long: a sender goes on at a ZRINIT without it.
    let give_up = std::time::Instant::now() + SENDER_TIMEOUT;
    let mut wait = SPEAK_FIRST;
    let mut offered = false;
    let mut echoes = 0;
    for _ in 0..MAX_HEADERS {
        match incoming.header(wait).map(|header| header.frame_type) {
            Some(ZFrameType::ZFILE) => {
                offered = true;
                break;
            }
            // Our own, from a device that echoes.
            Some(ZFrameType::ZRINIT) if echoes > 0 => {
                echoes -= 1;
                continue;
            }
            Some(ZFrameType::ZRINIT) => {
                return Err(ZmodemError::ProtocolError(
                    "The device is waiting to receive a file too".into(),
                ))
            }
            Some(ZFrameType::ZRQINIT) => {}
            Some(_) => return Err(ZmodemError::ProtocolError("Expected ZFILE".into())),
            None if incoming.is_cancelled() || std::time::Instant::now() >= give_up => break,
            None => {}
        }
        send_fn(&zrinit.to_hex()).map_err(ZmodemError::SendFailed)?;
        echoes += 1;
        wait = ANNOUNCE_INTERVAL;
    }
    if !offered {
        return Err(ZmodemError::Timeout("waiting for ZFILE".into()));
    }

    // Read file info subpacket
    let (file_info_data, _) = incoming
        .subpacket(std::time::Duration::from_secs(10))
        .ok_or_else(|| ZmodemError::ProtocolError("Failed to read file info".into()))?;

    let (file_name, file_size) = parse_file_info(&file_info_data)
        .ok_or_else(|| ZmodemError::ProtocolError("Failed to parse file metadata".into()))?;

    // Step 4: Send ZRPOS(0)
    let zrpos = ZHeader::with_position(ZFrameType::ZRPOS, 0);
    send_fn(&zrpos.to_hex()).map_err(ZmodemError::SendFailed)?;

    // Step 5: Wait for ZDATA. A sender that heard two ZRINIT may offer the file twice.
    // The second offer gets no answer, or the data would start twice as well.
    let mut started = false;
    for _ in 0..MAX_HEADERS {
        let header = incoming
            .header(std::time::Duration::from_secs(30))
            .ok_or_else(|| ZmodemError::Timeout("waiting for ZDATA".into()))?;
        match header.frame_type {
            ZFrameType::ZDATA => {
                started = true;
                break;
            }
            ZFrameType::ZFILE => {
                incoming.subpacket(std::time::Duration::from_secs(10));
            }
            ZFrameType::ZRQINIT => {}
            _ => break,
        }
    }
    if !started {
        return Err(ZmodemError::ProtocolError("Expected ZDATA".into()));
    }

    // Step 6: Receive streaming data subpackets
    let mut file_data = Vec::new();
    let total = if file_size > 0 { file_size as u64 } else { 0 };

    loop {
        let (subpacket_data, terminator) =
            incoming
                .subpacket(std::time::Duration::from_secs(30))
                .ok_or_else(|| ZmodemError::ProtocolError("Error reading data subpacket".into()))?;

        file_data.extend_from_slice(&subpacket_data);
        progress_fn(file_data.len() as u64, total);

        match terminator {
            ZCRCG => continue, // streaming
            ZCRCQ => {
                let zack = ZHeader::with_position(ZFrameType::ZACK, file_data.len() as u32);
                send_fn(&zack.to_hex()).map_err(ZmodemError::SendFailed)?;
            }
            ZCRCE | ZCRCW => break, // end of data
            _ => break,
        }
    }

    // Step 7: Wait for ZEOF
    let zeof = incoming
        .header(std::time::Duration::from_secs(10))
        .ok_or_else(|| ZmodemError::Timeout("Expected ZEOF".into()))?;
    if zeof.frame_type != ZFrameType::ZEOF {
        return Err(ZmodemError::ProtocolError("Expected ZEOF".into()));
    }
    // ZEOF carries the sender's end offset. Each subpacket's CRC can't tell
    // that a whole subpacket went missing; this can. Accepting the short file
    // as complete wrote it to disk as a success (gh #317).
    if zeof.position() != file_data.len() as u32 {
        return Err(ZmodemError::ProtocolError(format!(
            "ZEOF at offset {} but {} bytes received",
            zeof.position(),
            file_data.len()
        )));
    }

    // Send ZRINIT. The file is complete even if the device is gone (gh #443).
    let _ = send_fn(&zrinit.to_hex());

    // Step 8: Wait for ZFIN
    let mut more_files = false;
    if let Some(fin) = incoming.header(std::time::Duration::from_secs(10)) {
        if fin.frame_type == ZFrameType::ZFIN {
            let _ = send_fn(&ZHeader::new(ZFrameType::ZFIN).to_hex());
        }
        more_files = fin.frame_type == ZFrameType::ZFILE;
    }

    // Truncate to declared file size
    if file_size > 0 && file_data.len() > file_size {
        file_data.truncate(file_size);
    }

    Ok(ReceivedFile {
        name: file_name,
        size: file_size,
        data: file_data,
        more_files,
    })
}

// ---- Hex helpers ----

fn hex_nibble(nibble: u8) -> u8 {
    const HEX: &[u8] = b"0123456789abcdef";
    HEX[(nibble & 0x0F) as usize]
}

fn unhex_char(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    // ---- ZDLE codec tests ----

    #[test]
    fn test_zdle_encode_no_escapes() {
        let input = vec![0x41, 0x42, 0x43]; // "ABC"
        let encoded = zdle_encode(&input);
        assert_eq!(encoded, input, "No escapes needed for plain ASCII");
    }

    #[test]
    fn test_zdle_encode_control_chars() {
        let input = vec![0x00, 0x10, 0x11, 0x13];
        let encoded = zdle_encode(&input);
        let expected = vec![
            ZDLE, 0x40, // 0x00 ^ 0x40
            ZDLE, 0x50, // 0x10 ^ 0x40
            ZDLE, 0x51, // 0x11 ^ 0x40
            ZDLE, 0x53, // 0x13 ^ 0x40
        ];
        assert_eq!(encoded, expected);
    }

    #[test]
    fn test_zdle_encode_zdle_byte() {
        let input = vec![0x18]; // ZDLE itself
        let encoded = zdle_encode(&input);
        let expected = vec![ZDLE, 0x58]; // 0x18 ^ 0x40
        assert_eq!(encoded, expected);
    }

    #[test]
    fn test_zdle_roundtrip() {
        let inputs: Vec<Vec<u8>> = vec![
            vec![0x41, 0x42, 0x43],
            vec![0x00, 0x10, 0x11, 0x13, 0x18],
            vec![0x01, 0x02, 0xFF, 0xFE],
            vec![0x18; 10],
            vec![],
        ];

        for input in &inputs {
            let encoded = zdle_encode(input);
            let (decoded, consumed) = zdle_decode(&encoded).unwrap();
            assert_eq!(&decoded, input, "Round-trip failed for {:02X?}", input);
            assert_eq!(consumed, encoded.len());
        }
    }

    #[test]
    fn test_zdle_roundtrip_all_bytes() {
        let input: Vec<u8> = (0..256).map(|i| i as u8).collect();
        let encoded = zdle_encode(&input);
        let (decoded, _) = zdle_decode(&encoded).unwrap();
        assert_eq!(decoded, input);
    }

    // ---- Hex header tests ----

    #[test]
    fn test_hex_header_generate() {
        let header = ZHeader::new(ZFrameType::ZRQINIT);
        let hex = header.to_hex();

        assert_eq!(hex[0], ZPAD);
        assert_eq!(hex[1], ZPAD);
        assert_eq!(hex[2], ZDLE);
        assert_eq!(hex[3], ZHEX);

        // Ends with CR LF XON
        assert_eq!(hex[hex.len() - 3], CR);
        assert_eq!(hex[hex.len() - 2], LF);
        assert_eq!(hex[hex.len() - 1], XON);
    }

    #[test]
    fn test_hex_header_parse() {
        let original = ZHeader::with_position(ZFrameType::ZRINIT, 12345);
        let hex = original.to_hex();

        // Parse: skip ZPAD ZPAD ZDLE ZHEX prefix
        let header_data = &hex[4..];
        let parsed = ZHeader::parse_hex(header_data);

        assert!(parsed.is_some());
        let parsed = parsed.unwrap();
        assert_eq!(parsed.frame_type, ZFrameType::ZRINIT);
        assert_eq!(parsed.position(), 12345);
    }

    #[test]
    fn test_hex_header_roundtrip() {
        let types = [
            ZFrameType::ZRQINIT,
            ZFrameType::ZRINIT,
            ZFrameType::ZFILE,
            ZFrameType::ZDATA,
            ZFrameType::ZEOF,
            ZFrameType::ZFIN,
            ZFrameType::ZRPOS,
            ZFrameType::ZACK,
        ];
        let positions: [u32; 6] = [0, 1, 128, 1024, 65536, 0xFFFFFFFF];

        for &ft in &types {
            for &pos in &positions {
                let original = ZHeader::with_position(ft, pos);
                let hex = original.to_hex();
                let header_data = &hex[4..];
                let parsed = ZHeader::parse_hex(header_data);

                assert!(
                    parsed.is_some(),
                    "Failed to parse hex header: {:?}, pos={}",
                    ft,
                    pos
                );
                let parsed = parsed.unwrap();
                assert_eq!(parsed.frame_type, ft);
                assert_eq!(parsed.position(), pos);
            }
        }
    }

    // ---- Binary16 header tests ----

    #[test]
    fn test_binary16_header_generate() {
        let header = ZHeader::with_position(ZFrameType::ZDATA, 4096);
        let bin = header.to_binary16();

        assert_eq!(bin[0], ZPAD);
        assert_eq!(bin[1], ZDLE);
        assert_eq!(bin[2], ZBIN);
    }

    #[test]
    fn test_binary16_header_roundtrip() {
        let original = ZHeader::with_position(ZFrameType::ZEOF, 99999);
        let bin = original.to_binary16();
        let header_data = &bin[3..]; // skip ZPAD ZDLE ZBIN
        let parsed = ZHeader::parse_binary16(header_data);

        assert!(parsed.is_some());
        let parsed = parsed.unwrap();
        assert_eq!(parsed.frame_type, ZFrameType::ZEOF);
        assert_eq!(parsed.position(), 99999);
    }

    // ---- Binary32 header tests ----

    #[test]
    fn test_binary32_header_generate() {
        let header = ZHeader::with_position(ZFrameType::ZFILE, 0);
        let bin = header.to_binary32();

        assert_eq!(bin[0], ZPAD);
        assert_eq!(bin[1], ZDLE);
        assert_eq!(bin[2], ZBIN32);
    }

    #[test]
    fn test_binary32_header_roundtrip() {
        let original = ZHeader::with_position(ZFrameType::ZRPOS, 1048576);
        let bin = original.to_binary32();
        let header_data = &bin[3..]; // skip ZPAD ZDLE ZBIN32
        let parsed = ZHeader::parse_binary32(header_data);

        assert!(parsed.is_some());
        let parsed = parsed.unwrap();
        assert_eq!(parsed.frame_type, ZFrameType::ZRPOS);
        assert_eq!(parsed.position(), 1048576);
    }

    // ---- File info tests ----

    #[test]
    fn test_file_info_build_and_parse() {
        let info = build_file_info("test.bin", 65536);
        let parsed = parse_file_info(&info);

        assert!(parsed.is_some());
        let (name, size) = parsed.unwrap();
        assert_eq!(name, "test.bin");
        assert_eq!(size, 65536);
    }

    #[test]
    fn test_file_info_zero_size() {
        let info = build_file_info("empty.dat", 0);
        let parsed = parse_file_info(&info);

        assert!(parsed.is_some());
        let (name, size) = parsed.unwrap();
        assert_eq!(name, "empty.dat");
        assert_eq!(size, 0);
    }

    // ---- Loopback tests ----

    fn run_loopback(data: &[u8], file_name: &str) -> Result<(Vec<u8>, String, usize), String> {
        let sender_rx: Arc<Mutex<VecDeque<u8>>> = Arc::new(Mutex::new(VecDeque::new()));
        let receiver_rx: Arc<Mutex<VecDeque<u8>>> = Arc::new(Mutex::new(VecDeque::new()));

        let data_owned = data.to_vec();
        let file_name_owned = file_name.to_string();
        let sender_rx_for_recv = sender_rx.clone();
        let receiver_rx_for_recv = receiver_rx.clone();

        let sender_handle = {
            let sender_rx = sender_rx.clone();
            let receiver_rx = receiver_rx.clone();
            std::thread::spawn(move || {
                send_zmodem(
                    &data_owned,
                    &file_name_owned,
                    |bytes| {
                        receiver_rx.lock().unwrap().extend(bytes);
                        Ok(())
                    },
                    |count, timeout| {
                        let deadline = std::time::Instant::now() + timeout;
                        loop {
                            {
                                let mut buf = sender_rx.lock().unwrap();
                                if buf.len() >= count {
                                    return Some(buf.drain(..count).collect());
                                }
                            }
                            if std::time::Instant::now() >= deadline {
                                return None;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                    },
                    |_, _| {},
                )
            })
        };

        let receiver_handle = {
            std::thread::spawn(move || {
                receive_zmodem(
                    |bytes| {
                        sender_rx_for_recv.lock().unwrap().extend(bytes);
                        Ok(())
                    },
                    |count, timeout| {
                        let deadline = std::time::Instant::now() + timeout;
                        loop {
                            {
                                let mut buf = receiver_rx_for_recv.lock().unwrap();
                                if buf.len() >= count {
                                    return Some(buf.drain(..count).collect());
                                }
                            }
                            if std::time::Instant::now() >= deadline {
                                return None;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                    },
                    |_, _| {},
                )
            })
        };

        let send_result = sender_handle.join().unwrap();
        let recv_result = receiver_handle.join().unwrap();

        send_result.map_err(|e| format!("Send error: {}", e))?;
        recv_result
            .map(|f| (f.data, f.name, f.size))
            .map_err(|e| format!("Receive error: {}", e))
    }

    #[test]
    fn test_loopback_small_file() {
        let input = b"Hello, ZMODEM!";
        let (output, name, _) = run_loopback(input, "hello.txt").unwrap();
        assert_eq!(output, input);
        assert_eq!(name, "hello.txt");
    }

    #[test]
    fn test_loopback_exact_1024() {
        let input = vec![0x77u8; 1024];
        let (output, _, _) = run_loopback(&input, "exact1024.bin").unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_multi_subpacket() {
        let input: Vec<u8> = (0..5120).map(|i| (i % 256) as u8).collect();
        let (output, _, _) = run_loopback(&input, "multi.bin").unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_all_byte_values() {
        let input: Vec<u8> = (0..256).map(|i| i as u8).collect();
        let (output, _, _) = run_loopback(&input, "allbytes.bin").unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_large_file() {
        let input: Vec<u8> = (0..102400).map(|i| (i % 256) as u8).collect();
        let (output, _, _) = run_loopback(&input, "large.bin").unwrap();
        assert_eq!(output, input);
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, Rng};
    use crate::transfer::prop_support::{payload, Script};
    use crate::transfer::xmodem::CAN;
    use std::collections::VecDeque;

    const T: Duration = Duration::from_secs(5);
    const TERMINATORS: [u8; 4] = [ZCRCW, ZCRCE, ZCRCG, ZCRCQ];

    fn header(rng: &mut Rng) -> ZHeader {
        let frame_type = ZFrameType::from_u8(rng.below(17) as u8).unwrap();
        let pos = if rng.bool() {
            rng.below(70_000) as u32
        } else {
            rng.next_u64() as u32
        };
        ZHeader::with_position(frame_type, pos)
    }

    /// Line noise, dense in ZPAD and ZDLE, but without a header introducer
    /// (`ZDLE` then a format byte): after one the reader rightly consumes a
    /// header's worth of bytes, which may be the real header's.
    fn noise(rng: &mut Rng) -> Vec<u8> {
        let n = rng.len_upto(30);
        let mut out = rng.bytes_biased(n, &[ZPAD, ZDLE, b'B', b'A', b'C', 0x11, 0x0D]);
        for i in 1..out.len() {
            if out[i - 1] == ZDLE && matches!(out[i], ZHEX | ZBIN | ZBIN32) {
                out[i] = b'D';
            }
        }
        out
    }

    /// What `prop_zmodem_header_roundtrip` found: noise ending in `* ZDLE`
    /// made the reader take the real header's ZPAD as a format byte and drop
    /// it, losing the header.
    #[test]
    fn zpad_after_noise_starts_the_header() {
        let h = ZHeader::with_position(ZFrameType::ZNAK, 0x3AE2);
        for prefix in [&[ZPAD, ZDLE][..], &[ZPAD], &[ZPAD, ZPAD, ZPAD]] {
            let mut wire = prefix.to_vec();
            wire.extend(h.to_binary16());
            let mut script = Script::new(wire);
            assert_eq!(
                read_header(&mut |n, t| script.recv(n, t), T),
                Some(h.clone())
            );
        }
    }

    #[test]
    fn empty_file_roundtrips() {
        let (data, name, size) = receive(&mut Script::new(send(&[], "empty"))).unwrap();
        assert_eq!((data.len(), name.as_str(), size), (0, "empty", 0));
    }

    #[test]
    fn missing_subpacket_is_an_error() {
        let data = vec![0x55u8; 2 * SUBPACKET_SIZE];
        let mut wire = ZHeader::new(ZFrameType::ZRQINIT).to_hex();
        wire.extend(ZHeader::new(ZFrameType::ZFILE).to_binary32());
        wire.extend(build_subpacket(&build_file_info("f", data.len()), ZCRCW));
        wire.extend(ZHeader::new(ZFrameType::ZDATA).to_binary32());
        // The first of the two subpackets never arrives.
        wire.extend(build_subpacket(&data[SUBPACKET_SIZE..], ZCRCE));
        wire.extend(ZHeader::with_position(ZFrameType::ZEOF, data.len() as u32).to_binary32());
        assert!(receive(&mut Script::new(wire)).is_err());
    }

    /// encode → decode for all three header formats, both directly and
    /// through the stream reader with line noise in front.
    #[test]
    fn prop_zmodem_header_roundtrip() {
        check("prop_zmodem_header_roundtrip", 400, |rng| {
            let h = header(rng);
            assert_eq!(ZHeader::parse_hex(&h.to_hex()[4..]), Some(h.clone()));
            assert_eq!(
                ZHeader::parse_binary16(&h.to_binary16()[3..]),
                Some(h.clone())
            );
            assert_eq!(
                ZHeader::parse_binary32(&h.to_binary32()[3..]),
                Some(h.clone())
            );
            assert_eq!(
                h.position(),
                ZHeader::with_position(h.frame_type, h.position()).position()
            );

            let encoded = match rng.below(3) {
                0 => h.to_hex(),
                1 => h.to_binary16(),
                _ => h.to_binary32(),
            };
            let mut wire = noise(rng);
            wire.extend_from_slice(&encoded);
            let mut script = Script::new(wire.clone());
            let got = read_header(&mut |n, t| script.recv(n, t), T);
            assert_eq!(got, Some(h), "stream: {}", hex(&wire));
        });
    }

    #[test]
    fn prop_zmodem_zdle_roundtrip() {
        check("prop_zmodem_zdle_roundtrip", 400, |rng| {
            let len = rng.len_upto(600);
            let data = rng.bytes_biased(len, MUST_ESCAPE);
            let encoded = zdle_encode(&data);
            // Nothing that must be escaped appears raw, except ZDLE leading an
            // escape pair.
            let mut i = 0;
            while i < encoded.len() {
                if encoded[i] == ZDLE {
                    i += 2;
                    continue;
                }
                assert!(
                    !must_escape(encoded[i]),
                    "raw {:02X} in {}",
                    encoded[i],
                    hex(&encoded)
                );
                i += 1;
            }
            assert_eq!(zdle_decode(&encoded), Some((data, encoded.len())));
        });
    }

    #[test]
    fn prop_zmodem_subpacket_roundtrip() {
        check("prop_zmodem_subpacket_roundtrip", 300, |rng| {
            let len = rng.len_upto(SUBPACKET_SIZE);
            let data = rng.bytes_biased(len, MUST_ESCAPE);
            let term = *rng.pick(&TERMINATORS);
            let wire = build_subpacket(&data, term);
            let mut script = Script::new(wire.clone());
            let got = read_subpacket(&mut |n, t| script.recv(n, t), T);
            assert_eq!(got, Some((data, term)), "wire: {}", hex(&wire));
        });
    }

    #[test]
    fn prop_zmodem_file_info_roundtrip() {
        check("prop_zmodem_file_info_roundtrip", 300, |rng| {
            let pieces = ["a", "fw", ".bin", " ", "é", "日本", "-", "\u{1F600}"];
            let name: String = (0..rng.range(1, 30)).map(|_| *rng.pick(&pieces)).collect();
            let size = if rng.bool() {
                rng.below(10_000)
            } else {
                rng.next_u64() as usize
            };
            assert_eq!(
                parse_file_info(&build_file_info(&name, size)),
                Some((name, size))
            );
            let len = rng.len_upto(80);
            let _ = parse_file_info(&rng.bytes_biased(len, b"\0 0123456789"));
        });
    }

    /// The replies a receiver gives when all goes well.
    fn happy_responses() -> Vec<u8> {
        let rinit = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        let mut r = rinit.clone();
        r.extend(ZHeader::with_position(ZFrameType::ZRPOS, 0).to_hex());
        r.extend(rinit);
        r.extend(ZHeader::new(ZFrameType::ZFIN).to_hex());
        r
    }

    fn send(data: &[u8], name: &str) -> Vec<u8> {
        let mut responses = Script::new(happy_responses());
        let mut wire = Vec::new();
        send_zmodem(
            data,
            name,
            |b: &[u8]| {
                wire.extend_from_slice(b);
                Ok(())
            },
            |n, t| responses.recv(n, t),
            |_, _| {},
        )
        .unwrap();
        wire
    }

    /// A receiver that announces itself and then says nothing more, or answers with
    /// ZNAK, did not get the ZFILE. It is offered again, but not for ever.
    #[test]
    fn a_lost_zfile_is_sent_again() {
        let rinit = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        let znak = ZHeader::new(ZFrameType::ZNAK).to_hex();
        // `rz` can announce itself several times for one loss.
        for (answer, arrives, offered) in [
            (rinit.repeat(3), 3, 3),
            (znak, 2, 2),
            (rinit.clone(), 99, MAX_OFFERS),
        ] {
            let line = std::cell::RefCell::new(rinit.clone());
            let mut offers = 0;
            let result = send_zmodem(
                b"hello",
                "f.bin",
                |b: &[u8]| {
                    if b.windows(5).any(|w| w == b"f.bin") {
                        offers += 1;
                        line.borrow_mut().extend(match offers == arrives {
                            true => happy_responses().split_off(rinit.len()),
                            false => answer.clone(),
                        });
                    }
                    Ok(())
                },
                |n, _| {
                    let mut line = line.borrow_mut();
                    (line.len() >= n).then(|| line.drain(..n).collect())
                },
                |_, _| {},
            );
            assert_eq!(result.is_ok(), offers == arrives, "{result:?}");
            assert_eq!(offers, offered);
        }
    }

    /// Out of space, or stopped by its user. Its console has the line now, and must not get
    /// the rest of the file.
    #[test]
    fn a_cancel_by_the_device_stops_a_send() {
        let cancel = crate::transfer::line::CANCEL_SEQUENCE;
        let rinit = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        let rpos = ZHeader::new(ZFrameType::ZRPOS).to_hex();
        let data = [0x37; 20 * SUBPACKET_SIZE];
        // What it says, one after the other, to each thing it is sent, and how much of the
        // file it is sent.
        for (answers, blocks) in [
            (vec![vec![], rinit.clone(), cancel.to_vec()], 0),
            (
                vec![vec![], rinit.clone(), rpos.clone(), cancel.to_vec()],
                0,
            ),
            (
                vec![vec![], rinit.clone(), rpos.clone(), vec![], cancel.to_vec()],
                1,
            ),
            // In two parts.
            (
                vec![
                    vec![],
                    rinit.clone(),
                    rpos.clone(),
                    vec![],
                    vec![CAN; 2],
                    vec![CAN; 3],
                ],
                2,
            ),
        ] {
            let line = std::cell::RefCell::new(VecDeque::new());
            let mut answers = answers.into_iter();
            let mut sent = 0;
            let result = send_zmodem(
                &data,
                "f.bin",
                |b: &[u8]| {
                    line.borrow_mut().extend(answers.next().unwrap_or_default());
                    sent += usize::from(b.len() > SUBPACKET_SIZE);
                    Ok(())
                },
                |n, _| {
                    let mut line = line.borrow_mut();
                    (line.len() >= n).then(|| line.drain(..n).collect())
                },
                |_, _| {},
            );
            assert!(
                matches!(result, Err(ZmodemError::CancelledByRemote)),
                "{result:?}"
            );
            assert_eq!(sent, blocks);
        }
    }

    /// Four in a row, or more that are not, are noise. And what the device says while the
    /// file goes out is still there afterwards.
    #[test]
    fn fewer_than_five_can_do_not_stop_a_send() {
        let mut answers = VecDeque::from(happy_responses());
        let end = answers.split_off(2 * ZHeader::new(ZFrameType::ZRINIT).to_hex().len());
        answers.extend([&[CAN; 4][..], b"x", &[CAN; 4], b"x"].concat());
        answers.extend(end);
        let result = send_zmodem(
            &[0x37; 3000],
            "f.bin",
            |_: &[u8]| Ok(()),
            |n, _| (answers.len() >= n).then(|| answers.drain(..n).collect()),
            |_, _| {},
        );
        assert!(result.is_ok(), "{result:?}");
    }

    /// `sz` stopped by its user, between two pieces of the file.
    #[test]
    fn a_cancel_by_the_device_stops_a_receive() {
        let mut wire = send(&[0x18; 3000], "f.bin");
        wire.truncate(wire.len() / 2);
        wire.extend(crate::transfer::line::CANCEL_SEQUENCE);
        let result = receive(&mut Script::new(wire));
        assert!(
            matches!(result, Err(ZmodemError::CancelledByRemote)),
            "{result:?}"
        );
    }

    /// `rz` announces itself when it starts, and again when it is asked to.
    #[test]
    fn a_second_zrinit_does_not_stop_the_send() {
        let mut wire = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        wire.extend(happy_responses());
        let mut responses = Script::new(wire);
        let result = send_zmodem(
            b"hello",
            "f.bin",
            |_: &[u8]| Ok(()),
            |n, t| responses.recv(n, t),
            |_, _| {},
        );
        assert!(result.is_ok(), "{result:?}");
    }

    /// It has confirmed the file by then (gh #412).
    #[test]
    fn a_port_that_is_gone_after_the_file_is_not_a_failed_send() {
        let eof = ZHeader::with_position(ZFrameType::ZEOF, 5).to_binary32();
        let fin = ZHeader::new(ZFrameType::ZFIN).to_hex();
        for (lost, sent) in [(eof, false), (fin, true)] {
            let mut responses = Script::new(happy_responses());
            let result = send_zmodem(
                b"hello",
                "f.bin",
                |b: &[u8]| match b == lost {
                    true => Err("port closed".into()),
                    false => Ok(()),
                },
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
            assert_eq!(result.is_ok(), sent, "{result:?}");
        }
    }

    fn receive(script: &mut Script) -> Result<(Vec<u8>, String, usize), ZmodemError> {
        receive_zmodem(|_: &[u8]| Ok(()), |n, t| script.recv(n, t), |_, _| {})
            .map(|f| (f.data, f.name, f.size))
    }

    /// What `sz` sends for a file with "abc" in it, from the offer on.
    fn small_file() -> Vec<u8> {
        [
            ZHeader::new(ZFrameType::ZFILE).to_binary32(),
            build_subpacket(&build_file_info("a.bin", 3), ZCRCW),
            ZHeader::new(ZFrameType::ZDATA).to_binary32(),
            build_subpacket(b"abc", ZCRCE),
            ZHeader::with_position(ZFrameType::ZEOF, 3).to_binary32(),
            ZHeader::new(ZFrameType::ZFIN).to_hex(),
        ]
        .concat()
    }

    /// The device is gone when it has sent the whole file (gh #443).
    #[test]
    fn a_whole_file_is_kept_when_the_port_is_gone() {
        let fin = ZHeader::new(ZFrameType::ZFIN).to_hex();
        let file = small_file();
        let mut script = Script::new(file[..file.len() - fin.len()].to_vec());
        let mut answers = 0;
        let result = receive_zmodem(
            |_: &[u8]| {
                answers += 1;
                match answers {
                    1 => Ok(()), // ZRPOS
                    _ => Err("port closed".into()),
                }
            },
            |n, t| script.recv(n, t),
            |_, _| {},
        );
        assert_eq!(result.unwrap().data, b"abc");
    }

    /// `sz` was started in the terminal, which got its ZRQINIT (gh #441).
    #[test]
    fn a_sender_that_is_already_waiting_does_not_have_to_ask_again() {
        let wire = std::cell::RefCell::new(VecDeque::new());
        let mut waited = Duration::ZERO;
        let file = receive_zmodem(
            |sent: &[u8]| {
                if wire.borrow().is_empty() && sent.windows(3).any(|w| w == b"B01") {
                    wire.borrow_mut().extend(small_file());
                }
                Ok(())
            },
            |n, timeout| {
                let mut wire = wire.borrow_mut();
                if wire.len() < n {
                    waited += timeout;
                    return None;
                }
                Some(wire.drain(..n).collect())
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(file.data, b"abc");
        assert!(waited <= Duration::from_secs(1), "{waited:?}");
    }

    /// Both sides speak at once: a ZRQINIT that crosses our ZRINIT, the file offered
    /// twice, and a device that echoes.
    #[test]
    fn repeated_headers_do_not_end_a_receive() {
        let rqinit = ZHeader::new(ZFrameType::ZRQINIT).to_hex();
        let rinit = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        let offer = [
            ZHeader::new(ZFrameType::ZFILE).to_binary32(),
            build_subpacket(&build_file_info("a.bin", 3), ZCRCW),
        ]
        .concat();
        for before in [
            [&rqinit[..], &rqinit].concat(),
            [&rqinit[..], &rinit, &rqinit].concat(),
            [&rqinit[..], &offer].concat(),
            offer.clone(),
        ] {
            let got = receive(&mut Script::new([before, small_file()].concat()));
            assert_eq!(got.unwrap().0, b"abc");
        }
    }

    #[test]
    fn a_receive_without_a_sender_ends() {
        let result = receive(&mut Script::new(Vec::new()));
        assert!(matches!(result, Err(ZmodemError::Timeout(_))), "{result:?}");
        // `rz` runs on the device, not `sz`.
        let rinit = ZHeader::new(ZFrameType::ZRINIT).to_hex();
        let result = receive(&mut Script::new(rinit));
        assert!(
            matches!(result, Err(ZmodemError::ProtocolError(_))),
            "{result:?}"
        );
    }

    /// `sz` goes on with the next file where the last one ends the session.
    #[test]
    fn a_second_file_is_noticed() {
        let wire = |next: Vec<u8>| {
            [
                ZHeader::new(ZFrameType::ZRQINIT).to_hex(),
                ZHeader::new(ZFrameType::ZFILE).to_binary32(),
                build_subpacket(&build_file_info("a.bin", 3), ZCRCW),
                ZHeader::new(ZFrameType::ZDATA).to_binary32(),
                build_subpacket(b"abc", ZCRCE),
                ZHeader::with_position(ZFrameType::ZEOF, 3).to_binary32(),
                next,
            ]
            .concat()
        };
        for (next, more_files) in [
            (ZHeader::new(ZFrameType::ZFILE).to_binary32(), true),
            (ZHeader::new(ZFrameType::ZFIN).to_hex(), false),
            (Vec::new(), false),
        ] {
            let mut script = Script::new(wire(next));
            let file =
                receive_zmodem(|_: &[u8]| Ok(()), |n, t| script.recv(n, t), |_, _| {}).unwrap();
            assert_eq!((file.name.as_str(), &file.data[..]), ("a.bin", &b"abc"[..]));
            assert_eq!(file.more_files, more_files);
        }
    }

    /// send → receive: what `send_zmodem` writes decodes to the exact file,
    /// name and size — the empty file included.
    #[test]
    fn prop_zmodem_send_receive_roundtrip() {
        check("prop_zmodem_send_receive_roundtrip", 120, |rng| {
            let data = payload(rng);
            let wire = send(&data, "f.bin");
            let got = receive(&mut Script::new(wire));
            let (got, name, size) = got.unwrap_or_else(|e| panic!("{} bytes: {e}", data.len()));
            assert_eq!((name.as_str(), size), ("f.bin", data.len()));
            assert!(got == data, "{} bytes in, {} out", data.len(), got.len());
        });
    }

    /// A damaged stream never panics, and never yields a file other than the
    /// one sent: CRC-32 guards each subpacket, and the ZEOF offset and the
    /// declared size guard against a subpacket going missing whole.
    #[test]
    fn prop_zmodem_receiver_rejects_corruption() {
        check("prop_zmodem_receiver_rejects_corruption", 150, |rng| {
            let len = rng.range(1, 5000);
            let data = rng.bytes(len);
            let mut wire = Vec::new();
            let mut pieces = vec![
                ZHeader::new(ZFrameType::ZRQINIT).to_hex(),
                ZHeader::new(ZFrameType::ZFILE).to_binary32(),
                build_subpacket(&build_file_info("f.bin", data.len()), ZCRCW),
                ZHeader::new(ZFrameType::ZDATA).to_binary32(),
            ];
            let chunks: Vec<&[u8]> = data.chunks(SUBPACKET_SIZE).collect();
            for (i, c) in chunks.iter().enumerate() {
                let term = if i + 1 == chunks.len() { ZCRCE } else { ZCRCG };
                pieces.push(build_subpacket(c, term));
            }
            if chunks.len() > 1 && rng.one_in(4) {
                // A whole subpacket lost: every remaining CRC still checks out.
                let i = rng.range(4, 4 + chunks.len() - 2);
                pieces.remove(i);
            }
            pieces.push(ZHeader::with_position(ZFrameType::ZEOF, data.len() as u32).to_binary32());
            pieces.push(ZHeader::new(ZFrameType::ZFIN).to_hex());
            for mut p in pieces {
                if rng.one_in(4) {
                    rng.mutate(&mut p);
                }
                if rng.one_in(8) {
                    wire.extend(noise(rng));
                }
                wire.extend(p);
            }
            // ZMODEM reads byte by byte, so timeouts must be rare to get anywhere.
            let result =
                receive(&mut Script::new(wire).with_timeouts(Rng::new(rng.next_u64()), 20_000));
            if let Ok((got, name, size)) = result {
                assert_eq!((name.as_str(), size), ("f.bin", data.len()));
                assert!(
                    got == data,
                    "accepted {} bytes that differ from the {} sent",
                    got.len(),
                    data.len()
                );
            }
        });
    }

    #[test]
    fn prop_zmodem_arbitrary_bytes_never_panic() {
        check("prop_zmodem_arbitrary_bytes_never_panic", 200, |rng| {
            // Valid headers and subpackets shuffled with noise get the engines
            // past their first checks.
            let mut stream = Vec::new();
            for _ in 0..rng.below(12) {
                match rng.below(4) {
                    0 => stream.extend(header(rng).to_hex()),
                    1 => stream.extend(header(rng).to_binary32()),
                    2 => {
                        let n = rng.len_upto(100);
                        let d = rng.bytes(n);
                        let term = *rng.pick(&TERMINATORS);
                        stream.extend(build_subpacket(&d, term));
                    }
                    _ => stream.extend(noise(rng)),
                }
            }
            let _ = receive(
                &mut Script::new(stream.clone()).with_timeouts(Rng::new(rng.next_u64()), 2000),
            );
            let n = rng.len_upto(3000);
            let data = rng.bytes(n);
            let mut responses = Script::new(stream).with_timeouts(Rng::new(rng.next_u64()), 2000);
            let _ = send_zmodem(
                &data,
                "x",
                |_: &[u8]| Ok(()),
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
        });
    }
}
