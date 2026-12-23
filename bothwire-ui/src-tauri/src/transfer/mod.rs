//! File transfer protocol implementations: XMODEM, YMODEM, ZMODEM.
//!
//! All protocols operate on byte streams via send/receive callbacks,
//! making them testable without hardware.

pub mod crc;
#[cfg(test)]
mod faults;
pub mod line;
pub mod received;
pub mod xmodem;
pub mod ymodem;
pub mod zmodem;

use line::Line;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use xmodem::XmodemError;
use zmodem::ZmodemError;

#[cfg(test)]
thread_local! {
    static SIMULATED_NOW: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The time XMODEM and YMODEM go by. The simulated line in `faults` sets its own.
fn now() -> Instant {
    #[cfg(test)]
    if let Some(now) = SIMULATED_NOW.get() {
        return now;
    }
    Instant::now()
}

/// Transfer protocol variant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferProtocol {
    #[default]
    Xmodem,
    Ymodem,
    Zmodem,
}

/// Transfer direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferDirection {
    #[default]
    Send,
    Receive,
}

/// Transfer state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "message")]
pub enum TransferState {
    #[default]
    Idle,
    InProgress,
    Complete,
    Failed(String),
    Cancelled,
}

/// Progress information for an active transfer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TransferProgress {
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub state: TransferState,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub block_number: u32,
    pub total_blocks: Option<u32>,
    pub file_name: Option<String>,
}

impl TransferProgress {
    /// Create an idle progress with no transfer in progress.
    pub fn idle() -> Self {
        Self {
            protocol: TransferProtocol::Xmodem,
            direction: TransferDirection::Send,
            state: TransferState::Idle,
            bytes_transferred: 0,
            total_bytes: None,
            block_number: 0,
            total_blocks: None,
            file_name: None,
        }
    }
}

/// How far a transfer has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// XMODEM and YMODEM: blocks done, and in all.
    Blocks(u32, u32),
    /// ZMODEM: bytes done, and in all (0 if the sender did not say).
    Bytes(u64, u64),
}

/// How a transfer ended.
#[derive(Debug)]
pub enum Outcome {
    Sent,
    /// The name is the one the sender gave: empty for XMODEM, which has none.
    Received {
        name: String,
        data: Vec<u8>,
    },
    Cancelled,
    Failed(String),
}

/// Why an engine stopped, and whether the device has ended its side: it cancelled, or
/// has the whole file.
struct Failure {
    message: String,
    device_is_done: bool,
}

macro_rules! failure_from {
    ($($error:ty: $done:pat),*) => {$(
        impl From<$error> for Failure {
            fn from(e: $error) -> Self {
                Self {
                    message: e.to_string(),
                    device_is_done: matches!(e, $done),
                }
            }
        }
    )*};
}
// YMODEM has XMODEM's.
failure_from!(
    XmodemError: XmodemError::CancelledByRemote | XmodemError::EndNotConfirmed,
    ZmodemError: ZmodemError::CancelledByRemote
);

/// Run one transfer over `line`, from the first byte until the line can go back
/// to the terminal. `file` and `name` are what to send; a receive ignores them.
///
/// Unless the device has ended its side, it is told that the transfer is over (gh
/// #392).
pub fn run(
    protocol: TransferProtocol,
    direction: TransferDirection,
    file: &[u8],
    name: &str,
    line: &Line,
    mut progress: impl FnMut(Step),
) -> Outcome {
    use xmodem::XmodemMode::Crc;

    let send = |data: &[u8]| line.send(data);
    let receive = |count, timeout| line.receive(count, timeout);
    let received = |(data, name, _size)| Outcome::Received { name, data };

    let result: Result<Outcome, Failure> = match (protocol, direction) {
        (TransferProtocol::Xmodem, TransferDirection::Send) => {
            xmodem::send_xmodem(file, Crc, send, receive, |n, of| {
                progress(Step::Blocks(n, of))
            })
            .map(|()| Outcome::Sent)
            .map_err(Failure::from)
        }
        (TransferProtocol::Xmodem, TransferDirection::Receive) => {
            xmodem::receive_xmodem(Crc, send, receive, |n, of| progress(Step::Blocks(n, of)))
                .map(|data| received((data, String::new(), 0)))
                .map_err(Failure::from)
        }
        (TransferProtocol::Ymodem, TransferDirection::Send) => {
            ymodem::send_ymodem(file, name, send, receive, |n, of| {
                progress(Step::Blocks(n, of))
            })
            .map(|()| Outcome::Sent)
            .map_err(Failure::from)
        }
        (TransferProtocol::Ymodem, TransferDirection::Receive) => {
            ymodem::receive_ymodem(send, receive, |n, of| progress(Step::Blocks(n, of)))
                .map(received)
                .map_err(Failure::from)
        }
        (TransferProtocol::Zmodem, TransferDirection::Send) => {
            zmodem::send_zmodem(file, name, send, receive, |n, of| {
                progress(Step::Bytes(n, of))
            })
            .map(|()| Outcome::Sent)
            .map_err(Failure::from)
        }
        (TransferProtocol::Zmodem, TransferDirection::Receive) => {
            zmodem::receive_zmodem(send, receive, |n, of| progress(Step::Bytes(n, of)))
                .map(received)
                .map_err(Failure::from)
        }
    };

    let_go(line, result)
}

