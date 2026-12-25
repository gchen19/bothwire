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
use super::line::CANCEL_SEQUENCE;
use super::xmodem::{
    drop_answers, drop_rest, is_console, is_end, listen, read_after_eot, read_answer, read_block,
    read_control, send_block, send_end, wait_for, wait_for_request, Check, Problems, XmodemError,
    XmodemMode, ACK, BLOCK_SIZE, CRC_INIT, EOT, LARGE_BLOCK_SIZE, NAK, SILENCE_ANSWERED_AFTER, SOH,
    STX, SUB,
};
use super::ReceivedFile;
use std::time::Duration;

pub type YmodemError = XmodemError;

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
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    // Step 1: Wait for the device to ask.
    wait_for_request(XmodemMode::Crc, &mut recv_fn)?;

    // Step 2: Send Block 0 (metadata). The device may still be asking for it.
    let block0 = build_packet(&build_block0(file_name, data.len()), 0x00, false);
    let mut quiet = send_block(&block0, 0, Duration::ZERO, &mut send_fn, &mut recv_fn)?;

    // Wait for the 'C' that asks for the data. If it was lost, the block may as well be
    // sent: a device that is not ready asks for it again.
    wait_for(&mut recv_fn, &[CRC_INIT, NAK], Duration::from_secs(10))?;

    // Step 3: Send data blocks
    let blocks = split_into_blocks(data);
    let total = blocks.len() as u32;
    for (i, (block, is_large)) in blocks.iter().enumerate() {
        let number = i as u32 + 1;
        let packet = build_packet(block, number as u8, *is_large);
        quiet = send_block(&packet, number, quiet, &mut send_fn, &mut recv_fn)?;
        progress_fn(number, total);
    }

    // Step 4: The end of the file, and then of the batch: a null Block 0, once a 'C' asks
    // for the next file. If the ACK of the end was lost, the 'C' still says that it was
    // accepted, but then the null block has to be acknowledged.
    let null_packet = build_packet(&[0x00; BLOCK_SIZE], 0x00, false);
    let mut confirmed = false;
    for _ in 0..3 {
        if !confirmed {
            confirmed = send_end(true, quiet, &mut send_fn, &mut recv_fn)? == ACK;
            // Not every device asks. One whose 'C' was lost does so again after 10 s or
            // more.
            let asked = !confirmed
                || wait_for(&mut recv_fn, &[CRC_INIT], Duration::from_secs(15))?.is_some();
            if !asked {
                return Ok(());
            }
            drop_answers(&mut recv_fn, Duration::ZERO)?;
        }
        if send_fn(&null_packet).is_err() {
            break;
        }
        match read_answer(&mut recv_fn, Duration::from_secs(10))? {
            Some(ACK) => return Ok(()),
            // The device has the file and is gone.
            None if confirmed => return Ok(()),
            _ => {}
        }
    }
    if confirmed {
        Ok(())
    } else {
        Err(YmodemError::EndNotConfirmed)
    }
}

/// How often a sender is asked to start, and how long it has to answer.
const MAX_REQUESTS: u32 = 20;
const REQUEST_INTERVAL: Duration = Duration::from_secs(3);

/// Ask for the file until its Block 0 has arrived whole, and return its data. The
/// sender may not run yet: the shell can still be echoing the command, and our
/// request with it.
fn receive_block0<S, R>(send_fn: &mut S, recv_fn: &mut R) -> Result<Vec<u8>, YmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let mut problem = YmodemError::Timeout("waiting for Block 0".into());
    for _ in 0..MAX_REQUESTS {
        send_fn(&[CRC_INIT]).map_err(YmodemError::SendFailed)?;
        if wait_for(recv_fn, &[SOH], REQUEST_INTERVAL)?.is_none() {
            continue;
        }
        match read_block(SOH, Check::Crc, recv_fn) {
            Some(block) if block.number == 0 => return Ok(block.data),
            Some(_) => problem = YmodemError::SequenceError,
            None => problem = YmodemError::ChecksumError,
        }
        drop_rest(recv_fn, Vec::new())?;
    }
    Err(problem)
}

