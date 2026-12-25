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
use super::line::{ends_with_cancel, has_cancelled, is_console_text, is_text};
use super::now;
use std::time::Duration;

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
    /// Every block was accepted, but not the end.
    EndNotConfirmed,
    /// The device ended the file after this many bytes of so many.
    CutOff(usize, usize),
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
            Self::EndNotConfirmed => write!(
                f,
                "The device accepted every block but did not confirm the end of the file. \
                 The file may have arrived: some devices restart without an answer"
            ),
            Self::CutOff(got, size) => {
                write!(f, "The device ended the file after {got} of {size} bytes")
            }
        }
    }
}

/// The other side ended the transfer.
pub(super) struct Cancelled;

impl From<Cancelled> for XmodemError {
    fn from(_: Cancelled) -> Self {
        Self::CancelledByRemote
    }
}

/// Wait for a byte that is not part of a block. It takes two CAN in a row to
/// cancel: one alone can be noise, and what follows it counts.
pub(super) fn read_control<R>(recv_fn: &mut R, timeout: Duration) -> Result<Option<u8>, Cancelled>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let deadline = now() + timeout;
    let mut after_can = false;
    loop {
        let wait = deadline.saturating_duration_since(now());
        match recv_fn(1, wait).and_then(|b| b.first().copied()) {
            Some(CAN) if after_can => return Err(Cancelled),
            Some(CAN) => after_can = true,
            other => return Ok(other),
        }
    }
}

/// Wait for one of the `wanted` bytes, past everything else.
pub(super) fn wait_for<R>(
    recv_fn: &mut R,
    wanted: &[u8],
    timeout: Duration,
) -> Result<Option<u8>, Cancelled>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let deadline = now() + timeout;
    loop {
        let wait = deadline.saturating_duration_since(now());
        match read_control(recv_fn, wait)? {
            Some(byte) if wanted.contains(&byte) => return Ok(Some(byte)),
            Some(_) if !wait.is_zero() => {}
            _ => return Ok(None),
        }
    }
}

/// A sender that waits for an answer is silent for this long.
const SILENCE: Duration = Duration::from_millis(500);
/// No sender has more than a block under way, and a slow line needs this long for it.
const LONGEST_BLOCK: Duration = Duration::from_secs(10);

/// Drop what is left of a damaged block, after `dropped`, and answer whether a cancel
/// was in it. The rest must not be read as the start of a block, the end of the file
/// or a cancel. Only a sequence that ends it is surely a cancel: data can hold one.
pub(super) fn drop_rest<R>(recv_fn: &mut R, mut dropped: Vec<u8>) -> Result<bool, Cancelled>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let deadline = now() + LONGEST_BLOCK;
    while dropped.len() < 2 * LARGE_BLOCK_SIZE && now() < deadline {
        match recv_fn(1, SILENCE) {
            Some(bytes) => dropped.extend(bytes),
            None => break,
        }
    }
    if ends_with_cancel(&dropped) {
        return Err(Cancelled);
    }
    Ok(has_cancelled(&dropped))
}

/// Read enough of what follows an EOT to tell what it was, for [`is_end`].
pub(super) fn read_after_eot<R>(recv_fn: &mut R) -> Vec<u8>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let mut after = Vec::new();
    // A device that logs all the time is never silent.
    let deadline = now() + 3 * SILENCE;
    while after.len() < BLOCK_SIZE && now() < deadline {
        match recv_fn(1, SILENCE) {
            Some(bytes) => after.extend(bytes),
            None => break,
        }
    }
    after
}

/// Whether an EOT was the end of the file, by what follows it: nothing, more EOTs, or
/// what the device's console prints. Behind anything else it was part of a damaged
/// block, or may have been. A sender that is still there repeats it when it gets a NAK.
pub(super) fn is_end(after: &[u8]) -> bool {
    let eots = after.iter().take_while(|&&b| b == EOT).count();
    match &after[eots..] {
        [] => eots < BLOCK_SIZE,
        // A block's number and its complement. EOT is a number too.
        [number, complement, ..] if number ^ complement == 0xFF => false,
        text => is_console_text(text),
    }
}

pub(super) struct Block {
    pub number: u8,
    pub data: Vec<u8>,
    pub has_crc: bool,
}