/// Give the line back, and tell the device first if it does not know that the
/// transfer is over.
fn let_go(line: &Line, result: Result<Outcome, Failure>) -> Outcome {
    // The engines read a cancel as a timeout, and some of the last steps do not
    // mind one, so ask rather than look at the result.
    if line.is_cancelled() {
        line.hang_up();
        return Outcome::Cancelled;
    }
    match result {
        Ok(outcome) => outcome,
        Err(failure) => {
            if failure.device_is_done {
                line.settle();
            } else {
                line.hang_up();
            }
            Outcome::Failed(failure.message)
        }
    }
}

/// Shared helpers for the transfer property tests (gh #317).
#[cfg(test)]
pub(crate) mod prop_support {
    use crate::test_rng::Rng;
    use std::time::Duration;

    /// Serves a fixed byte stream to an engine's `recv_fn` under the contract
    /// the app's `recv_fn` keeps (see `lib.rs`): exactly `count` bytes, or
    /// `None` — a timeout — with nothing consumed. Optionally injects
    /// timeouts at random.
    pub struct Script {
        data: Vec<u8>,
        pos: usize,
        /// Where the peer stops and waits for an answer.
        turns: Vec<usize>,
        timeouts: Option<(Rng, usize)>,
    }

    impl Script {
        pub fn new(data: Vec<u8>) -> Self {
            Self {
                data,
                pos: 0,
                turns: Vec::new(),
                timeouts: None,
            }
        }

        /// A peer that waits for an answer after each of `turns`. That takes a
        /// second here, so only a shorter wait sees the silence.
        pub fn in_turns(turns: &[Vec<u8>]) -> Self {
            let mut script = Self::new(turns.concat());
            script.turns = turns
                .iter()
                .scan(0, |end, turn| {
                    *end += turn.len();
                    Some(*end)
                })
                .collect();
            script
        }

        /// Like `new`, but each call times out with probability `1/one_in`.
        pub fn with_timeouts(mut self, rng: Rng, one_in: usize) -> Self {
            self.timeouts = Some((rng, one_in));
            self
        }

        pub fn recv(&mut self, count: usize, timeout: Duration) -> Option<Vec<u8>> {
            if let Some((rng, n)) = &mut self.timeouts {
                if rng.one_in(*n) {
                    return None;
                }
            }
            let end = self.pos + count;
            let silent = |&turn: &usize| {
                let waited = turn == self.pos && timeout >= Duration::from_secs(1);
                (self.pos..end).contains(&turn) && self.pos > 0 && !waited
            };
            if end > self.data.len() || self.turns.iter().any(silent) {
                return None;
            }
            let out = self.data[self.pos..self.pos + count].to_vec();
            self.pos += count;
            Some(out)
        }
    }

    /// A file to transfer: empty, small, or past 255 128-byte blocks so the
    /// block number wraps.
    pub fn payload(rng: &mut Rng) -> Vec<u8> {
        let len = if rng.one_in(10) {
            rng.range(32_000, 40_000)
        } else {
            rng.len_upto(3000)
        };
        // Bias towards the protocols' special bytes (SOH STX EOT ACK NAK CAN
        // SUB, ZDLE and ZMODEM's escaped set).
        rng.bytes_biased(
            len,
            &[
                0x01, 0x02, 0x04, 0x06, 0x15, 0x18, 0x1A, 0x11, 0x13, 0x0D, 0x80, 0x2A,
            ],
        )
    }
}
