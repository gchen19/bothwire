//! File transfer protocol implementations: XMODEM, YMODEM, ZMODEM.
//!
//! All protocols operate on byte streams via send/receive callbacks,
//! making them testable without hardware.

pub mod crc;
pub mod received;
pub mod xmodem;
pub mod ymodem;
pub mod zmodem;

use serde::{Deserialize, Serialize};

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

/// Shared helpers for the transfer property tests (gh #317).
#[cfg(test)]
pub(crate) mod prop_support {
    use crate::test_rng::Rng;
    use std::collections::VecDeque;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    /// Serves a fixed byte stream to an engine's `recv_fn` under the contract
    /// the app's `recv_fn` keeps (see `lib.rs`): exactly `count` bytes, or
    /// `None` — a timeout — with nothing consumed. Optionally injects
    /// timeouts at random.
    pub struct Script {
        data: Vec<u8>,
        pos: usize,
        timeouts: Option<(Rng, usize)>,
    }

    impl Script {
        pub fn new(data: Vec<u8>) -> Self {
            Self {
                data,
                pos: 0,
                timeouts: None,
            }
        }

        /// Like `new`, but each call times out with probability `1/one_in`.
        pub fn with_timeouts(data: Vec<u8>, rng: Rng, one_in: usize) -> Self {
            Self {
                data,
                pos: 0,
                timeouts: Some((rng, one_in)),
            }
        }

        pub fn recv(&mut self, count: usize, _timeout: Duration) -> Option<Vec<u8>> {
            if let Some((rng, n)) = &mut self.timeouts {
                if rng.one_in(*n) {
                    return None;
                }
            }
            if self.data.len() - self.pos < count {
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

    /// One direction of an in-memory serial line between two engines running
    /// on two threads, with the app's exact-count `recv_fn` contract and a
    /// fixed wait standing in for the engine's timeout.
    #[derive(Clone, Default)]
    pub struct Wire(Arc<(Mutex<VecDeque<u8>>, Condvar)>);

    impl Wire {
        pub fn send(&self, bytes: &[u8]) {
            let (buf, cv) = &*self.0;
            buf.lock().unwrap().extend(bytes);
            cv.notify_all();
        }

        pub fn recv(&self, count: usize, wait: Duration) -> Option<Vec<u8>> {
            let (buf, cv) = &*self.0;
            let deadline = Instant::now() + wait;
            let mut guard = buf.lock().unwrap();
            while guard.len() < count {
                let now = Instant::now();
                if now >= deadline {
                    return None;
                }
                guard = cv.wait_timeout(guard, deadline - now).unwrap().0;
            }
            Some(guard.drain(..count).collect())
        }
    }
}
