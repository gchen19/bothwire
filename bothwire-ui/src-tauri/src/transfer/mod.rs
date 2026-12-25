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
    /// Sent, and the device accepted every block but did not confirm the end.
    Unconfirmed,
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
    /// The device offered more files than the one that was saved.
    pub more_files: bool,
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
            more_files: false,
        }
    }

    pub fn advance(&mut self, step: Step) {
        match step {
            Step::Blocks { done, total, bytes } => {
                self.bytes_transferred = bytes;
                self.block_number = done;
                self.total_blocks = (total > 0).then_some(total);
            }
            Step::Bytes(bytes, total) => {
                self.bytes_transferred = bytes;
                self.total_bytes = (total > 0).then_some(total);
            }
        }
    }

    /// Say how the transfer ended. `save` stores a received file, and answers with the
    /// name it got.
    pub fn finish(
        &mut self,
        outcome: Outcome,
        save: impl FnOnce(&str, &[u8]) -> Result<String, String>,
    ) {
        self.state = match outcome {
            Outcome::Sent => TransferState::Complete,
            Outcome::Unconfirmed => TransferState::Unconfirmed,
            Outcome::Received {
                name,
                data,
                more_files,
            } => match save(&name, &data) {
                Ok(saved_as) => {
                    self.file_name = Some(saved_as);
                    self.total_bytes = Some(data.len() as u64);
                    self.more_files = more_files;
                    TransferState::Complete
                }
                Err(e) => TransferState::Failed(e),
            },
            Outcome::Cancelled => TransferState::Cancelled,
            Outcome::Failed(e) => TransferState::Failed(e),
        };
        self.block_number = 0;
        self.total_blocks = None;
        match (self.direction, &self.state) {
            (_, TransferState::Complete | TransferState::Unconfirmed) => {
                self.bytes_transferred = self.total_bytes.unwrap_or(0);
            }
            // What had got across, as the last step said.
            (TransferDirection::Send, _) => {}
            (TransferDirection::Receive, _) => {
                self.bytes_transferred = 0;
                self.total_bytes = None;
            }
        }
    }

    /// How the transfer ended, for the activity log.
    pub fn summary(&self) -> String {
        let name = self.file_name.as_deref().unwrap_or("the file");
        let doing = match self.direction {
            TransferDirection::Send => format!("sending {name}"),
            TransferDirection::Receive => "receiving".to_string(),
        };
        let end = match (&self.state, self.direction) {
            (TransferState::Idle | TransferState::InProgress, _) => doing,
            (TransferState::Complete, TransferDirection::Send) => format!("sent {name}"),
            (TransferState::Unconfirmed, _) => {
                format!("sent {name}, not confirmed by the device")
            }
            (TransferState::Complete, TransferDirection::Receive) if self.more_files => {
                format!("received {name}, the first of several files offered")
            }
            (TransferState::Complete, TransferDirection::Receive) => format!("received {name}"),
            (TransferState::Cancelled, TransferDirection::Send) => format!(
                "{doing} cancelled after {} of {} B",
                self.bytes_transferred,
                self.total_bytes.unwrap_or(0)
            ),
            (TransferState::Cancelled, _) => format!("{doing} cancelled"),
            (TransferState::Failed(e), _) => format!("{doing} failed: {e}"),
        };
        format!("{}: {end}", format!("{:?}", self.protocol).to_uppercase())
    }
}

/// How far a transfer has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// XMODEM and YMODEM. For a send, `bytes` is how much of the file is in the blocks
    /// that the device accepted. For a receive it is an estimate.
    Blocks { done: u32, total: u32, bytes: u64 },
    /// ZMODEM: bytes done, and in all (0 if the sender did not say). A send streams, so
    /// these have gone out, but the device has not answered for them.
    Bytes(u64, u64),
}

/// How a transfer ended.
#[derive(Debug)]
pub enum Outcome {
    Sent,
    /// The device accepted every block but did not confirm the end.
    Unconfirmed,
    /// The name is the one the sender gave: empty for XMODEM, which has none.
    Received {
        name: String,
        data: Vec<u8>,
        /// The sender had more files. Only the first is taken.
        more_files: bool,
    },
    Cancelled,
    Failed(String),
}

/// A file that YMODEM or ZMODEM received.
#[derive(Debug)]
pub struct ReceivedFile {
    pub name: String,
    /// As announced, or 0.
    pub size: usize,
    pub data: Vec<u8>,
    pub more_files: bool,
}

impl From<ReceivedFile> for Outcome {
    fn from(file: ReceivedFile) -> Self {
        Self::Received {
            name: file.name,
            data: file.data,
            more_files: file.more_files,
        }
    }
}

/// How an engine that stopped early ends the transfer, and whether the device has ended
/// its side: it cancelled, or has the whole file.
struct Failure {
    outcome: Outcome,
    device_is_done: bool,
}

// YMODEM has XMODEM's.
impl From<XmodemError> for Failure {
    fn from(e: XmodemError) -> Self {
        Self {
            device_is_done: matches!(
                e,
                XmodemError::CancelledByRemote | XmodemError::EndNotConfirmed
            ),
            outcome: match e {
                XmodemError::EndNotConfirmed => Outcome::Unconfirmed,
                e => Outcome::Failed(e.to_string()),
            },
        }
    }
}

