//! YMODEM file transfer protocol.
//!
//! Extends XMODEM with:
//! - CRC-16 (always, no checksum mode)
//! - Block 0 metadata (filename + file size)
//! - 1024-byte STX blocks by default (128-byte SOH for last partial)
//! - Batch transfer support (multiple files)
//! - Dual-EOT handshake
//! - Exact file size truncation (no SUB stripping ambiguity)

use super::crc::crc16_xmodem;
use super::xmodem::{ACK, BLOCK_SIZE, CAN, CRC_INIT, EOT, LARGE_BLOCK_SIZE, NAK, SOH, STX, SUB};

const MAX_RETRIES: usize = 10;

/// The longest prefix of `s` that is at most `max` bytes and ends on a char
/// boundary.
fn fitting_prefix(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Build Block 0 metadata: "filename\0filesize\0" padded to 128 bytes with 0x00.
///
/// A name too long for the block is shortened (at a char boundary) so the
/// size always fits whole. Truncating the block instead cut the size digits —
/// the receiver then truncated the file to the wrong length — or, past 127
/// bytes, the name's terminator, which the receiver reads as end-of-batch
/// (gh #317).
pub fn build_block0(file_name: &str, file_size: usize) -> Vec<u8> {
    let size = file_size.to_string();
    let name = fitting_prefix(file_name, BLOCK_SIZE - size.len() - 2);
    let mut block = Vec::new();
    block.extend_from_slice(name.as_bytes());
    block.push(0x00); // null separator
    block.extend_from_slice(size.as_bytes());
    block.push(0x00); // null terminator

    // Pad to 128 bytes with 0x00
    block.resize(BLOCK_SIZE, 0x00);
    block
}

/// Parse Block 0 to extract filename and file size.
/// Returns None for a null block (all zeros = end of batch).
pub fn parse_block0(data: &[u8]) -> Option<(String, usize)> {
    if data.len() < BLOCK_SIZE {
        return None;
    }

    let block = &data[..BLOCK_SIZE];

    // Check for null block (end of batch)
    if block.iter().all(|&b| b == 0x00) {
        return None;
    }

    // Find filename (null-terminated)
    let first_null = block.iter().position(|&b| b == 0x00)?;
    // Lossy: `None` means end of batch, which a Latin-1 name is not.
    let file_name = String::from_utf8_lossy(&block[..first_null]);
    if file_name.is_empty() {
        return None;
    }

    // Parse file size after the first null
    let after_null = first_null + 1;
    if after_null < BLOCK_SIZE {
        let remaining = &block[after_null..];
        // The size ends at a space or a null. lrzsz and others add the date,
        // mode and more after it: "5 14737562271 100644 0 1 5" (gh #361).
        let size_end = remaining
            .iter()
            .position(|&b| b == b' ' || b == 0x00)
            .unwrap_or(remaining.len());
        let size = std::str::from_utf8(&remaining[..size_end])
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        return Some((file_name.to_string(), size));
    }

    Some((file_name.to_string(), 0))
}

/// Split data into YMODEM blocks.
/// Prefers 1024-byte STX blocks; uses 128-byte SOH for last partial block <= 128 bytes.
pub fn split_into_blocks(data: &[u8]) -> Vec<(Vec<u8>, bool)> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut offset = 0;

    while offset < data.len() {
        let remaining = data.len() - offset;
        if remaining > BLOCK_SIZE {
            // Use large (1024-byte) block
            let end = std::cmp::min(offset + LARGE_BLOCK_SIZE, data.len());
            let mut block = data[offset..end].to_vec();
            while block.len() < LARGE_BLOCK_SIZE {
                block.push(SUB);
            }
            blocks.push((block, true)); // is_large
            offset += LARGE_BLOCK_SIZE;
        } else {
            // Use small (128-byte) block
            let mut block = data[offset..data.len()].to_vec();
            while block.len() < BLOCK_SIZE {
                block.push(SUB);
            }
            blocks.push((block, false));
            offset += BLOCK_SIZE;
        }
    }
    blocks
}

/// Build a YMODEM packet: SOH/STX + seq + ~seq + data + CRC-hi + CRC-lo
pub fn build_packet(data: &[u8], seq: u8, is_large: bool) -> Vec<u8> {
    let header = if is_large { STX } else { SOH };
    let mut packet = vec![header, seq, !seq];
    packet.extend_from_slice(data);
    let crc = crc16_xmodem(data);
    packet.push((crc >> 8) as u8);
    packet.push((crc & 0xFF) as u8);
    packet
}