/// Ask for the next file and acknowledge the block that says there is none. lrzsz's `sb`
/// prints a CR before it, and without the ACK leaves its console blocked until it gives
/// up (gh #392). Whatever happens here, the file is complete. `more_files` is set if the
/// sender offers another.
fn end_batch<S, R>(
    send_fn: &mut S,
    recv_fn: &mut R,
    more_files: &mut bool,
) -> Result<(), YmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    for _ in 0..4 {
        send_fn(&[CRC_INIT]).map_err(YmodemError::SendFailed)?;
        let mut heard = Vec::new();
        let next = wait_for(
            &mut listen(recv_fn, &mut heard),
            &[SOH, EOT],
            REQUEST_INTERVAL,
        )?;
        match next {
            Some(SOH) => match read_block(SOH, Check::Crc, recv_fn) {
                // The sender knows by now that the file arrived, so it does no harm if
                // this one is lost.
                Some(block) if parse_block0(&block.data).is_none() => {
                    return send_fn(&[ACK]).map_err(YmodemError::SendFailed);
                }
                // Another file, which we do not take. The sender would wait for our answer.
                Some(block) => {
                    *more_files = block.number == 0;
                    send_fn(&CANCEL_SEQUENCE).map_err(YmodemError::SendFailed)?;
                    drop_rest(recv_fn, Vec::new())?;
                    return Ok(());
                }
                None => drop(drop_rest(recv_fn, Vec::new())?),
            },
            // Our ACK was lost.
            Some(_) => send_fn(&[ACK]).map_err(YmodemError::SendFailed)?,
            // That sender knows no other files, and its shell gets what we send.
            None if is_console(&heard) => break,
            None => {}
        }
    }
    Ok(())
}