impl From<ZmodemError> for Failure {
    fn from(e: ZmodemError) -> Self {
        Self {
            device_is_done: matches!(e, ZmodemError::CancelledByRemote),
            outcome: Outcome::Failed(e.to_string()),
        }
    }
}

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
    use xmodem::{XmodemMode::Crc, BLOCK_SIZE, LARGE_BLOCK_SIZE};

    let send = |data: &[u8]| line.send(data);
    let receive = |count, timeout| line.receive(count, timeout);
    // The last block is filled up.
    let sent = |done: u32, total, block_size: usize| Step::Blocks {
        done,
        total,
        bytes: (u64::from(done) * block_size as u64).min(file.len() as u64),
    };
    let received = |done: u32, total| Step::Blocks {
        done,
        total,
        bytes: u64::from(done) * BLOCK_SIZE as u64,
    };

    let result: Result<Outcome, Failure> = match (protocol, direction) {
        (TransferProtocol::Xmodem, TransferDirection::Send) => {
            xmodem::send_xmodem(file, Crc, send, receive, |n, of| {
                progress(sent(n, of, BLOCK_SIZE))
            })
            .map(|()| Outcome::Sent)
            .map_err(Failure::from)
        }
        (TransferProtocol::Xmodem, TransferDirection::Receive) => {
            xmodem::receive_xmodem(Crc, send, receive, |n, of| progress(received(n, of)))
                .map(|data| Outcome::Received {
                    name: String::new(),
                    data,
                    more_files: false,
                })
                .map_err(Failure::from)
        }
        (TransferProtocol::Ymodem, TransferDirection::Send) => {
            ymodem::send_ymodem(file, name, send, receive, |n, of| {
                progress(sent(n, of, LARGE_BLOCK_SIZE))
            })
            .map(|()| Outcome::Sent)
            .map_err(Failure::from)
        }
        (TransferProtocol::Ymodem, TransferDirection::Receive) => {
            ymodem::receive_ymodem(send, receive, |n, of| progress(received(n, of)))
                .map(Outcome::from)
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
                .map(Outcome::from)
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
            if let Some(why) = line.why_closed() {
                // There is nobody to tell.
                return if failure.device_is_done {
                    failure.outcome
                } else {
                    Outcome::Failed(why.into())
                };
            }
            if failure.device_is_done {
                line.settle();
            } else {
                line.hang_up();
            }
            failure.outcome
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(direction: TransferDirection, outcome: Outcome) -> TransferProgress {
        let send = direction == TransferDirection::Send;
        let mut progress = TransferProgress {
            direction,
            total_bytes: send.then_some(5000),
            file_name: Some(if send { "fw.bin" } else { "folder" }.into()),
            ..TransferProgress::idle()
        };
        progress.advance(Step::Blocks {
            done: 10,
            total: 40,
            bytes: 1280,
        });
        progress.finish(outcome, |name, _| Ok(format!("{name} (2)")));
        progress
    }

    fn received(more_files: bool) -> Outcome {
        Outcome::Received {
            name: "log.txt".into(),
            data: vec![1, 2, 3],
            more_files,
        }
    }

    #[test]
    fn a_send_ends_with_the_bytes_that_the_device_has() {
        use TransferDirection::Send;
        for (outcome, bytes) in [
            (Outcome::Sent, 5000),
            (Outcome::Unconfirmed, 5000),
            (Outcome::Cancelled, 1280),
            (Outcome::Failed("timeout".into()), 1280),
        ] {
            let progress = ended(Send, outcome);
            assert_eq!(progress.bytes_transferred, bytes, "{:?}", progress.state);
            assert_eq!(progress.total_bytes, Some(5000));
        }
    }

    #[test]
    fn a_zmodem_send_ends_with_the_bytes_that_went_out() {
        let mut progress = TransferProgress::idle();
        progress.advance(Step::Bytes(1024, 5000));
        progress.finish(Outcome::Cancelled, |_, _| unreachable!());
        assert_eq!(progress.bytes_transferred, 1024);
        assert_eq!(progress.total_bytes, Some(5000));
    }

    /// The box with the word about further files must not say 0 B.
    #[test]
    fn a_saved_file_has_its_size() {
        let progress = ended(TransferDirection::Receive, received(true));
        assert!(progress.more_files);
        assert_eq!(
            (progress.bytes_transferred, progress.total_bytes),
            (3, Some(3))
        );
    }

    #[test]
    fn each_end_reads_differently_in_the_activity_log() {
        use TransferDirection::{Receive, Send};
        for (direction, outcome, summary) in [
            (Send, Outcome::Sent, "XMODEM: sent fw.bin"),
            (
                Send,
                Outcome::Unconfirmed,
                "XMODEM: sent fw.bin, not confirmed by the device",
            ),
            (
                Send,
                Outcome::Cancelled,
                "XMODEM: sending fw.bin cancelled after 1280 of 5000 B",
            ),
            (
                Send,
                Outcome::Failed("timeout".into()),
                "XMODEM: sending fw.bin failed: timeout",
            ),
            (Receive, received(false), "XMODEM: received log.txt (2)"),
            (
                Receive,
                received(true),
                "XMODEM: received log.txt (2), the first of several files offered",
            ),
            (Receive, Outcome::Cancelled, "XMODEM: receiving cancelled"),
            (
                Receive,
                Outcome::Failed("timeout".into()),
                "XMODEM: receiving failed: timeout",
            ),
        ] {
            assert_eq!(ended(direction, outcome).summary(), summary);
        }
    }

    #[test]
    fn a_file_that_could_not_be_saved_is_not_the_first_of_several() {
        let mut progress = TransferProgress::idle();
        progress.finish(received(true), |_, _| Err("disk full".into()));
        assert_eq!(progress.state, TransferState::Failed("disk full".into()));
        assert!(!progress.more_files);
    }

    /// The interface goes by these.
    #[test]
    fn the_interface_gets_the_state_by_name() {
        let progress = serde_json::to_value(ended(TransferDirection::Send, Outcome::Unconfirmed));
        let progress = progress.unwrap();
        assert_eq!(progress["state"]["status"], "Unconfirmed");
        assert_eq!(progress["more_files"], false);
    }
}