/// Error type for YMODEM transfers.
#[derive(Debug, Clone)]
pub enum YmodemError {
    Timeout(String),
    CancelledByRemote,
    TooManyRetries(u32),
    SendFailed(String),
    CrcError,
    SequenceError,
    MetadataError(String),
}

impl std::fmt::Display for YmodemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(msg) => write!(f, "Timeout: {}", msg),
            Self::CancelledByRemote => write!(f, "Transfer cancelled by remote"),
            Self::TooManyRetries(block) => write!(f, "Too many retries on block {}", block),
            Self::SendFailed(msg) => write!(f, "Send failed: {}", msg),
            Self::CrcError => write!(f, "CRC error"),
            Self::SequenceError => write!(f, "Sequence number error"),
            Self::MetadataError(msg) => write!(f, "Metadata error: {}", msg),
        }
    }
}

/// Send a file via YMODEM.
///
/// `progress_fn`: called with (block_number, total_blocks)
pub fn send_ymodem<S, R, P>(
    data: &[u8],
    file_name: &str,
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<(), YmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    // Step 1: Wait for 'C' (CRC mode request)
    let mut got_c = false;
    for _ in 0..60 {
        if let Some(bytes) = recv_fn(1, std::time::Duration::from_secs(1)) {
            if !bytes.is_empty() {
                if bytes[0] == CRC_INIT {
                    got_c = true;
                    break;
                } else if bytes[0] == CAN {
                    return Err(YmodemError::CancelledByRemote);
                }
            }
        }
    }
    if !got_c {
        return Err(YmodemError::Timeout("waiting for 'C'".into()));
    }

    // Step 2: Send Block 0 (metadata)
    let block0_data = build_block0(file_name, data.len());
    let block0_packet = build_packet(&block0_data, 0x00, false);
    send_fn(&block0_packet).map_err(YmodemError::SendFailed)?;

    // Wait for ACK
    match recv_fn(1, std::time::Duration::from_secs(10)) {
        Some(bytes) if !bytes.is_empty() && bytes[0] == ACK => {}
        _ => return Err(YmodemError::Timeout("No ACK for Block 0".into())),
    }

    // Wait for 'C' to start data transfer
    match recv_fn(1, std::time::Duration::from_secs(10)) {
        Some(bytes) if !bytes.is_empty() && bytes[0] == CRC_INIT => {}
        _ => return Err(YmodemError::Timeout("No 'C' after Block 0 ACK".into())),
    }

    // Step 3: Send data blocks
    let blocks = split_into_blocks(data);
    let total = blocks.len() as u32;
    let mut seq: u8 = 1;

    for (i, (block, is_large)) in blocks.iter().enumerate() {
        let mut retries = 0;
        while retries < MAX_RETRIES {
            let packet = build_packet(block, seq, *is_large);
            send_fn(&packet).map_err(YmodemError::SendFailed)?;

            if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
                if !resp.is_empty() {
                    match resp[0] {
                        ACK => break,
                        NAK => {
                            retries += 1;
                            continue;
                        }
                        CAN => return Err(YmodemError::CancelledByRemote),
                        _ => {
                            retries += 1;
                            continue;
                        }
                    }
                }
            }
            retries += 1;
        }
        if retries >= MAX_RETRIES {
            return Err(YmodemError::TooManyRetries(i as u32 + 1));
        }
        seq = seq.wrapping_add(1);
        progress_fn(i as u32 + 1, total);
    }

    // Step 4: Dual-EOT handshake
    send_fn(&[EOT]).map_err(YmodemError::SendFailed)?;
    if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
        if !resp.is_empty() && resp[0] == NAK {
            send_fn(&[EOT]).map_err(YmodemError::SendFailed)?;
            let _ = recv_fn(1, std::time::Duration::from_secs(10)); // wait for ACK
        }
    }

    // Step 5: Wait for 'C', send null Block 0 (end of batch)
    if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
        if !resp.is_empty() && resp[0] == CRC_INIT {
            let null_block0 = vec![0x00u8; BLOCK_SIZE];
            let null_packet = build_packet(&null_block0, 0x00, false);
            send_fn(&null_packet).map_err(YmodemError::SendFailed)?;
            let _ = recv_fn(1, std::time::Duration::from_secs(10)); // wait for ACK
        }
    }

    Ok(())
}

