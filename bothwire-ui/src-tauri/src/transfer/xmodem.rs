//! XMODEM file transfer protocol.
//!
//! Supports:
//! - Standard XMODEM with 128-byte blocks and 8-bit checksum
//! - XMODEM-CRC with 128-byte blocks and CRC-16
//! - XMODEM-1K with 1024-byte blocks and CRC-16
//!
//! The protocol operates on byte streams via `send` and `receive` callbacks,
//! making it testable without serial hardware.

use super::crc::crc16_xmodem;

// Protocol constants
pub const SOH: u8 = 0x01; // 128-byte block header
pub const STX: u8 = 0x02; // 1024-byte block header
pub const EOT: u8 = 0x04; // End of transmission
pub const ACK: u8 = 0x06; // Acknowledge
pub const NAK: u8 = 0x15; // Negative acknowledge
pub const CAN: u8 = 0x18; // Cancel
pub const SUB: u8 = 0x1A; // Padding byte (Ctrl-Z)
pub const CRC_INIT: u8 = 0x43; // 'C' -- request CRC mode

pub const BLOCK_SIZE: usize = 128;
pub const LARGE_BLOCK_SIZE: usize = 1024;
const MAX_RETRIES: usize = 10;

/// XMODEM transfer mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XmodemMode {
    /// Standard: 128-byte blocks, 8-bit checksum
    Checksum,
    /// CRC: 128-byte blocks, CRC-16
    Crc,
    /// 1K: 1024-byte blocks, CRC-16
    OneK,
}

/// Compute 8-bit checksum (sum of all bytes, wrapping).
pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// Split data into XMODEM 128-byte blocks, padding the last with SUB (0x1A).
pub fn split_into_blocks(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut offset = 0;
    while offset < data.len() {
        let end = std::cmp::min(offset + BLOCK_SIZE, data.len());
        let mut block = data[offset..end].to_vec();
        // Pad last block
        while block.len() < BLOCK_SIZE {
            block.push(SUB);
        }
        blocks.push(block);
        offset += BLOCK_SIZE;
    }
    blocks
}

/// Split data into 1K blocks for XMODEM-1K. Uses 1024-byte blocks (STX)
/// except the last block which uses 128-byte (SOH) if it fits.
pub fn split_into_1k_blocks(data: &[u8]) -> Vec<(Vec<u8>, bool)> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut offset = 0;
    while offset < data.len() {
        let remaining = data.len() - offset;
        if remaining > BLOCK_SIZE {
            // Use large block
            let end = std::cmp::min(offset + LARGE_BLOCK_SIZE, data.len());
            let mut block = data[offset..end].to_vec();
            while block.len() < LARGE_BLOCK_SIZE {
                block.push(SUB);
            }
            blocks.push((block, true)); // is_large = true
            offset += LARGE_BLOCK_SIZE;
        } else {
            // Use small block for final portion
            let mut block = data[offset..data.len()].to_vec();
            while block.len() < BLOCK_SIZE {
                block.push(SUB);
            }
            blocks.push((block, false)); // is_large = false
            offset += BLOCK_SIZE;
        }
    }
    blocks
}

/// Build an XMODEM packet with checksum.
/// Format: SOH + seq + ~seq + 128 bytes + checksum(1)
pub fn build_packet_checksum(data: &[u8], seq: u8) -> Vec<u8> {
    let mut packet = vec![SOH, seq, !seq];
    packet.extend_from_slice(data);
    packet.push(checksum(data));
    packet
}

/// Build an XMODEM packet with CRC-16.
/// Format: SOH/STX + seq + ~seq + data + CRC-hi + CRC-lo
pub fn build_packet_crc(data: &[u8], seq: u8, is_large: bool) -> Vec<u8> {
    let header = if is_large { STX } else { SOH };
    let mut packet = vec![header, seq, !seq];
    packet.extend_from_slice(data);
    let crc = crc16_xmodem(data);
    packet.push((crc >> 8) as u8);
    packet.push((crc & 0xFF) as u8);
    packet
}

