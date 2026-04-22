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
const MUST_ESCAPE: &[u8] = &[0x00, 0x10, 0x11, 0x13, 0x0D, 0x18, 0x80, 0x8D, 0x90, 0x91, 0x93];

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
    let file_name = std::str::from_utf8(&data[..first_null]).ok()?;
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

    loop {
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

        // May have second ZPAD
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let next = match recv_fn(1, remaining) {
            Some(b) if !b.is_empty() => b[0],
            _ => return None,
        };

        let format_byte;
        if next == ZPAD {
            // Two ZPADs -- next should be ZDLE
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() && b[0] == ZDLE => {}
                _ => continue,
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            format_byte = match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() => b[0],
                _ => continue,
            };
        } else if next == ZDLE {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            format_byte = match recv_fn(1, remaining) {
                Some(b) if !b.is_empty() => b[0],
                _ => continue,
            };
        } else {
            continue;
        }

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
fn read_subpacket<R>(
    recv_fn: &mut R,
    timeout: std::time::Duration,
) -> Option<(Vec<u8>, u8)>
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

// ---- Send ----

/// Send a file via ZMODEM.
pub fn send_zmodem<S, R, P>(
    data: &[u8],
    file_name: &str,
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<(), ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64), // (bytes_transferred, total_bytes)
{
    // Step 1: Send "rz\r" + ZRQINIT
    send_fn(b"rz\r").map_err(|e| ZmodemError::SendFailed(e))?;
    let zrqinit = ZHeader::new(ZFrameType::ZRQINIT);
    send_fn(&zrqinit.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Step 2: Wait for ZRINIT
    let rinit = read_header(&mut recv_fn, std::time::Duration::from_secs(60))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZRINIT".into()))?;
    if rinit.frame_type != ZFrameType::ZRINIT {
        return Err(ZmodemError::ProtocolError("Expected ZRINIT".into()));
    }

    // Step 3: Send ZFILE + file info subpacket
    let zfile = ZHeader::new(ZFrameType::ZFILE);
    send_fn(&zfile.to_binary32()).map_err(|e| ZmodemError::SendFailed(e))?;
    let file_info = build_file_info(file_name, data.len());
    let file_info_subpacket = build_subpacket(&file_info, ZCRCW);
    send_fn(&file_info_subpacket).map_err(|e| ZmodemError::SendFailed(e))?;

    // Step 4: Wait for ZRPOS
    let rpos = read_header(&mut recv_fn, std::time::Duration::from_secs(30))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZRPOS".into()))?;
    if rpos.frame_type != ZFrameType::ZRPOS {
        return Err(ZmodemError::ProtocolError("Expected ZRPOS".into()));
    }

    let mut offset = rpos.position() as usize;

    // Step 5: Send ZDATA + streaming data subpackets
    let zdata = ZHeader::with_position(ZFrameType::ZDATA, offset as u32);
    send_fn(&zdata.to_binary32()).map_err(|e| ZmodemError::SendFailed(e))?;

    while offset < data.len() {
        let chunk_end = std::cmp::min(offset + SUBPACKET_SIZE, data.len());
        let chunk = &data[offset..chunk_end];
        let is_last = chunk_end >= data.len();

        let terminator = if is_last { ZCRCE } else { ZCRCG };
        let subpacket = build_subpacket(chunk, terminator);
        send_fn(&subpacket).map_err(|e| ZmodemError::SendFailed(e))?;

        offset = chunk_end;
        progress_fn(offset as u64, data.len() as u64);
    }

    // Step 6: Send ZEOF
    let zeof = ZHeader::with_position(ZFrameType::ZEOF, data.len() as u32);
    send_fn(&zeof.to_binary32()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Wait for ZRINIT
    let rinit2 = read_header(&mut recv_fn, std::time::Duration::from_secs(30))
        .ok_or_else(|| ZmodemError::Timeout("No ZRINIT after ZEOF".into()))?;
    if rinit2.frame_type != ZFrameType::ZRINIT {
        return Err(ZmodemError::ProtocolError("Expected ZRINIT after ZEOF".into()));
    }

    // Step 7: Send ZFIN
    let zfin = ZHeader::new(ZFrameType::ZFIN);
    send_fn(&zfin.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Wait for ZFIN response
    if let Some(fin_resp) = read_header(&mut recv_fn, std::time::Duration::from_secs(10)) {
        if fin_resp.frame_type == ZFrameType::ZFIN {
            let _ = send_fn(b"OO");
        }
    }

    Ok(())
}

/// Receive a file via ZMODEM.
///
/// Returns (file_data, file_name, file_size).
pub fn receive_zmodem<S, R, P>(
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<(Vec<u8>, String, usize), ZmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u64, u64),
{
    // Step 1: Wait for ZRQINIT
    let rqinit = read_header(&mut recv_fn, std::time::Duration::from_secs(60))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZRQINIT".into()))?;
    if rqinit.frame_type != ZFrameType::ZRQINIT {
        return Err(ZmodemError::ProtocolError("Expected ZRQINIT".into()));
    }

    // Step 2: Send ZRINIT
    let zrinit = ZHeader {
        frame_type: ZFrameType::ZRINIT,
        p0: 0,
        p1: 0,
        p2: 0,
        p3: 0x23, // CANFDX | CANOVIO | CANFC32
    };
    send_fn(&zrinit.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Step 3: Wait for ZFILE
    let zfile = read_header(&mut recv_fn, std::time::Duration::from_secs(30))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZFILE".into()))?;
    if zfile.frame_type != ZFrameType::ZFILE {
        return Err(ZmodemError::ProtocolError("Expected ZFILE".into()));
    }

    // Read file info subpacket
    let (file_info_data, _) = read_subpacket(&mut recv_fn, std::time::Duration::from_secs(10))
        .ok_or_else(|| ZmodemError::ProtocolError("Failed to read file info".into()))?;

    let (file_name, file_size) = parse_file_info(&file_info_data)
        .ok_or_else(|| ZmodemError::ProtocolError("Failed to parse file metadata".into()))?;

    // Step 4: Send ZRPOS(0)
    let zrpos = ZHeader::with_position(ZFrameType::ZRPOS, 0);
    send_fn(&zrpos.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Step 5: Wait for ZDATA
    let zdata = read_header(&mut recv_fn, std::time::Duration::from_secs(30))
        .ok_or_else(|| ZmodemError::Timeout("waiting for ZDATA".into()))?;
    if zdata.frame_type != ZFrameType::ZDATA {
        return Err(ZmodemError::ProtocolError("Expected ZDATA".into()));
    }

    // Step 6: Receive streaming data subpackets
    let mut file_data = Vec::new();
    let total = if file_size > 0 {
        file_size as u64
    } else {
        0
    };

    loop {
        let (subpacket_data, terminator) =
            read_subpacket(&mut recv_fn, std::time::Duration::from_secs(30))
                .ok_or_else(|| ZmodemError::ProtocolError("Error reading data subpacket".into()))?;

        file_data.extend_from_slice(&subpacket_data);
        progress_fn(file_data.len() as u64, total);

        match terminator {
            ZCRCG => continue, // streaming
            ZCRCQ => {
                let zack =
                    ZHeader::with_position(ZFrameType::ZACK, file_data.len() as u32);
                send_fn(&zack.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;
            }
            ZCRCE | ZCRCW => break, // end of data
            _ => break,
        }
    }

    // Step 7: Wait for ZEOF
    let zeof = read_header(&mut recv_fn, std::time::Duration::from_secs(10))
        .ok_or_else(|| ZmodemError::Timeout("Expected ZEOF".into()))?;
    if zeof.frame_type != ZFrameType::ZEOF {
        return Err(ZmodemError::ProtocolError("Expected ZEOF".into()));
    }

    // Send ZRINIT
    send_fn(&zrinit.to_hex()).map_err(|e| ZmodemError::SendFailed(e))?;

    // Step 8: Wait for ZFIN
    if let Some(fin) = read_header(&mut recv_fn, std::time::Duration::from_secs(10)) {
        if fin.frame_type == ZFrameType::ZFIN {
            let _ = send_fn(&ZHeader::new(ZFrameType::ZFIN).to_hex());
        }
    }

    // Truncate to declared file size
    if file_size > 0 && file_data.len() > file_size {
        file_data.truncate(file_size);
    }

    Ok((file_data, file_name, file_size))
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
        recv_result.map_err(|e| format!("Receive error: {}", e))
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