/// Receive a file via YMODEM.
///
/// Returns (file_data, file_name, file_size).
pub fn receive_ymodem<S, R, P>(
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<(Vec<u8>, String, usize), YmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    // Send 'C' to request CRC mode
    send_fn(&[CRC_INIT]).map_err(YmodemError::SendFailed)?;

    // Receive Block 0
    let header0 = match recv_fn(1, std::time::Duration::from_secs(60)) {
        Some(bytes) if !bytes.is_empty() => bytes[0],
        _ => return Err(YmodemError::Timeout("waiting for Block 0".into())),
    };

    if header0 == CAN {
        return Err(YmodemError::CancelledByRemote);
    }
    if header0 != SOH {
        return Err(YmodemError::MetadataError(format!(
            "Expected SOH for Block 0, got 0x{:02X}",
            header0
        )));
    }

    // Read Block 0: seq(1) + ~seq(1) + data(128) + CRC(2) = 132 bytes
    let block0_raw = match recv_fn(132, std::time::Duration::from_secs(10)) {
        Some(bytes) if bytes.len() == 132 => bytes,
        _ => return Err(YmodemError::Timeout("Incomplete Block 0".into())),
    };

    let seq0 = block0_raw[0];
    let seq_comp0 = block0_raw[1];
    let block0_data = &block0_raw[2..130];
    let crc_hi0 = block0_raw[130];
    let crc_lo0 = block0_raw[131];

    // Validate
    if seq0 != 0x00 || seq0.wrapping_add(seq_comp0) != 0xFF {
        send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
        return Err(YmodemError::SequenceError);
    }

    let expected_crc0 = crc16_xmodem(block0_data);
    let received_crc0 = ((crc_hi0 as u16) << 8) | (crc_lo0 as u16);
    if expected_crc0 != received_crc0 {
        send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
        return Err(YmodemError::CrcError);
    }

    // Parse metadata
    let (file_name, file_size) = match parse_block0(block0_data) {
        Some(meta) => meta,
        None => {
            // Null block = end of batch
            send_fn(&[ACK]).map_err(YmodemError::SendFailed)?;
            return Ok((Vec::new(), String::new(), 0));
        }
    };

    // ACK Block 0 + send 'C' to start data transfer
    send_fn(&[ACK, CRC_INIT]).map_err(YmodemError::SendFailed)?;

    // Receive data blocks
    let mut file_data = Vec::new();
    let mut expected_seq: u8 = 1;
    let mut block_count: u32 = 0;

    loop {
        let header = match recv_fn(1, std::time::Duration::from_secs(10)) {
            Some(bytes) if !bytes.is_empty() => bytes[0],
            _ => return Err(YmodemError::Timeout("waiting for data block".into())),
        };

        if header == EOT {
            // Dual-EOT: NAK the first, wait for second
            send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
            match recv_fn(1, std::time::Duration::from_secs(10)) {
                Some(bytes) if !bytes.is_empty() && bytes[0] == EOT => {
                    send_fn(&[ACK]).map_err(YmodemError::SendFailed)?;
                }
                _ => {} // Accept anyway
            }
            break;
        }

        if header == CAN {
            return Err(YmodemError::CancelledByRemote);
        }

        let is_large = header == STX;
        let block_size = if is_large {
            LARGE_BLOCK_SIZE
        } else {
            BLOCK_SIZE
        };
        if header != SOH && header != STX {
            send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
            continue;
        }

        let read_size = 2 + block_size + 2; // seq + ~seq + data + CRC(2)
        let block_raw = match recv_fn(read_size, std::time::Duration::from_secs(10)) {
            Some(bytes) if bytes.len() == read_size => bytes,
            _ => {
                send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
                continue;
            }
        };

        let seq = block_raw[0];
        let seq_comp = block_raw[1];
        let payload = &block_raw[2..2 + block_size];
        let crc_hi = block_raw[2 + block_size];
        let crc_lo = block_raw[2 + block_size + 1];

        // Validate the block number's complement here and the number itself
        // after the CRC: a duplicate needs telling apart.
        if seq.wrapping_add(seq_comp) != 0xFF {
            send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
            continue;
        }

        // Validate CRC
        let expected_crc = crc16_xmodem(payload);
        let received_crc = ((crc_hi as u16) << 8) | (crc_lo as u16);
        if expected_crc != received_crc {
            send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
            continue;
        }

        if seq != expected_seq {
            // A resend of the block just accepted means our ACK was lost: ACK
            // it again and drop the copy. NAKing it made the sender resend it
            // until it gave up with TooManyRetries (gh #317).
            let reply = if block_count > 0 && seq == expected_seq.wrapping_sub(1) {
                ACK
            } else {
                NAK
            };
            send_fn(&[reply]).map_err(YmodemError::SendFailed)?;
            continue;
        }

        file_data.extend_from_slice(payload);
        send_fn(&[ACK]).map_err(YmodemError::SendFailed)?;

        expected_seq = expected_seq.wrapping_add(1);
        block_count += 1;
        progress_fn(block_count, block_count);
    }

    // Send 'C' for next file, expect null Block 0
    send_fn(&[CRC_INIT]).map_err(YmodemError::SendFailed)?;
    if let Some(next_header) = recv_fn(1, std::time::Duration::from_secs(10)) {
        if !next_header.is_empty() && next_header[0] == SOH {
            if let Some(null_block) = recv_fn(132, std::time::Duration::from_secs(10)) {
                if null_block.len() == 132 {
                    let null_payload = &null_block[2..130];
                    if parse_block0(null_payload).is_none() {
                        let _ = send_fn(&[ACK]);
                    }
                }
            }
        }
    }

    // Truncate to actual file size
    if file_size > 0 && file_data.len() > file_size {
        file_data.truncate(file_size);
    }

    Ok((file_data, file_name, file_size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    // ---- Block 0 tests ----

    #[test]
    fn test_build_block0_format() {
        let block = build_block0("test.bin", 1234);
        assert_eq!(block.len(), 128);

        let name_end = block.iter().position(|&b| b == 0x00).unwrap();
        let name = std::str::from_utf8(&block[..name_end]).unwrap();
        assert_eq!(name, "test.bin");

        let size_start = name_end + 1;
        let size_end = block[size_start..].iter().position(|&b| b == 0x00).unwrap() + size_start;
        let size_str = std::str::from_utf8(&block[size_start..size_end]).unwrap();
        assert_eq!(size_str, "1234");

        // Rest should be 0x00 padding
        for (i, &b) in block.iter().enumerate().take(128).skip(size_end + 1) {
            assert_eq!(b, 0x00, "Byte {} should be 0x00 padding", i);
        }
    }

    #[test]
    fn test_parse_block0_normal() {
        let block = build_block0("hello.txt", 42);
        let result = parse_block0(&block);
        assert!(result.is_some());
        let (name, size) = result.unwrap();
        assert_eq!(name, "hello.txt");
        assert_eq!(size, 42);
    }

    #[test]
    fn test_parse_block0_null() {
        let block = vec![0x00u8; 128];
        assert!(parse_block0(&block).is_none());
    }

    #[test]
    fn test_parse_block0_no_size() {
        let mut block = Vec::new();
        block.extend_from_slice(b"test.bin");
        block.push(0x00);
        while block.len() < 128 {
            block.push(0x00);
        }
        let result = parse_block0(&block);
        assert!(result.is_some());
        let (name, size) = result.unwrap();
        assert_eq!(name, "test.bin");
        assert_eq!(size, 0);
    }

    #[test]
    fn test_parse_block0_round_trip() {
        let names = ["file.bin", "long-filename-with-dashes.dat", "a.b"];
        let sizes = [0, 1, 128, 1024, 65536, 1048576];

        for name in &names {
            for &size in &sizes {
                let block = build_block0(name, size);
                let result = parse_block0(&block);
                assert!(result.is_some(), "Round-trip failed for {}/{}", name, size);
                let (n, s) = result.unwrap();
                assert_eq!(n, *name);
                assert_eq!(s, size);
            }
        }
    }

    // ---- Block splitting tests ----

    #[test]
    fn test_split_blocks_small() {
        let data = vec![0x41u8; 50];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 1);
        assert!(!blocks[0].1, "50 bytes -> SOH (small) block");
        assert_eq!(blocks[0].0.len(), 128);
    }

    #[test]
    fn test_split_blocks_exact_128() {
        let data = vec![0x42u8; 128];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 1);
        assert!(!blocks[0].1, "Exactly 128 bytes -> SOH block");
    }

    #[test]
    fn test_split_blocks_129_bytes() {
        let data = vec![0x43u8; 129];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].1, "129 bytes -> STX block");
        assert_eq!(blocks[0].0.len(), 1024);
    }

    #[test]
    fn test_split_blocks_1025_bytes() {
        let data = vec![0x46u8; 1025];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].1, "First -> STX");
        assert!(!blocks[1].1, "1 remaining byte -> SOH block");
    }

    // ---- Packet structure tests ----

    #[test]
    fn test_packet_structure_soh() {
        let payload = vec![0x55u8; 128];
        let packet = build_packet(&payload, 3, false);
        assert_eq!(packet.len(), 128 + 5); // SOH + seq + ~seq + 128 + CRC(2)
        assert_eq!(packet[0], SOH);
        assert_eq!(packet[1], 3);
        assert_eq!(packet[2], 0xFC); // ~3
        assert_eq!(&packet[3..131], &payload[..]);
        let crc = crc16_xmodem(&payload);
        assert_eq!(packet[131], (crc >> 8) as u8);
        assert_eq!(packet[132], (crc & 0xFF) as u8);
    }

    #[test]
    fn test_packet_structure_stx() {
        let payload = vec![0xAAu8; 1024];
        let packet = build_packet(&payload, 1, true);
        assert_eq!(packet.len(), 1024 + 5);
        assert_eq!(packet[0], STX);
        assert_eq!(packet[1], 1);
        assert_eq!(packet[2], 0xFE);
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
                send_ymodem(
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
                receive_ymodem(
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
        let input = b"Hello, YMODEM!";
        let (output, name, _) = run_loopback(input, "hello.txt").unwrap();
        assert_eq!(output, input);
        assert_eq!(name, "hello.txt");
    }

    #[test]
    fn test_loopback_exact_128() {
        let input = vec![0x55u8; 128];
        let (output, _, _) = run_loopback(&input, "exact128.bin").unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_exact_1024() {
        let input = vec![0x66u8; 1024];
        let (output, _, _) = run_loopback(&input, "exact1024.bin").unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_multi_block() {
        let input: Vec<u8> = (0..3000).map(|i| (i % 256) as u8).collect();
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
    fn test_loopback_file_with_0x1a() {
        // YMODEM uses file size from Block 0, so 0x1A bytes should survive
        let input = vec![0x41, 0x1A, 0x1A, 0x42];
        let (output, _, _) = run_loopback(&input, "sub.bin").unwrap();
        assert_eq!(
            output, input,
            "YMODEM should preserve 0x1A bytes (uses file size, not SUB stripping)"
        );
    }

    #[test]
    fn test_loopback_large_file() {
        let input: Vec<u8> = (0..65536).map(|i| (i % 256) as u8).collect();
        let (output, _, _) = run_loopback(&input, "large.bin").unwrap();
        assert_eq!(output, input);
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, Rng};
    use crate::transfer::prop_support::{payload, Script, Wire};
    use std::time::Duration;

    fn file_name(rng: &mut Rng) -> String {
        let pieces = [
            "a",
            "firmware",
            ".bin",
            "-",
            "é",
            "日本",
            " ",
            "v1.2",
            "\u{1F600}",
            "_",
        ];
        let n = if rng.one_in(4) {
            rng.range(20, 60)
        } else {
            rng.range(1, 6)
        };
        (0..n).map(|_| *rng.pick(&pieces)).collect()
    }

    /// Block 0 for any non-empty name decodes to the size it was built with,
    /// and to the name itself — or, for a name too long for the 128-byte
    /// block, a prefix of it. The size is what the receiver truncates the file
    /// to, so it must never come back altered.
    #[test]
    fn prop_ymodem_block0_roundtrip() {
        check("prop_ymodem_block0_roundtrip", 300, |rng| {
            let name = file_name(rng);
            let size = match rng.below(3) {
                0 => rng.below(1000),
                1 => rng.next_u64() as usize,
                _ => rng.below(100_000_000),
            };
            let block = build_block0(&name, size);
            assert_eq!(block.len(), BLOCK_SIZE);
            let parsed = parse_block0(&block);
            let Some((got_name, got_size)) = parsed else {
                panic!(
                    "block 0 for {name:?} ({} bytes), size {size} parsed as end-of-batch",
                    name.len()
                );
            };
            assert_eq!(got_size, size, "name {name:?} ({} bytes)", name.len());
            assert!(
                name.starts_with(&got_name),
                "{got_name:?} is not a prefix of {name:?}"
            );
            if name.len() + size.to_string().len() + 2 <= BLOCK_SIZE {
                assert_eq!(got_name, name);
            }
        });
    }

    /// What `prop_ymodem_block0_roundtrip` found: a long name pushed the size
    /// digits out of the block (the receiver then truncated the file to the
    /// wrong length) or the name's own terminator (read as end-of-batch).
    #[test]
    fn long_name_keeps_the_size() {
        let name = "n".repeat(124);
        assert_eq!(
            parse_block0(&build_block0(&name, 1000)),
            Some(("n".repeat(122), 1000))
        );
        let name = "é".repeat(70); // 140 bytes; the cut must land on a char boundary
        let (got, size) = parse_block0(&build_block0(&name, 7)).unwrap();
        assert_eq!(size, 7);
        assert_eq!(got, "é".repeat(62));
    }

    /// Block 0 as lrzsz sends it, with the date, mode and counters after the
    /// size. The whole field used to be parsed as one number, which gave 0, so
    /// the padding of the last block stayed in the file (gh #361).
    #[test]
    fn lrzsz_metadata_gives_the_exact_length() {
        let packet = |payload: &[u8], seq: u8| build_packet(payload, seq, false);
        let mut block0 = b"hello.txt\x005 14737562271 100644 0 1 5".to_vec();
        block0.resize(BLOCK_SIZE, 0);
        let mut data = b"hello".to_vec();
        data.resize(BLOCK_SIZE, SUB);

        let mut wire = packet(&block0, 0);
        wire.extend(packet(&data, 1));
        wire.extend([EOT, EOT]);
        wire.extend(packet(&[0; BLOCK_SIZE], 0));

        let (got, name, size) = receive(&mut Script::new(wire)).unwrap();
        assert_eq!((name.as_str(), size), ("hello.txt", 5));
        assert_eq!(got, b"hello");
    }

    #[test]
    fn a_name_that_is_not_utf8_is_not_the_end_of_the_batch() {
        let mut block = b"caf\xE9.txt\x0012".to_vec();
        block.resize(BLOCK_SIZE, 0);
        assert_eq!(
            parse_block0(&block),
            Some(("caf\u{FFFD}.txt".to_string(), 12))
        );
    }

    #[test]
    fn prop_ymodem_parse_block0_never_panics() {
        check("prop_ymodem_parse_block0_never_panics", 300, |rng| {
            let len = rng.len_upto(200);
            let data = rng.bytes_biased(len, b"\0 0123456789a\xC3\xA9");
            let _ = parse_block0(&data);
        });
    }

    /// The sender's replies a receiver gives when all goes well.
    fn happy_responses(blocks: usize) -> Vec<u8> {
        let mut r = vec![CRC_INIT, ACK, CRC_INIT];
        r.extend(std::iter::repeat(ACK).take(blocks));
        r.extend_from_slice(&[NAK, ACK, CRC_INIT, ACK]);
        r
    }

    fn receive(script: &mut Script) -> Result<(Vec<u8>, String, usize), YmodemError> {
        receive_ymodem(|_: &[u8]| Ok(()), |n, t| script.recv(n, t), |_, _| {})
    }

    /// send → receive: what `send_ymodem` writes decodes to the exact file,
    /// name and size.
    #[test]
    fn prop_ymodem_send_receive_roundtrip() {
        check("prop_ymodem_send_receive_roundtrip", 120, |rng| {
            let data = payload(rng);
            let name = file_name(rng);
            let name = fitting_prefix(&name, 100);
            let mut responses = Script::new(happy_responses(split_into_blocks(&data).len()));
            let mut wire = Vec::new();
            send_ymodem(
                &data,
                name,
                |b: &[u8]| {
                    wire.extend_from_slice(b);
                    Ok(())
                },
                |n, t| responses.recv(n, t),
                |_, _| {},
            )
            .unwrap();
            let (got, got_name, got_size) = receive(&mut Script::new(wire)).unwrap();
            assert_eq!(got_name, name);
            assert_eq!(got_size, data.len());
            assert!(got == data, "{} bytes in, {} out", data.len(), got.len());
        });
    }

    /// A damaged stream never panics, and never yields a file that was not
    /// sent: whatever comes back is a prefix of the file, under its own name.
    #[test]
    fn prop_ymodem_receiver_rejects_corruption() {
        check("prop_ymodem_receiver_rejects_corruption", 150, |rng| {
            let len = rng.len_upto(4000);
            let data = rng.bytes(len);
            let name = "f.bin";
            let mut wire = build_packet(&build_block0(name, data.len()), 0, false);
            if rng.one_in(6) {
                rng.mutate(&mut wire);
            }
            for (i, (block, large)) in split_into_blocks(&data).iter().enumerate() {
                let mut p = build_packet(block, (i + 1) as u8, *large);
                if rng.one_in(3) {
                    rng.mutate(&mut p);
                }
                if rng.one_in(6) {
                    let n = rng.len_upto(20);
                    wire.extend(rng.bytes_biased(n, &[SOH, STX, EOT, CAN]));
                }
                wire.extend(p);
            }
            wire.extend_from_slice(&[EOT, EOT]);
            wire.extend(build_packet(&[0u8; BLOCK_SIZE], 0, false));
            let script_rng = Rng::new(rng.next_u64());
            let result = receive(&mut Script::with_timeouts(wire, script_rng, 60));
            if let Ok((got, got_name, size)) = result {
                if got_name.is_empty() {
                    return; // read the (damaged) block 0 as end-of-batch
                }
                assert_eq!((got_name.as_str(), size), (name, data.len()));
                assert!(
                    data.starts_with(&got),
                    "accepted data that was not sent: {}",
                    hex(&got)
                );
            }
        });
    }

    #[test]
    fn prop_ymodem_arbitrary_bytes_never_panic() {
        check("prop_ymodem_arbitrary_bytes_never_panic", 200, |rng| {
            let len = rng.len_upto(2000);
            let stream =
                rng.bytes_biased(len, &[SOH, STX, EOT, ACK, NAK, CAN, CRC_INIT, 0x00, 0xFF]);
            let _ = receive(&mut Script::with_timeouts(
                stream.clone(),
                Rng::new(rng.next_u64()),
                30,
            ));
            let n = rng.len_upto(1500);
            let data = rng.bytes(n);
            let mut responses = Script::with_timeouts(stream, Rng::new(rng.next_u64()), 30);
            let _ = send_ymodem(
                &data,
                "x",
                |_: &[u8]| Ok(()),
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
        });
    }

    /// Two live engines; one data-block ACK is lost on the line. The receiver
    /// must ACK the resent duplicate and the transfer must succeed.
    #[test]
    fn prop_ymodem_lost_ack_recovers() {
        check("prop_ymodem_lost_ack_recovers", 12, |rng| {
            let len = rng.range(1, 4000);
            let data = rng.bytes(len);
            let blocks = split_into_blocks(&data).len();
            let drop_ack = rng.range(1, blocks);
            let (to_rx, to_tx) = (Wire::default(), Wire::default());
            let sender = {
                let (to_rx, to_tx, data) = (to_rx.clone(), to_tx.clone(), data.clone());
                std::thread::spawn(move || {
                    send_ymodem(
                        &data,
                        "f.bin",
                        |b: &[u8]| {
                            to_rx.send(b);
                            Ok(())
                        },
                        |n, _| to_tx.recv(n, Duration::from_millis(30)),
                        |_, _| {},
                    )
                })
            };
            let mut acks = 0;
            let received = receive_ymodem(
                |b: &[u8]| {
                    if b == [ACK] {
                        acks += 1;
                        if acks == drop_ack {
                            return Ok(()); // lost on the line
                        }
                    }
                    to_tx.send(b);
                    Ok(())
                },
                |n, _| to_rx.recv(n, Duration::from_secs(1)),
                |_, _| {},
            );
            let sent = sender.join().unwrap();
            assert!(
                sent.is_ok(),
                "ACK {drop_ack} of {blocks} lost: sender {sent:?}"
            );
            assert!(received.unwrap().0 == data);
        });
    }
}