/// What stands behind a block's data.
#[derive(Clone, Copy)]
pub(super) enum Check {
    Sum,
    Crc,
    /// The sender chose, and we do not know yet.
    Either,
}

/// Read a block after its header byte. `None` if it is damaged.
pub(super) fn read_block<R>(header: u8, check: Check, recv_fn: &mut R) -> Option<Block>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let size = if header == STX {
        LARGE_BLOCK_SIZE
    } else {
        BLOCK_SIZE
    };
    let body = 2 + size; // number, complement, data
    let bytes = match check {
        Check::Sum => recv_fn(body + 1, LONGEST_BLOCK)?,
        Check::Crc => recv_fn(body + 2, LONGEST_BLOCK)?,
        Check::Either => {
            let mut bytes = recv_fn(body, LONGEST_BLOCK)?;
            // A CRC has a second byte.
            bytes.extend(recv_fn(2, SECOND_CRC_BYTE_WAIT).or_else(|| recv_fn(1, Duration::ZERO))?);
            bytes
        }
    };
    let (number, complement) = (bytes[0], bytes[1]);
    let (data, check) = bytes[2..].split_at(size);
    let intact = match *check {
        [hi, lo] => u16::from_be_bytes([hi, lo]) == crc16_xmodem(data),
        [sum] => sum == checksum(data),
        _ => false,
    };
    (intact && number ^ complement == 0xFF).then(|| Block {
        number,
        data: data.to_vec(),
        has_crc: check.len() == 2,
    })
}

/// How long a receiver waits before it tells a silent sender to go on. Many senders
/// repeat by themselves after 5 or 10 s, and the two should not cross.
pub(super) const SILENCE_ANSWERED_AFTER: Duration = Duration::from_secs(6);
/// A minute of silence, or as many damaged blocks: the device is not sending any more.
const MAX_PROBLEMS: u32 = 10;

/// What went wrong in a receive since the last block that was accepted.
#[derive(Default)]
pub(super) struct Problems {
    in_a_row: u32,
    /// The rest of a damaged block had a cancel in it. If the device sends nothing
    /// more, it was one.
    maybe_cancelled: bool,
}

impl Problems {
    /// Nothing came. `Ok` to ask again.
    pub(super) fn silence(&mut self) -> Result<(), XmodemError> {
        if self.maybe_cancelled {
            return Err(XmodemError::CancelledByRemote);
        }
        self.count(XmodemError::Timeout("waiting for data".into()))
    }

    /// Something other than the next block came, and `dropped` of it has been read.
    /// `Ok` to ask for the block again.
    pub(super) fn damaged<R>(
        &mut self,
        block: u32,
        dropped: Vec<u8>,
        recv_fn: &mut R,
    ) -> Result<(), XmodemError>
    where
        R: FnMut(usize, Duration) -> Option<Vec<u8>>,
    {
        self.maybe_cancelled = drop_rest(recv_fn, dropped)?;
        self.count(XmodemError::TooManyRetries(block))
    }

    pub(super) fn repeated(&mut self, block: u32) -> Result<(), XmodemError> {
        self.count(XmodemError::TooManyRetries(block))
    }

    fn count(&mut self, error: XmodemError) -> Result<(), XmodemError> {
        self.in_a_row += 1;
        if self.in_a_row < MAX_PROBLEMS {
            Ok(())
        } else {
            Err(error)
        }
    }
}

/// How long a receiver waits for a block after asking for one, and how often it
/// asks: for a minute in all.
const REQUEST_INTERVAL: Duration = Duration::from_secs(3);
const MAX_REQUESTS: u32 = 20;
/// Every fourth request is a NAK, for senders that know only the checksum.
const CHECKSUM_REQUEST_EVERY: u32 = 4;
/// A `C` in the middle of text is a request only if nothing follows it for
/// this long.
const REQUEST_ENDS_AFTER: Duration = Duration::from_millis(200);
/// How long the second CRC byte may lag behind the first.
const SECOND_CRC_BYTE_WAIT: Duration = Duration::from_millis(300);