/// Error type for XMODEM transfers.
#[derive(Debug, Clone)]
pub enum XmodemError {
    Timeout(String),
    CancelledByRemote,
    TooManyRetries(u32),
    SendFailed(String),
    ChecksumError,
    SequenceError,
    IoError(String),
}

impl std::fmt::Display for XmodemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(msg) => write!(f, "Timeout: {}", msg),
            Self::CancelledByRemote => write!(f, "Transfer cancelled by remote"),
            Self::TooManyRetries(block) => write!(f, "Too many retries on block {}", block),
            Self::SendFailed(msg) => write!(f, "Send failed: {}", msg),
            Self::ChecksumError => write!(f, "Checksum error"),
            Self::SequenceError => write!(f, "Sequence number error"),
            Self::IoError(msg) => write!(f, "I/O error: {}", msg),
        }
    }
}

/// Callback-based XMODEM sender.
///
/// `send_fn`: sends bytes to the remote side
/// `recv_fn`: receives bytes from the remote side (returns None on timeout)
/// `progress_fn`: called with (block_number, total_blocks) on each block sent
pub fn send_xmodem<S, R, P>(
    data: &[u8],
    mode: XmodemMode,
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<(), XmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    if data.is_empty() {
        // Nothing to send -- just send EOT
        send_fn(&[EOT]).map_err(XmodemError::SendFailed)?;
        return Ok(());
    }

    // Wait for receiver's initiation byte
    let expected_init = match mode {
        XmodemMode::Checksum => NAK,
        XmodemMode::Crc | XmodemMode::OneK => CRC_INIT,
    };

    let mut got_init = false;
    for _ in 0..60 {
        if let Some(bytes) = recv_fn(1, std::time::Duration::from_secs(1)) {
            if !bytes.is_empty() {
                if bytes[0] == expected_init {
                    got_init = true;
                    break;
                } else if bytes[0] == CAN {
                    return Err(XmodemError::CancelledByRemote);
                }
            }
        }
    }
    if !got_init {
        return Err(XmodemError::Timeout(
            "waiting for receiver initiation".into(),
        ));
    }

    // Build blocks based on mode
    match mode {
        XmodemMode::Checksum => {
            let blocks = split_into_blocks(data);
            let total = blocks.len() as u32;
            let mut seq: u8 = 1;
            for (i, block) in blocks.iter().enumerate() {
                let mut retries = 0;
                while retries < MAX_RETRIES {
                    let packet = build_packet_checksum(block, seq);
                    send_fn(&packet).map_err(XmodemError::SendFailed)?;

                    if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
                        if !resp.is_empty() {
                            match resp[0] {
                                ACK => break,
                                NAK => {
                                    retries += 1;
                                    continue;
                                }
                                CAN => return Err(XmodemError::CancelledByRemote),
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
                    return Err(XmodemError::TooManyRetries(i as u32 + 1));
                }
                seq = seq.wrapping_add(1);
                progress_fn(i as u32 + 1, total);
            }
        }
        XmodemMode::Crc => {
            let blocks = split_into_blocks(data);
            let total = blocks.len() as u32;
            let mut seq: u8 = 1;
            for (i, block) in blocks.iter().enumerate() {
                let mut retries = 0;
                while retries < MAX_RETRIES {
                    let packet = build_packet_crc(block, seq, false);
                    send_fn(&packet).map_err(XmodemError::SendFailed)?;

                    if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
                        if !resp.is_empty() {
                            match resp[0] {
                                ACK => break,
                                NAK | CRC_INIT => {
                                    retries += 1;
                                    continue;
                                }
                                CAN => return Err(XmodemError::CancelledByRemote),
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
                    return Err(XmodemError::TooManyRetries(i as u32 + 1));
                }
                seq = seq.wrapping_add(1);
                progress_fn(i as u32 + 1, total);
            }
        }
        XmodemMode::OneK => {
            let blocks = split_into_1k_blocks(data);
            let total = blocks.len() as u32;
            let mut seq: u8 = 1;
            for (i, (block, is_large)) in blocks.iter().enumerate() {
                let mut retries = 0;
                while retries < MAX_RETRIES {
                    let packet = build_packet_crc(block, seq, *is_large);
                    send_fn(&packet).map_err(XmodemError::SendFailed)?;

                    if let Some(resp) = recv_fn(1, std::time::Duration::from_secs(10)) {
                        if !resp.is_empty() {
                            match resp[0] {
                                ACK => break,
                                NAK | CRC_INIT => {
                                    retries += 1;
                                    continue;
                                }
                                CAN => return Err(XmodemError::CancelledByRemote),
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
                    return Err(XmodemError::TooManyRetries(i as u32 + 1));
                }
                seq = seq.wrapping_add(1);
                progress_fn(i as u32 + 1, total);
            }
        }
    }

    // Send EOT
    send_fn(&[EOT]).map_err(XmodemError::SendFailed)?;
    let _ = recv_fn(1, std::time::Duration::from_secs(10)); // Wait for ACK

    Ok(())
}

/// Callback-based XMODEM receiver.
///
/// Returns the received file data (with SUB padding stripped from the end).
pub fn receive_xmodem<S, R, P>(
    mode: XmodemMode,
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<Vec<u8>, XmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, std::time::Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    let use_crc = mode != XmodemMode::Checksum;

    // Send initial byte to start transfer
    let init_byte = if use_crc { CRC_INIT } else { NAK };
    send_fn(&[init_byte]).map_err(XmodemError::SendFailed)?;

    let mut file_data = Vec::new();
    let mut expected_seq: u8 = 1;
    let mut block_count: u32 = 0;

    loop {
        // Wait for header byte
        let header = match recv_fn(1, std::time::Duration::from_secs(10)) {
            Some(bytes) if !bytes.is_empty() => bytes[0],
            _ => return Err(XmodemError::Timeout("waiting for data".into())),
        };

        match header {
            EOT => {
                send_fn(&[ACK]).map_err(XmodemError::SendFailed)?;
                break;
            }
            CAN => return Err(XmodemError::CancelledByRemote),
            SOH | STX => {
                let block_size = if header == STX {
                    LARGE_BLOCK_SIZE
                } else {
                    BLOCK_SIZE
                };
                let check_size = if use_crc { 2 } else { 1 };
                let read_size = 2 + block_size + check_size; // seq + ~seq + data + check

                let block_data = match recv_fn(read_size, std::time::Duration::from_secs(10)) {
                    Some(bytes) if bytes.len() == read_size => bytes,
                    _ => {
                        send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                        continue;
                    }
                };

                let seq = block_data[0];
                let seq_comp = block_data[1];
                let payload = &block_data[2..2 + block_size];

                // Validate the block number's complement here and the number
                // itself after the checksum: a duplicate needs telling apart.
                if seq.wrapping_add(seq_comp) != 0xFF {
                    send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                    continue;
                }

                // Validate checksum/CRC
                if use_crc {
                    let recv_crc = ((block_data[2 + block_size] as u16) << 8)
                        | (block_data[2 + block_size + 1] as u16);
                    let calc_crc = crc16_xmodem(payload);
                    if recv_crc != calc_crc {
                        send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                        continue;
                    }
                } else {
                    let recv_cksum = block_data[2 + block_size];
                    let calc_cksum = checksum(payload);
                    if recv_cksum != calc_cksum {
                        send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                        continue;
                    }
                }

                if seq != expected_seq {
                    // A resend of the block just accepted means our ACK was
                    // lost: ACK it again and drop the copy. NAKing it (as this
                    // used to) made the sender resend it until it gave up
                    // with TooManyRetries (gh #317).
                    let reply = if block_count > 0 && seq == expected_seq.wrapping_sub(1) {
                        ACK
                    } else {
                        NAK
                    };
                    send_fn(&[reply]).map_err(XmodemError::SendFailed)?;
                    continue;
                }

                file_data.extend_from_slice(payload);
                send_fn(&[ACK]).map_err(XmodemError::SendFailed)?;

                expected_seq = expected_seq.wrapping_add(1);
                block_count += 1;
                progress_fn(block_count, block_count); // total unknown during receive
            }
            _ => {
                send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
            }
        }
    }

    // Strip trailing SUB padding
    while file_data.last() == Some(&SUB) {
        file_data.pop();
    }

    Ok(file_data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    // ---- Checksum tests (ported from XmodemTransferTests.swift) ----

    #[test]
    fn test_checksum_empty() {
        assert_eq!(checksum(&[]), 0);
    }

    #[test]
    fn test_checksum_single_byte() {
        assert_eq!(checksum(&[0x41]), 0x41);
    }

    #[test]
    fn test_checksum_wraps_at_256() {
        assert_eq!(checksum(&[0xFF, 0x01]), 0x00);
        assert_eq!(checksum(&[0xFF, 0x02]), 0x01);
    }

    #[test]
    fn test_checksum_known_value() {
        assert_eq!(checksum(&[1, 2, 3, 4, 5]), 15);
    }

    #[test]
    fn test_checksum_full_block() {
        let block = vec![1u8; 128];
        assert_eq!(checksum(&block), 128); // 1*128 = 128
    }

    // ---- Block splitting tests ----

    #[test]
    fn test_split_into_blocks_empty() {
        assert_eq!(split_into_blocks(&[]).len(), 0);
    }

    #[test]
    fn test_split_into_blocks_single_byte() {
        let blocks = split_into_blocks(&[0x41]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].len(), 128);
        assert_eq!(blocks[0][0], 0x41);
        // Remaining are SUB padding
        for (i, &b) in blocks[0].iter().enumerate().skip(1) {
            assert_eq!(b, SUB, "Byte {} should be SUB", i);
        }
    }

    #[test]
    fn test_split_into_blocks_exact_block_size() {
        let data = vec![0x42u8; 128];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0], data);
    }

    #[test]
    fn test_split_into_blocks_multiple_exact() {
        let data = vec![0x43u8; 256];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0], vec![0x43u8; 128]);
        assert_eq!(blocks[1], vec![0x43u8; 128]);
    }

    #[test]
    fn test_split_into_blocks_partial_last_block() {
        let data = vec![0x44u8; 130];
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0], vec![0x44u8; 128]);
        assert_eq!(blocks[1].len(), 128);
        assert_eq!(blocks[1][0], 0x44);
        assert_eq!(blocks[1][1], 0x44);
        for (i, &b) in blocks[1].iter().enumerate().skip(2) {
            assert_eq!(b, SUB, "Byte {} should be SUB", i);
        }
    }

    // ---- Packet structure tests ----

    #[test]
    fn test_packet_structure_checksum() {
        let data = vec![0x61u8; 128]; // 'a' x 128
        let packet = build_packet_checksum(&data, 1);
        assert_eq!(packet.len(), 132); // SOH + seq + ~seq + 128 + checksum
        assert_eq!(packet[0], SOH);
        assert_eq!(packet[1], 1);
        assert_eq!(packet[2], 0xFE); // ~1
        assert_eq!(&packet[3..131], &data[..]);
        let expected_cksum = data.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(packet[131], expected_cksum);
    }

    #[test]
    fn test_packet_structure_crc() {
        let data = vec![0x55u8; 128];
        let packet = build_packet_crc(&data, 3, false);
        assert_eq!(packet.len(), 133); // SOH + seq + ~seq + 128 + CRC(2)
        assert_eq!(packet[0], SOH);
        assert_eq!(packet[1], 3);
        assert_eq!(packet[2], 0xFC); // ~3
        let crc = crc16_xmodem(&data);
        assert_eq!(packet[131], (crc >> 8) as u8);
        assert_eq!(packet[132], (crc & 0xFF) as u8);
    }

    #[test]
    fn test_padding_with_sub() {
        let data = vec![0x41, 0x42, 0x43]; // 3 bytes
        let blocks = split_into_blocks(&data);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].len(), 128);
        assert_eq!(blocks[0][0], 0x41);
        assert_eq!(blocks[0][1], 0x42);
        assert_eq!(blocks[0][2], 0x43);
        for &b in blocks[0].iter().skip(3) {
            assert_eq!(b, SUB);
        }
    }

    // ---- Loopback test using channels ----

    /// Simulates a pair of XMODEM endpoints connected back-to-back.
    fn run_loopback(data: &[u8], mode: XmodemMode) -> Result<Vec<u8>, String> {
        // Shared buffers: sender_rx = what sender receives, receiver_rx = what receiver receives
        let sender_rx: Arc<Mutex<VecDeque<u8>>> = Arc::new(Mutex::new(VecDeque::new()));
        let receiver_rx: Arc<Mutex<VecDeque<u8>>> = Arc::new(Mutex::new(VecDeque::new()));

        let data_owned = data.to_vec();
        let sender_rx_clone = sender_rx.clone();
        let receiver_rx_clone = receiver_rx.clone();

        // Run sender in a thread
        let sender_handle = {
            let sender_rx = sender_rx.clone();
            let receiver_rx = receiver_rx.clone();
            std::thread::spawn(move || {
                send_xmodem(
                    &data_owned,
                    mode,
                    |bytes| {
                        // Sender sends -> goes to receiver's RX buffer
                        receiver_rx.lock().unwrap().extend(bytes);
                        Ok(())
                    },
                    |count, timeout| {
                        // Sender receives -> reads from sender's RX buffer
                        let deadline = std::time::Instant::now() + timeout;
                        loop {
                            {
                                let mut buf = sender_rx.lock().unwrap();
                                if buf.len() >= count {
                                    let result: Vec<u8> = buf.drain(..count).collect();
                                    return Some(result);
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

        // Run receiver in a thread
        let receiver_handle = {
            std::thread::spawn(move || {
                receive_xmodem(
                    mode,
                    |bytes| {
                        // Receiver sends -> goes to sender's RX buffer
                        sender_rx_clone.lock().unwrap().extend(bytes);
                        Ok(())
                    },
                    |count, timeout| {
                        let deadline = std::time::Instant::now() + timeout;
                        loop {
                            {
                                let mut buf = receiver_rx_clone.lock().unwrap();
                                if buf.len() >= count {
                                    let result: Vec<u8> = buf.drain(..count).collect();
                                    return Some(result);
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
        let input = b"Hello, XMODEM!";
        let output = run_loopback(input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_exact_128_bytes() {
        let input = vec![0x55u8; 128];
        let output = run_loopback(&input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_multi_block() {
        let input: Vec<u8> = (0..300).map(|i| (i % 256) as u8).collect();
        let output = run_loopback(&input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_all_byte_values() {
        let input: Vec<u8> = (0..256).map(|i| i as u8).collect();
        let output = run_loopback(&input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_loopback_crc_mode() {
        let input = b"CRC mode test data";
        let output = run_loopback(input, XmodemMode::Crc).unwrap();
        assert_eq!(output, input.to_vec());
    }

    #[test]
    fn test_loopback_1k_mode() {
        let input: Vec<u8> = (0..3000).map(|i| (i % 256) as u8).collect();
        let output = run_loopback(&input, XmodemMode::OneK).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_sub_padding_stripped() {
        let input = vec![0x41, 0x42, 0x43]; // 3-byte file
        let output = run_loopback(&input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, input);
        assert_eq!(output.len(), 3, "Trailing SUB padding should be stripped");
    }

    #[test]
    fn test_known_limitation_trailing_sub() {
        // XMODEM cannot distinguish real trailing 0x1A from padding
        let input = vec![0x41, SUB];
        let output = run_loopback(&input, XmodemMode::Checksum).unwrap();
        assert_eq!(output, vec![0x41]); // trailing SUB stripped
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, Rng};
    use crate::transfer::prop_support::{payload, Script, Wire};
    use std::time::Duration;

    const MODES: [XmodemMode; 3] = [XmodemMode::Checksum, XmodemMode::Crc, XmodemMode::OneK];

    fn strip_sub(data: &[u8]) -> Vec<u8> {
        let end = data.iter().rposition(|&b| b != SUB).map_or(0, |i| i + 1);
        data[..end].to_vec()
    }

    /// The encode side: the packets a sender emits for `data`, in order, each
    /// with the payload it carries.
    fn packets(data: &[u8], mode: XmodemMode) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut seq = 1u8;
        let blocks: Vec<(Vec<u8>, bool)> = match mode {
            XmodemMode::OneK => split_into_1k_blocks(data),
            _ => split_into_blocks(data)
                .into_iter()
                .map(|b| (b, false))
                .collect(),
        };
        blocks
            .into_iter()
            .map(|(block, large)| {
                let p = match mode {
                    XmodemMode::Checksum => build_packet_checksum(&block, seq),
                    _ => build_packet_crc(&block, seq, large),
                };
                seq = seq.wrapping_add(1);
                (p, block)
            })
            .collect()
    }

    fn receive(mode: XmodemMode, script: &mut Script) -> (Result<Vec<u8>, XmodemError>, Vec<u8>) {
        let mut sent = Vec::new();
        let result = receive_xmodem(
            mode,
            |b: &[u8]| {
                sent.extend_from_slice(b);
                Ok(())
            },
            |n, t| script.recv(n, t),
            |_, _| {},
        );
        (result, sent)
    }

    /// encode → decode: the packets for any data, then EOT, decode to the data
    /// (less the SUB padding XMODEM cannot tell from data), every block ACKed.
    #[test]
    fn prop_xmodem_block_roundtrip() {
        check("prop_xmodem_block_roundtrip", 120, |rng| {
            let mode = *rng.pick(&MODES);
            let data = payload(rng);
            let pkts = packets(&data, mode);
            let mut wire: Vec<u8> = pkts.iter().flat_map(|(p, _)| p.clone()).collect();
            wire.push(EOT);
            let (result, sent) = receive(mode, &mut Script::new(wire));
            let got = result.unwrap_or_else(|e| panic!("{mode:?}, {} bytes: {e}", data.len()));
            assert_eq!(got, strip_sub(&data), "{mode:?}");
            let init = if mode == XmodemMode::Checksum {
                NAK
            } else {
                CRC_INIT
            };
            let mut want = vec![init];
            want.extend(std::iter::repeat(ACK).take(pkts.len() + 1));
            assert_eq!(sent, want, "{mode:?}: receiver replies");
        });
    }

    /// send → receive: what `send_xmodem` writes, against a receiver that ACKs
    /// everything, is exactly those packets, and `receive_xmodem` decodes it.
    #[test]
    fn prop_xmodem_send_receive_roundtrip() {
        check("prop_xmodem_send_receive_roundtrip", 120, |rng| {
            let mode = *rng.pick(&MODES);
            let data = payload(rng);
            let init = if mode == XmodemMode::Checksum {
                NAK
            } else {
                CRC_INIT
            };
            let mut wire = Vec::new();
            let mut calls = 0;
            send_xmodem(
                &data,
                mode,
                |b: &[u8]| {
                    wire.extend_from_slice(b);
                    Ok(())
                },
                |_, _| {
                    calls += 1;
                    Some(vec![if calls == 1 { init } else { ACK }])
                },
                |_, _| {},
            )
            .unwrap();
            let mut want: Vec<u8> = packets(&data, mode)
                .into_iter()
                .flat_map(|(p, _)| p)
                .collect();
            want.push(EOT);
            assert!(
                wire == want,
                "{mode:?}: sender output differs from the packets"
            );
            let (result, _) = receive(mode, &mut Script::new(wire));
            assert_eq!(result.unwrap(), strip_sub(&data), "{mode:?}");
        });
    }

    /// A damaged stream (bit flips, dropped / inserted / duplicated bytes,
    /// line noise, timeouts) never panics, and with a CRC never yields data
    /// that was not sent: whatever comes back is the first `k` blocks.
    #[test]
    fn prop_xmodem_receiver_rejects_corruption() {
        check("prop_xmodem_receiver_rejects_corruption", 150, |rng| {
            let mode = *rng.pick(&MODES);
            let len = rng.len_upto(3000);
            let data = rng.bytes(len);
            let pkts = packets(&data, mode);
            let mut wire = Vec::new();
            for (p, _) in &pkts {
                let mut p = p.clone();
                if rng.one_in(3) {
                    rng.mutate(&mut p);
                }
                if rng.one_in(6) {
                    let n = rng.len_upto(20);
                    wire.extend(rng.bytes_biased(n, &[SOH, STX, EOT, CAN]));
                }
                wire.extend(p);
            }
            if rng.bool() {
                wire.push(EOT);
            }
            let script_rng = Rng::new(rng.next_u64());
            let mut script = Script::with_timeouts(wire, script_rng, 50);
            let (result, _) = receive(mode, &mut script);
            if let (Ok(got), true) = (result, mode != XmodemMode::Checksum) {
                let ok = (0..=pkts.len()).any(|k| {
                    let prefix: Vec<u8> = pkts[..k].iter().flat_map(|(_, b)| b.clone()).collect();
                    strip_sub(&prefix) == got
                });
                assert!(
                    ok,
                    "{mode:?}: accepted data that is no prefix of the blocks: {}",
                    hex(&got)
                );
            }
        });
    }

    #[test]
    fn prop_xmodem_arbitrary_bytes_never_panic() {
        check("prop_xmodem_arbitrary_bytes_never_panic", 200, |rng| {
            let mode = *rng.pick(&MODES);
            let len = rng.len_upto(2000);
            let favourites = [SOH, STX, EOT, ACK, NAK, CAN, CRC_INIT, 0x01, 0xFE];
            let stream = rng.bytes_biased(len, &favourites);
            let script_rng = Rng::new(rng.next_u64());
            let _ = receive(
                mode,
                &mut Script::with_timeouts(stream.clone(), script_rng, 30),
            );

            // The sender against a receiver answering garbage.
            let n = rng.len_upto(1500);
            let data = rng.bytes(n);
            let mut responses = Script::with_timeouts(stream, Rng::new(rng.next_u64()), 30);
            let _ = send_xmodem(
                &data,
                mode,
                |_: &[u8]| Ok(()),
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
        });
    }

    /// Two live engines on an in-memory line; one of the receiver's block ACKs
    /// is lost, so the sender times out and resends that block. The receiver
    /// must ACK the duplicate (XMODEM's rule) and the transfer must succeed.
    #[test]
    fn prop_xmodem_lost_ack_recovers() {
        check("prop_xmodem_lost_ack_recovers", 12, |rng| {
            let mode = *rng.pick(&MODES);
            let len = rng.range(1, 3000);
            let data = rng.bytes(len);
            let blocks = packets(&data, mode).len();
            let drop_ack = rng.range(1, blocks); // the n-th block ACK is lost
            let (to_rx, to_tx) = (Wire::default(), Wire::default());

            let sender = {
                let (to_rx, to_tx, data) = (to_rx.clone(), to_tx.clone(), data.clone());
                std::thread::spawn(move || {
                    send_xmodem(
                        &data,
                        mode,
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
            let received = receive_xmodem(
                mode,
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
                "{mode:?}, ACK {drop_ack} of {blocks} lost: sender {sent:?}"
            );
            assert_eq!(received.unwrap(), strip_sub(&data), "{mode:?}");
        });
    }
}