/// Receive a file via YMODEM.
pub fn receive_ymodem<S, R, P>(
    mut send_fn: S,
    mut recv_fn: R,
    mut progress_fn: P,
) -> Result<ReceivedFile, YmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    let block0 = receive_block0(&mut send_fn, &mut recv_fn)?;

    // Parse metadata
    let (file_name, file_size) = match parse_block0(&block0) {
        Some(meta) => meta,
        None => {
            // Null block = end of batch
            send_fn(&[ACK]).map_err(YmodemError::SendFailed)?;
            return Ok(ReceivedFile {
                name: String::new(),
                size: 0,
                data: Vec::new(),
                more_files: false,
            });
        }
    };

    // ACK Block 0 + send 'C' to start data transfer
    send_fn(&[ACK, CRC_INIT]).map_err(YmodemError::SendFailed)?;

    // Receive data blocks
    let mut file_data = Vec::new();
    let mut expected_seq: u8 = 1;
    let mut block_count: u32 = 0;
    let mut problems = Problems::default();
    let mut end_refused = false;

    let after_end = loop {
        // 0 is also what a sender that does not know the size gives.
        let cut_off = file_data.len() < file_size;
        let mut after = Vec::new();
        let block = match read_control(&mut recv_fn, SILENCE_ANSWERED_AFTER)? {
            // The sender does not repeat its EOT.
            None if end_refused && !cut_off => break after,
            None => {
                // Our answer was lost, or the block, or the end.
                problems.silence()?;
                let request = if block_count == 0 { CRC_INIT } else { NAK };
                send_fn(&[request]).map_err(YmodemError::SendFailed)?;
                continue;
            }
            Some(header @ (SOH | STX)) => read_block(header, Check::Crc, &mut recv_fn),
            Some(EOT) => {
                after = read_after_eot(&mut recv_fn);
                // With every byte here it is the end, whatever follows it.
                let whole = file_size > 0 && !cut_off;
                if whole || is_end(&after) {
                    if end_refused || !(after.is_empty() || cut_off) {
                        break after;
                    }
                    // Dual-EOT: NAK the first, wait for second
                    end_refused = true;
                    match send_fn(&[NAK]) {
                        // The device is gone, and the file is complete (gh #443).
                        Err(_) if !cut_off => break after,
                        sent => sent.map_err(YmodemError::SendFailed)?,
                    }
                    continue;
                }
                None
            }
            Some(_) => None,
        };

        match block {
            Some(block) if block.number == expected_seq => {
                file_data.extend_from_slice(&block.data);
                send_fn(&[ACK]).map_err(YmodemError::SendFailed)?;

                expected_seq = expected_seq.wrapping_add(1);
                block_count += 1;
                problems = Problems::default();
                end_refused = false;
                progress_fn(block_count, block_count);
            }
            // A resend of the block just accepted means our ACK was lost: ACK it
            // again and drop the copy. NAKing it made the sender resend it until it
            // gave up with TooManyRetries (gh #317).
            Some(block) if block.number == expected_seq.wrapping_sub(1) => {
                problems.repeated(block_count)?;
                let reply: &[u8] = if block_count == 0 {
                    &[ACK, CRC_INIT] // Block 0
                } else {
                    &[ACK]
                };
                send_fn(reply).map_err(YmodemError::SendFailed)?;
            }
            _ => {
                problems.damaged(block_count + 1, after, &mut recv_fn)?;
                send_fn(&[NAK]).map_err(YmodemError::SendFailed)?;
            }
        }
    };

    if file_data.len() < file_size {
        return Err(YmodemError::CutOff(file_data.len(), file_size));
    }
    let confirmed = send_fn(&[ACK]).is_ok();
    // A sender whose console is back already knows of no batch.
    let mut more_files = false;
    if confirmed && !is_console(&after_end) {
        if let Err(e) = end_batch(&mut send_fn, &mut recv_fn, &mut more_files) {
            log::debug!("after the file: {e}");
        }
    }

    // Truncate to actual file size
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
                            std::thread::sleep(Duration::from_millis(1));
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
                            std::thread::sleep(Duration::from_millis(1));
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
    use crate::transfer::prop_support::{payload, Script};
    use crate::transfer::xmodem::CAN;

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

        let turns = [
            packet(&block0, 0),
            packet(&data, 1),
            vec![EOT],
            vec![EOT],
            packet(&[0; BLOCK_SIZE], 0),
        ];

        let (got, name, size) = receive(&mut Script::in_turns(&turns)).unwrap();
        assert_eq!((name.as_str(), size), ("hello.txt", 5));
        assert_eq!(got, b"hello");
    }

    /// `sb` prints a CR before the block that ends the batch, and waits for the
    /// ACK of that block before it exits.
    #[test]
    fn the_end_of_the_batch_is_acknowledged_after_a_cr() {
        let mut data = b"abc".to_vec();
        data.resize(BLOCK_SIZE, SUB);
        let mut script = Script::in_turns(&[
            build_packet(&build_block0("f.bin", 3), 0, false),
            build_packet(&data, 1, false),
            vec![EOT],
            vec![EOT, b'\r'],
            build_packet(&[0; BLOCK_SIZE], 0, false),
        ]);
        let mut sent = Vec::new();
        let result = receive_ymodem(
            |b: &[u8]| {
                sent.extend_from_slice(b);
                Ok(())
            },
            |n, t| script.recv(n, t),
            |_, _| {},
        );
        let file = result.unwrap();
        assert_eq!(file.data, b"abc");
        assert!(!file.more_files);
        assert!(sent.ends_with(&[NAK, ACK, CRC_INIT, ACK]), "{sent:02x?}");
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
        r.extend(std::iter::repeat_n(ACK, blocks));
        r.extend_from_slice(&[NAK, ACK, CRC_INIT, ACK]);
        r
    }

    fn receive(script: &mut Script) -> Result<(Vec<u8>, String, usize), YmodemError> {
        receive_ymodem(|_: &[u8]| Ok(()), |n, t| script.recv(n, t), |_, _| {})
            .map(|f| (f.data, f.name, f.size))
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
            let mut turns = Vec::new();
            send_ymodem(
                &data,
                name,
                |b: &[u8]| {
                    turns.push(b.to_vec());
                    Ok(())
                },
                // A short wait is for late answers, and there are none.
                |n, t| (t >= Duration::from_millis(100)).then(|| responses.recv(n, t))?,
                |_, _| {},
            )
            .unwrap();
            let (got, got_name, got_size) = receive(&mut Script::in_turns(&turns)).unwrap();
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
            let mut turns = vec![build_packet(&build_block0(name, data.len()), 0, false)];
            if rng.one_in(6) {
                rng.mutate(&mut turns[0]);
            }
            for (i, (block, large)) in split_into_blocks(&data).iter().enumerate() {
                let mut p = build_packet(block, (i + 1) as u8, *large);
                if rng.one_in(3) {
                    rng.mutate(&mut p);
                }
                let mut turn = Vec::new();
                if rng.one_in(6) {
                    let n = rng.len_upto(20);
                    turn.extend(rng.bytes_biased(n, &[SOH, STX, EOT, CAN]));
                }
                turn.extend(p);
                turns.push(turn);
            }
            turns.extend([vec![EOT], vec![EOT]]);
            turns.push(build_packet(&[0u8; BLOCK_SIZE], 0, false));
            let script_rng = Rng::new(rng.next_u64());
            let result = receive(&mut Script::in_turns(&turns).with_timeouts(script_rng, 60));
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

    /// The shell echoes the command and our first request, and the block that names the
    /// file is damaged once. It is asked for again, and so is a file that never comes.
    #[test]
    fn the_first_block_is_asked_for_until_it_is_whole() {
        let block0 = build_packet(&build_block0("f.bin", 200), 0, false);
        let mut damaged = block0.clone();
        damaged[20] ^= 0x40;
        let turns = [
            b"sb f.bin\r\nC".to_vec(),
            damaged,
            block0[1..].to_vec(),
            // The second copy says that our answer to the first was lost.
            block0.clone(),
            block0,
            build_packet(&[0x37; 128], 1, false),
            build_packet(&[0x37; 128], 2, false),
            vec![EOT],
            vec![EOT],
            build_packet(&[0; BLOCK_SIZE], 0, false),
        ];
        let (data, name, _) = receive(&mut Script::in_turns(&turns)).unwrap();
        assert_eq!((data, name), (vec![0x37; 200], "f.bin".to_string()));

        let mut requests = 0;
        let result = receive_ymodem(
            |_| {
                requests += 1;
                Ok(())
            },
            |_, _| None,
            |_, _| {},
        );
        assert!(matches!(result, Err(YmodemError::Timeout(_))), "{result:?}");
        assert_eq!(requests, MAX_REQUESTS);
    }

    /// Block 4 without its first byte starts with an EOT. That is not the end.
    #[test]
    fn a_block_number_is_not_the_end_of_the_file() {
        let data = [0x37; 5000];
        let mut turns = vec![build_packet(&build_block0("f.bin", 5000), 0, false)];
        for (i, (block, large)) in split_into_blocks(&data).iter().enumerate() {
            turns.push(build_packet(block, (i + 1) as u8, *large));
        }
        turns.insert(4, turns[4][1..].to_vec());
        turns.extend([vec![EOT], vec![EOT]]);
        turns.push(build_packet(&[0; BLOCK_SIZE], 0, false));
        assert!(receive(&mut Script::in_turns(&turns)).unwrap().0 == data);
    }

    #[test]
    fn prop_ymodem_arbitrary_bytes_never_panic() {
        check("prop_ymodem_arbitrary_bytes_never_panic", 200, |rng| {
            let len = rng.len_upto(2000);
            let stream =
                rng.bytes_biased(len, &[SOH, STX, EOT, ACK, NAK, CAN, CRC_INIT, 0x00, 0xFF]);
            let _ = receive(
                &mut Script::new(stream.clone()).with_timeouts(Rng::new(rng.next_u64()), 30),
            );
            let n = rng.len_upto(1500);
            let data = rng.bytes(n);
            let mut responses = Script::new(stream).with_timeouts(Rng::new(rng.next_u64()), 30);
            let _ = send_ymodem(
                &data,
                "x",
                |_: &[u8]| Ok(()),
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
        });
    }
}