/// Wait for the byte with which the receiver starts the transfer, and answer
/// how it wants its blocks: `C` asks for a CRC, NAK for the checksum (gh #391).
pub(super) fn wait_for_request<R>(
    mode: XmodemMode,
    recv_fn: &mut R,
) -> Result<XmodemMode, XmodemError>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let deadline = now() + Duration::from_secs(60);
    let mut silent_seconds = 0;
    let mut in_text = false;
    let mut pending = None;
    // Only silence is counted: what the device prints before it asks does not
    // use up the wait.
    while silent_seconds < 60 && now() < deadline {
        let byte = pending
            .take()
            .or_else(|| read_control(recv_fn, Duration::from_secs(1)).transpose());
        match byte.transpose()? {
            Some(NAK) => return Ok(XmodemMode::Checksum),
            Some(CRC_INIT) if mode != XmodemMode::Checksum => {
                // Silence follows a request. In a prompt, such as "XMODEM
                // (Checksum)", the rest of the word does.
                if in_text {
                    pending = read_control(recv_fn, REQUEST_ENDS_AFTER).transpose();
                }
                if pending.is_none() {
                    return Ok(mode);
                }
            }
            Some(_) => in_text = true,
            None => {
                in_text = false;
                silent_seconds += 1;
            }
        }
    }
    Err(XmodemError::Timeout(
        "waiting for receiver initiation".into(),
    ))
}

/// Every packet of the file, in order.
fn build_packets(data: &[u8], mode: XmodemMode) -> Vec<Vec<u8>> {
    let blocks = match mode {
        XmodemMode::OneK => split_into_1k_blocks(data),
        _ => split_into_blocks(data)
            .into_iter()
            .map(|block| (block, false))
            .collect(),
    };
    blocks
        .iter()
        .enumerate()
        .map(|(i, (block, is_large))| {
            let seq = (i as u8).wrapping_add(1);
            match mode {
                XmodemMode::Checksum => build_packet_checksum(block, seq),
                _ => build_packet_crc(block, seq, *is_large),
            }
        })
        .collect()
}

/// How long the device has to answer a block or the end.
const ANSWER: Duration = Duration::from_secs(10);
/// How long to try to have the end confirmed.
const LONGEST_END: Duration = Duration::from_secs(30);
/// Something sent more than once can be answered more than once. The answers have come
/// when it has been this quiet.
const ANSWERS_END_AFTER: Duration = Duration::from_secs(1);
/// The end is one byte, so an ACK that the line has doubled could still come behind it and
/// confirm it.
const QUIET_BEFORE_END: Duration = Duration::from_millis(50);

/// Drop answers that are still coming until it has been quiet for `quiet`. They must
/// not count for the next block. A cancel among them does.
pub(super) fn drop_answers<R>(recv_fn: &mut R, quiet: Duration) -> Result<(), Cancelled>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let deadline = now() + 5 * ANSWERS_END_AFTER;
    let mut after_can = false;
    for _ in 0..2 * LARGE_BLOCK_SIZE {
        match recv_fn(1, quiet).and_then(|b| b.first().copied()) {
            Some(CAN) if after_can => return Err(Cancelled),
            Some(byte) if now() < deadline => after_can = byte == CAN,
            _ => break,
        }
    }
    Ok(())
}

/// Wait for ACK or NAK, or a `C`: bootloaders ask with it for a damaged block, too, and
/// give up after a few. It is the answer only when neither of the others follows: the
/// device may have asked before it got what we sent.
pub(super) fn read_answer<R>(recv_fn: &mut R, timeout: Duration) -> Result<Option<u8>, Cancelled>
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    let answer = wait_for(recv_fn, &[ACK, NAK, CRC_INIT], timeout)?;
    if answer == Some(CRC_INIT) {
        let behind = wait_for(recv_fn, &[ACK, NAK], ANSWERS_END_AFTER)?;
        return Ok(behind.or(answer));
    }
    Ok(answer)
}

/// Send a block until the device accepts it. `quiet` is for the answers to the one
/// before; the result is for the next.
pub(super) fn send_block<S, R>(
    packet: &[u8],
    number: u32,
    quiet: Duration,
    send_fn: &mut S,
    recv_fn: &mut R,
) -> Result<Duration, XmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    drop_answers(recv_fn, quiet)?;
    for attempt in 0..MAX_RETRIES {
        send_fn(packet).map_err(XmodemError::SendFailed)?;
        if read_answer(recv_fn, ANSWER)? == Some(ACK) {
            return Ok(quiet_after(attempt));
        }
    }
    Err(XmodemError::TooManyRetries(number))
}

fn quiet_after(retries: usize) -> Duration {
    if retries > 0 {
        ANSWERS_END_AFTER
    } else {
        Duration::ZERO
    }
}

/// Whether the device prints text again, whatever is between it. A prompt can be as short
/// as `# `. One such byte alone is a damaged answer, and a `C` is a request.
pub(super) fn is_console(heard: &[u8]) -> bool {
    heard
        .iter()
        .filter(|&b| *b != CRC_INIT && is_text(b))
        .count()
        >= 2
}

/// Receive, and collect it in `heard`.
pub(super) fn listen<'a, R>(
    recv_fn: &'a mut R,
    heard: &'a mut Vec<u8>,
) -> impl FnMut(usize, Duration) -> Option<Vec<u8>> + 'a
where
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    |count, timeout| {
        let bytes = recv_fn(count, timeout)?;
        heard.extend_from_slice(&bytes);
        Some(bytes)
    }
}

/// Send the end of the file until the device answers with ACK, or, if `may_ask`, asks
/// for the next file. Answers which of the two it was.
///
/// Many receivers refuse the first EOT, to be sure that it is one. But once the device
/// prints text it gets no other, unless it says NAK: a shell would log out. It may still
/// be writing the file, and confirm the end after that.
pub(super) fn send_end<S, R>(
    may_ask: bool,
    quiet: Duration,
    send_fn: &mut S,
    recv_fn: &mut R,
) -> Result<u8, XmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    drop_answers(recv_fn, quiet.max(QUIET_BEFORE_END))?;
    let deadline = now() + LONGEST_END;
    for _ in 0..MAX_RETRIES {
        let left = deadline.saturating_duration_since(now());
        if left.is_zero() {
            break;
        }
        if send_fn(&[EOT]).is_err() {
            // The port is gone, as when the device restarts. It has every block.
            break;
        }
        let until = now() + left.min(ANSWER);
        let mut heard = Vec::new();
        let mut answer = read_answer(&mut listen(recv_fn, &mut heard), left.min(ANSWER))?;
        if answer == Some(CRC_INIT) && is_console(&heard) {
            // That was a letter.
            answer = wait_for(recv_fn, &[ACK, NAK], until.saturating_duration_since(now()))?;
        }
        match answer {
            Some(ACK) => return Ok(ACK),
            Some(NAK) => {}
            _ if is_console(&heard) => break,
            Some(answer) if may_ask => return Ok(answer),
            _ => {}
        }
    }
    Err(XmodemError::EndNotConfirmed)
}

/// Callback-based XMODEM sender.
///
/// `mode` is what a receiver that asks for a CRC gets: 128-byte or 1K blocks.
/// One that asks with NAK gets the checksum, whatever `mode` says. With
/// [`XmodemMode::Checksum`] the checksum is all there is.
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
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    let mut current = wait_for_request(mode, &mut recv_fn)?;
    let mut crc_requested = current != XmodemMode::Checksum;
    let mut packets = build_packets(data, current);
    let mut quiet = Duration::ZERO;

    // Until the first block is accepted the receiver may still change its mind. `C`
    // is plain. A NAK can mean a damaged block, or a receiver that has stopped asking
    // for a CRC and wants the checksum. So try the other one after two.
    if !packets.is_empty() {
        drop_answers(&mut recv_fn, quiet)?;
        let mut retries = 0;
        loop {
            if retries >= MAX_RETRIES {
                return Err(XmodemError::TooManyRetries(1));
            }
            send_fn(&packets[0]).map_err(XmodemError::SendFailed)?;
            let reply = read_answer(&mut recv_fn, ANSWER)?;
            if reply == Some(ACK) {
                break;
            }
            retries += 1;
            let next = match reply {
                Some(CRC_INIT) => {
                    crc_requested = true;
                    mode
                }
                Some(NAK) if crc_requested && retries % 2 == 0 => {
                    if current == XmodemMode::Checksum {
                        mode
                    } else {
                        XmodemMode::Checksum
                    }
                }
                _ => current,
            };
            if next != current {
                current = next;
                packets = build_packets(data, current);
            }
        }
        quiet = quiet_after(retries);
        progress_fn(1, packets.len() as u32);
    }

    for (i, packet) in packets.iter().enumerate().skip(1) {
        let number = i as u32 + 1;
        quiet = send_block(packet, number, quiet, &mut send_fn, &mut recv_fn)?;
        progress_fn(number, packets.len() as u32);
    }

    send_end(false, quiet, &mut send_fn, &mut recv_fn)?;
    Ok(())
}

/// Ask for the first block until the sender starts, and return the header byte
/// it starts with. `requests` counts the requests made so far; the one that
/// was answered is the last.
fn request_first_block<S, R>(
    mode: XmodemMode,
    requests: &mut u32,
    send_fn: &mut S,
    recv_fn: &mut R,
) -> Result<u8, XmodemError>
where
    S: FnMut(&[u8]) -> Result<(), String>,
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
{
    while *requests < MAX_REQUESTS {
        *requests += 1;
        let request =
            if mode == XmodemMode::Checksum || (*requests).is_multiple_of(CHECKSUM_REQUEST_EVERY) {
                NAK
            } else {
                CRC_INIT
            };
        send_fn(&[request]).map_err(XmodemError::SendFailed)?;

        // A NAK for each other character would ask for the checksum.
        if let Some(header) = wait_for(recv_fn, &[SOH, STX, EOT], REQUEST_INTERVAL)? {
            return Ok(header);
        }
    }
    Err(XmodemError::Timeout("waiting for data".into()))
}

/// Callback-based XMODEM receiver.
///
/// Asks for a CRC first, and every few requests for the checksum, until the
/// sender starts (gh #391). [`XmodemMode::Checksum`] asks for nothing else.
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
    R: FnMut(usize, Duration) -> Option<Vec<u8>>,
    P: FnMut(u32, u32),
{
    let mut check = match mode {
        XmodemMode::Checksum => Check::Sum,
        _ => Check::Crc,
    };
    let mut requests = 0;
    let mut file_data = Vec::new();
    let mut expected_seq: u8 = 1;
    let mut block_count: u32 = 0;
    let mut problems = Problems::default();

    loop {
        // Wait for header byte
        let header = if block_count == 0 {
            request_first_block(mode, &mut requests, &mut send_fn, &mut recv_fn)?
        } else {
            match read_control(&mut recv_fn, SILENCE_ANSWERED_AFTER)? {
                Some(byte) => byte,
                None => {
                    // Our answer was lost, or the block, or the end.
                    problems.silence()?;
                    send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                    continue;
                }
            }
        };

        // Once both kinds have been requested, the first block says which one the
        // sender took.
        if block_count == 0 && mode != XmodemMode::Checksum && requests >= CHECKSUM_REQUEST_EVERY {
            check = Check::Either;
        }

        let mut after = Vec::new();
        let block = match header {
            SOH | STX => read_block(header, check, &mut recv_fn),
            EOT => {
                after = read_after_eot(&mut recv_fn);
                if is_end(&after) {
                    // If this ACK is lost, the sender has to tell its user that it
                    // knows no more: nobody is here to answer the next EOT. The file is
                    // complete even if the device is gone (gh #443).
                    let _ = send_fn(&[ACK]);
                    break;
                }
                None
            }
            _ => None,
        };

        match block {
            Some(block) if block.number == expected_seq => {
                check = if block.has_crc {
                    Check::Crc
                } else {
                    Check::Sum
                };
                file_data.extend_from_slice(&block.data);
                send_fn(&[ACK]).map_err(XmodemError::SendFailed)?;

                expected_seq = expected_seq.wrapping_add(1);
                block_count += 1;
                problems = Problems::default();
                progress_fn(block_count, block_count); // total unknown during receive
            }
            // A resend of the block just accepted means our ACK was lost: ACK it
            // again and drop the copy. NAKing it (as this used to) made the sender
            // resend it until it gave up with TooManyRetries (gh #317).
            Some(block) if block_count > 0 && block.number == expected_seq.wrapping_sub(1) => {
                problems.repeated(block_count)?;
                send_fn(&[ACK]).map_err(XmodemError::SendFailed)?;
            }
            _ => {
                problems.damaged(block_count + 1, after, &mut recv_fn)?;
                // The first one is requested again instead, so that the sender stays
                // with the CRC.
                if block_count > 0 {
                    send_fn(&[NAK]).map_err(XmodemError::SendFailed)?;
                }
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

/// Which check the two sides agree on (gh #391). The peers here are models that
/// answer at once; a `None` from `recv_fn` stands for a timeout.
#[cfg(test)]
mod negotiation_tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// A device receiving a file, which knows only one kind of block.
    struct Receiver {
        crc: bool,
        got: Vec<u8>,
        accepted: u8,
        replies: VecDeque<u8>,
        packets: Vec<Vec<u8>>,
    }

    impl Receiver {
        /// `greeting` is what the device prints before it asks for the file.
        fn new(crc: bool, greeting: &[u8]) -> RefCell<Self> {
            let mut replies: VecDeque<u8> = greeting.iter().copied().collect();
            replies.push_back(if crc { CRC_INIT } else { NAK });
            RefCell::new(Self {
                crc,
                got: Vec::new(),
                accepted: 0,
                replies,
                packets: Vec::new(),
            })
        }

        fn hear(&mut self, packet: &[u8]) {
            self.packets.push(packet.to_vec());
            if packet == [EOT] {
                return self.replies.push_back(ACK);
            }
            let block = &packet[3..3 + BLOCK_SIZE];
            let good = if self.crc {
                packet == build_packet_crc(block, self.accepted + 1, false)
            } else {
                packet == build_packet_checksum(block, self.accepted + 1)
            };
            if good {
                self.accepted += 1;
                self.got.extend_from_slice(block);
            }
            self.replies.push_back(if good { ACK } else { NAK });
        }
    }

    fn send_to(device: &RefCell<Receiver>, data: &[u8]) -> Result<(), XmodemError> {
        send_xmodem(
            data,
            XmodemMode::Crc,
            |b| {
                device.borrow_mut().hear(b);
                Ok(())
            },
            |_, _| device.borrow_mut().replies.pop_front().map(|b| vec![b]),
            |_, _| {},
        )
    }

    #[test]
    fn sends_checksum_blocks_to_a_receiver_that_asks_with_nak() {
        let device = Receiver::new(false, b"");
        let data = [0x37; 3 * BLOCK_SIZE];
        send_to(&device, &data).unwrap();
        let device = device.into_inner();
        assert_eq!(device.got, data);
        assert_eq!(device.packets.len(), 4, "three blocks and EOT, no retries");
    }

    #[test]
    fn sends_crc_blocks_to_a_receiver_that_asks_with_c() {
        let device = Receiver::new(true, b"");
        let data = [0x37; 3 * BLOCK_SIZE];
        send_to(&device, &data).unwrap();
        let device = device.into_inner();
        assert_eq!(device.got, data);
        assert_eq!(device.packets.len(), 4, "three blocks and EOT, no retries");
    }

    /// A `C` in the device's own prompt is not a request for a CRC, and a long
    /// prompt does not use up the wait for the request.
    #[test]
    fn a_prompt_before_the_request_does_not_decide_the_check() {
        let prompt = [
            &[b'.'; 80][..],
            b"\r\nSend the file by XMODEM (Checksum)\r\n",
        ]
        .concat();
        for crc in [false, true] {
            let device = Receiver::new(crc, &prompt);
            send_to(&device, &[0x37; 300]).unwrap_or_else(|e| panic!("crc {crc}: {e}"));
            assert_eq!(device.into_inner().accepted, 3, "crc {crc}");
        }
    }

    /// The receiver gave up on the CRC just as the first block left.
    #[test]
    fn follows_a_receiver_that_falls_back_to_the_checksum() {
        let device = Receiver::new(false, &[CRC_INIT]);
        send_to(&device, &[0x37; 300]).unwrap();
        assert_eq!(device.into_inner().accepted, 3);
    }

    /// Noise on the line can look like one CAN. A device that means it sends more.
    #[test]
    fn one_can_is_not_a_cancel() {
        let data = [0x37; 3 * BLOCK_SIZE];
        let device = Receiver::new(true, b"\x18");
        device.borrow_mut().replies.push_back(CAN);
        send_to(&device, &data).unwrap();
        assert_eq!(device.into_inner().got, data);

        let device = Receiver::new(true, b"");
        device.borrow_mut().replies.extend([CAN, CAN]);
        let result = send_to(&device, &data);
        assert!(
            matches!(result, Err(XmodemError::CancelledByRemote)),
            "{result:?}"
        );
    }

    #[test]
    fn the_end_is_sent_again_to_a_receiver_that_refuses_it_once() {
        let mut replies = VecDeque::from([NAK, ACK, NAK, ACK]);
        let mut sent = Vec::new();
        send_xmodem(
            &[0x37; BLOCK_SIZE],
            XmodemMode::Crc,
            |b| {
                sent.push(b[0]);
                Ok(())
            },
            // A short wait is for late answers, and there are none.
            |_, wait| match wait < Duration::from_millis(100) {
                true => None,
                false => replies.pop_front().map(|b| vec![b]),
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!(sent, [SOH, EOT, EOT]);
    }

    /// A device sending a file. It ignores the requests it does not know.
    struct Sender {
        knows_crc: bool,
        crc: bool,
        data: Vec<u8>,
        block: usize,
        /// How many times the first block arrives damaged.
        damage: usize,
        line: VecDeque<u8>,
        heard: Vec<u8>,
    }

    impl Sender {
        fn new(knows_crc: bool, data: &[u8]) -> RefCell<Self> {
            RefCell::new(Self {
                knows_crc,
                crc: false,
                data: data.to_vec(),
                block: 0,
                damage: 0,
                line: VecDeque::new(),
                heard: Vec::new(),
            })
        }

        fn hear(&mut self, byte: u8) {
            self.heard.push(byte);
            match byte {
                CRC_INIT if self.knows_crc => self.crc = true,
                // Once it has started with a CRC it stays with it.
                NAK => {}
                ACK => self.block += 1,
                _ => return,
            }
            let seq = self.block as u8 + 1;
            let mut packet = match self.data.chunks(BLOCK_SIZE).nth(self.block) {
                Some(block) if self.crc => build_packet_crc(block, seq, false),
                Some(block) => build_packet_checksum(block, seq),
                None => vec![EOT],
            };
            if self.block == 0 && self.damage > 0 {
                self.damage -= 1;
                packet[10] ^= 0xFF;
            }
            self.line.extend(packet);
        }

        fn take(&mut self, count: usize) -> Option<Vec<u8>> {
            (self.line.len() >= count).then(|| self.line.drain(..count).collect())
        }
    }

    fn receive_from(device: &RefCell<Sender>) -> Result<Vec<u8>, XmodemError> {
        receive_xmodem(
            XmodemMode::Crc,
            |b| {
                b.iter().for_each(|&b| device.borrow_mut().hear(b));
                Ok(())
            },
            |count, _| device.borrow_mut().take(count),
            |_, _| {},
        )
    }

    #[test]
    fn receives_from_a_sender_that_knows_only_the_checksum() {
        let data = [0x37; 3 * BLOCK_SIZE];
        let device = Sender::new(false, &data);
        assert_eq!(receive_from(&device).unwrap(), data);
        let heard = device.into_inner().heard;
        assert_eq!(heard, [&[CRC_INIT; 3][..], &[NAK], &[ACK; 4]].concat());
    }

    #[test]
    fn receives_with_a_crc_when_the_sender_knows_it() {
        let data = [0x37; 3 * BLOCK_SIZE];
        let device = Sender::new(true, &data);
        assert_eq!(receive_from(&device).unwrap(), data);
        let device = device.into_inner();
        assert!(device.crc);
        assert_eq!(device.heard, [&[CRC_INIT][..], &[ACK; 4]].concat());
    }

    /// A NAK for a damaged first block would tell the sender to use the
    /// checksum, so the block is asked for again.
    #[test]
    fn a_damaged_first_block_is_asked_for_again() {
        let data = [0x37; 2 * BLOCK_SIZE];
        for (knows_crc, damage) in [(true, 1), (true, 5), (false, 1)] {
            let device = Sender::new(knows_crc, &data);
            device.borrow_mut().damage = damage;
            let got = receive_from(&device);
            assert_eq!(got.unwrap(), data, "crc {knows_crc}, damaged {damage}");
            let device = device.into_inner();
            assert_eq!(device.crc, knows_crc);
            assert_eq!(device.heard[0], CRC_INIT);
        }
    }

    /// What the device prints before the file is not answered.
    #[test]
    fn text_before_the_first_block_gets_no_reply() {
        let data = [0x37; BLOCK_SIZE];
        let device = Sender::new(true, &data);
        device
            .borrow_mut()
            .line
            .extend(b"Give your XMODEM command\r\n");
        assert_eq!(receive_from(&device).unwrap(), data);
        assert_eq!(device.into_inner().heard, [CRC_INIT, ACK, ACK]);
    }

    #[test]
    fn a_silent_sender_is_asked_a_limited_number_of_times() {
        let mut requests = Vec::new();
        let result = receive_xmodem(
            XmodemMode::Crc,
            |b| {
                requests.extend_from_slice(b);
                Ok(())
            },
            |_, _| None,
            |_, _| {},
        );
        assert!(matches!(result, Err(XmodemError::Timeout(_))), "{result:?}");
        assert_eq!(requests, [CRC_INIT, CRC_INIT, CRC_INIT, NAK].repeat(5));
    }
}

/// Property tests (gh #317).
#[cfg(test)]
mod prop_tests {
    use super::*;
    use crate::test_rng::{check, hex, Rng};
    use crate::transfer::prop_support::{payload, Script};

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
            let mut turns: Vec<Vec<u8>> = pkts.iter().map(|(p, _)| p.clone()).collect();
            turns.push(vec![EOT]);
            let (result, sent) = receive(mode, &mut Script::in_turns(&turns));
            let got = result.unwrap_or_else(|e| panic!("{mode:?}, {} bytes: {e}", data.len()));
            assert_eq!(got, strip_sub(&data), "{mode:?}");
            let init = if mode == XmodemMode::Checksum {
                NAK
            } else {
                CRC_INIT
            };
            let mut want = vec![init];
            want.extend(std::iter::repeat_n(ACK, pkts.len() + 1));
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
            let mut turns = Vec::new();
            let mut calls = 0;
            send_xmodem(
                &data,
                mode,
                |b: &[u8]| {
                    turns.push(b.to_vec());
                    Ok(())
                },
                |_, _| {
                    calls += 1;
                    Some(vec![if calls == 1 { init } else { ACK }])
                },
                |_, _| {},
            )
            .unwrap();
            let mut want: Vec<Vec<u8>> = packets(&data, mode).into_iter().map(|(p, _)| p).collect();
            want.push(vec![EOT]);
            assert!(
                turns == want,
                "{mode:?}: sender output differs from the packets"
            );
            let (result, _) = receive(mode, &mut Script::in_turns(&turns));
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
            let mut turns = Vec::new();
            for (p, _) in &pkts {
                let mut p = p.clone();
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
            if rng.bool() {
                turns.push(vec![EOT]);
            }
            let script_rng = Rng::new(rng.next_u64());
            let mut script = Script::in_turns(&turns).with_timeouts(script_rng, 50);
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

    /// Block 4 without its first byte starts with an EOT. That is not the end.
    #[test]
    fn a_block_number_is_not_the_end_of_the_file() {
        let data = [0x37; 5 * BLOCK_SIZE];
        let mut turns: Vec<Vec<u8>> = packets(&data, XmodemMode::Crc)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        turns.insert(3, turns[3][1..].to_vec());
        turns.push(vec![EOT]);
        let (result, sent) = receive(XmodemMode::Crc, &mut Script::in_turns(&turns));
        assert_eq!(result.unwrap(), data);
        assert_eq!(sent, [CRC_INIT, ACK, ACK, ACK, NAK, ACK, ACK, ACK]);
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
                &mut Script::new(stream.clone()).with_timeouts(script_rng, 30),
            );

            // The sender against a receiver answering garbage.
            let n = rng.len_upto(1500);
            let data = rng.bytes(n);
            let mut responses = Script::new(stream).with_timeouts(Rng::new(rng.next_u64()), 30);
            let _ = send_xmodem(
                &data,
                mode,
                |_: &[u8]| Ok(()),
                |n, t| responses.recv(n, t),
                |_, _| {},
            );
        });
    }
}
