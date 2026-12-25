//! The serial line while a transfer owns it, and how a transfer that did not
//! finish lets go of it (gh #392).
//!
//! The device does not see our side stop: it would wait for data, or send its
//! block again, until its own timeout, with its console unusable meanwhile. So
//! it is told, with the sequence every protocol here ends on, and what it still
//! had to say is dropped before the terminal gets the line back.
//!
//! When the port closes, what had arrived by then still counts, and after that the
//! transfer ends at once (gh #443).

use super::xmodem::{CAN, CRC_INIT};
use crate::serial::{PortEnd, SerialWriter};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const BS: u8 = 0x08;

/// What ends a transfer on the other side: the same bytes lrzsz sends. XMODEM
/// and YMODEM need two CAN in a row, ZMODEM five. The backspaces erase them
/// again if they land on a command line instead.
pub const CANCEL_SEQUENCE: [u8; 20] = [
    CAN, CAN, CAN, CAN, CAN, CAN, CAN, CAN, CAN, CAN, BS, BS, BS, BS, BS, BS, BS, BS, BS, BS,
];

/// A cancelled write that makes no progress for this long is given up: flow
/// control holds the line, or the device is gone. A driver can report progress
/// a few hundred bytes at a time, which takes a while on a slow line.
const STALL: Duration = Duration::from_millis(600);
/// The device has finished when it has been silent for this long.
const QUIET: Duration = Duration::from_millis(300);
/// How long to wait for a first answer to the cancel sequence. After a bad or
/// missing block, `rx` drops everything until the line has been silent for a
/// second, and only then asks again.
const ANSWER: Duration = Duration::from_secs(2);
/// A device that never falls silent has the terminal back this long after it
/// began, if it is past its transfer or has sent more than it can have had in a
/// buffer. It may begin late: what we had queued goes out before the cancel.
const TALKATIVE: Duration = Duration::from_secs(1);
const LEFTOVER: usize = 8192;
/// The most that letting go of the line can take.
const LONGEST_END: Duration = Duration::from_secs(10);
/// How often a device that has not stopped is told to.
const MAX_CANCELS: usize = 3;
/// A write can fail before the reader has seen that the port is gone. It looks at least
/// every 100 ms.
const LOSS_NOTICED: Duration = Duration::from_millis(500);

/// The way out to the device.
pub trait Outgoing: Send + Sync {
    /// Send every byte, waiting for the port as long as `give_up` allows. It is
    /// given the number of bytes still waiting to go out.
    fn send(&self, data: &[u8], give_up: &mut dyn FnMut(usize) -> bool) -> Result<(), String>;
    /// Throw away what was accepted but has not gone out.
    fn discard(&self);
    /// Whether the port has closed, and how. Once it has, it stays closed, even if the
    /// session gets a new one, and nothing more is received from it.
    fn port_end(&self) -> Option<PortEnd>;
}

impl Outgoing for SerialWriter {
    fn send(&self, data: &[u8], give_up: &mut dyn FnMut(usize) -> bool) -> Result<(), String> {
        self.write_until(data, give_up).map_err(String::from)
    }

    fn discard(&self) {
        self.discard_unsent();
    }

    fn port_end(&self) -> Option<PortEnd> {
        SerialWriter::port_end(self)
    }
}

/// Tells a line that is slow from one that is stuck.
struct Progress {
    waiting: usize,
    since: Instant,
    started: Instant,
}

impl Progress {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            waiting: usize::MAX,
            since: now,
            started: now,
        }
    }

    fn is_stuck(&mut self, waiting: usize) -> bool {
        if waiting < self.waiting {
            self.waiting = waiting;
            self.since = Instant::now();
        }
        self.since.elapsed() >= STALL || self.started.elapsed() >= LONGEST_END
    }
}

/// The serial line of a session, owned by one transfer.
pub struct Line {
    port: Box<dyn Outgoing>,
    /// What the session's reader has received since the transfer started. ZMODEM takes
    /// it byte by byte, and a fast device can be megabytes ahead (gh #441).
    received: Arc<Mutex<VecDeque<u8>>>,
    /// What was left of it when the port closed. If the session reconnects, `received`
    /// gets what the device says after its restart, which is not for this transfer.
    rest: OnceLock<Mutex<VecDeque<u8>>>,
    cancel: Arc<AtomicBool>,
}

impl Line {
    pub fn new(
        port: Box<dyn Outgoing>,
        received: Arc<Mutex<VecDeque<u8>>>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            port,
            received,
            rest: OnceLock::new(),
            cancel,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Why the transfer cannot go on, if the port has closed.
    pub(super) fn why_closed(&self) -> Option<&'static str> {
        self.port.port_end().map(|end| match end {
            PortEnd::Lost => "The device was unplugged",
            PortEnd::Closed => "The session was disconnected",
        })
    }

    /// Send a piece of the protocol, waiting for flow control as long as it
    /// takes. A cancel does not cut a packet short unless the line is stuck:
    /// the device would take the cancel sequence for the rest of it.
    pub fn send(&self, data: &[u8]) -> Result<(), String> {
        if self.is_cancelled() {
            return Err("Transfer cancelled".into());
        }
        if let Some(why) = self.why_closed() {
            return Err(why.into());
        }
        let mut progress = None;
        let result = self.port.send(data, &mut |waiting| {
            self.why_closed().is_some()
                || self.is_cancelled()
                    && progress.get_or_insert_with(Progress::new).is_stuck(waiting)
        });
        if result.is_err() {
            let failed = Instant::now();
            while self.why_closed().is_none()
                && !self.is_cancelled()
                && failed.elapsed() < LOSS_NOTICED
            {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        result
    }

    /// Take exactly `count` bytes, or `None` after `timeout` or a cancel, with
    /// nothing taken. Once the port has closed there is nothing to wait for.
    pub fn receive(&self, count: usize, timeout: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.is_cancelled() {
                return None;
            }
            let closed = self.why_closed().is_some();
            {
                let source = if closed {
                    self.rest.get_or_init(|| {
                        Mutex::new(std::mem::take(&mut *self.received.lock().unwrap()))
                    })
                } else {
                    &self.received
                };
                let mut received = source.lock().unwrap();
                if received.len() >= count {
                    return Some(received.drain(..count).collect());
                }
            }
            if closed || Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Tell the device that the transfer is over, and drop what it still sends.
    ///
    /// Once is not always enough: lrzsz throws away its input after each reply,
    /// and with it a cancel sequence that arrives just then. A device that goes
    /// on with the protocol is told again. So is one that says nothing, but that
    /// one may well be gone, and is not waited for a second time.
    pub fn hang_up(&self) {
        let end = Instant::now() + LONGEST_END;
        let mut answer = ANSWER;
        for _ in 0..MAX_CANCELS {
            if self.why_closed().is_some() {
                return;
            }
            self.received.lock().unwrap().clear();
            let sent = self.send_cancel();
            let (heard, silent) = self.listen(if sent { answer } else { QUIET }, end);
            let left = if silent {
                ends_at_a_console(&heard)
            } else {
                has_left(&heard)
            };
            if !sent || left || (heard.is_empty() && answer == QUIET) {
                return;
            }
            if heard.is_empty() {
                answer = QUIET;
            }
        }
    }

    /// Drop the rest of what a device sends that ended the transfer itself.
    pub fn settle(&self) {
        self.listen(QUIET, Instant::now() + LONGEST_END);
    }

    /// Whether the sequence went out, as far as we can tell. The driver may keep it
    /// until flow control lets go.
    fn send_cancel(&self) -> bool {
        let send = || {
            let mut progress = Progress::new();
            let mut stuck = false;
            self.port.send(&CANCEL_SEQUENCE, &mut |waiting| {
                stuck = progress.is_stuck(waiting);
                stuck
            })?;
            Ok::<_, String>(!stuck)
        };
        // Data stuck in front of it may leave no room for it.
        send()
            .or_else(|_| {
                self.port.discard();
                send()
            })
            .unwrap_or_else(|e| {
                log::warn!("could not tell the device that the transfer is over: {e}");
                false
            })
    }

    /// Collect what the device sends until it falls silent, waiting up to
    /// `answer` for it to begin. Also says whether it did: some never do.
    fn listen(&self, answer: Duration, end: Instant) -> (Vec<u8>, bool) {
        let mut last = Instant::now();
        let mut began = None;
        let mut heard = Vec::new();
        loop {
            let new = std::mem::take(&mut *self.received.lock().unwrap());
            if !new.is_empty() {
                heard.extend(new);
                last = Instant::now();
                began.get_or_insert(last);
            }
            let silence = if heard.is_empty() { answer } else { QUIET };
            if last.elapsed() >= silence || self.why_closed().is_some() {
                return (heard, true);
            }
            let talked_enough = || heard.len() >= LEFTOVER || has_left(&heard);
            if Instant::now() >= end
                || (began.is_some_and(|b| b.elapsed() >= TALKATIVE) && talked_enough())
            {
                return (heard, false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

pub(super) fn is_text(b: &u8) -> bool {
    matches!(b, b' '..=b'~' | b'\r' | b'\n' | b'\t' | 0x07 | 0x1B)
}

/// What a device's console prints: text in UTF-8, whose last character may be cut.
pub(super) fn is_console_text(bytes: &[u8]) -> bool {
    let whole = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return false,
    };
    whole
        .chars()
        .all(|c| c >= '\u{A0}' || u8::try_from(c).is_ok_and(|b| is_text(&b)))
}

/// Whether the last thing heard is a cancel: five CAN, and backspaces or nothing.
pub(super) fn ends_with_cancel(heard: &[u8]) -> bool {
    let end = heard.iter().rposition(|&b| b != BS).map_or(0, |i| i + 1);
    heard[..end].ends_with(&[CAN; 5])
}

/// Whether the device cancelled too: five CAN, as in ZMODEM, and then the
/// backspaces or nothing. XMODEM and YMODEM data can have any number of CAN.
pub(super) fn has_cancelled(heard: &[u8]) -> bool {
    let run = [CAN; 5];
    heard.ends_with(&run)
        || heard
            .windows(run.len() + 1)
            .any(|w| w[..run.len()] == run && w[run.len()] == BS)
}

/// Whether the device has said, with everything it sent since the cancel
/// sequence, that it has left the transfer: it cancelled as well, or only its
/// console is talking. A lone `C` asks for a block.
fn has_left(heard: &[u8]) -> bool {
    let console = heard.iter().all(is_text) && heard.iter().any(|&b| b != CRC_INIT);
    has_cancelled(heard) || console
}

/// The same once the device is silent. Its prompt may then follow the rest of a
/// block, as when `sx` is cancelled. Before that, the text may be the file.
fn ends_at_a_console(heard: &[u8]) -> bool {
    let binary = heard.iter().rposition(|b| !is_text(b));
    let text = &heard[binary.map_or(0, |i| i + 1)..];
    has_left(heard) || (text.len() >= 4 && has_left(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::xmodem::{XmodemError, ACK, EOT, NAK, SOH};
    use crate::transfer::{
        let_go, run, Outcome, Step, TransferDirection, TransferProgress, TransferProtocol,
        TransferState,
    };
    use std::sync::Weak;

    type Reply = Box<dyn FnMut(&[u8]) -> Vec<u8> + Send>;
    type Holding = Box<dyn FnMut(&DeviceState) -> Hold + Send>;

    /// A device at the other end of the line. `reply` gives what it answers to
    /// each thing it is sent.
    #[derive(Clone, Default)]
    struct Device(Arc<Mutex<DeviceState>>);

    #[derive(Default)]
    struct DeviceState {
        heard: Vec<u8>,
        reply: Option<Reply>,
        discarded: bool,
        /// How the line behaves, asked until it lets the bytes through.
        hold: Option<Holding>,
        line: Weak<Mutex<VecDeque<u8>>>,
        /// How the port closed, and when the session's reader sees it.
        end: Option<(PortEnd, Instant)>,
        /// It is gone right after its answer to this many more pieces.
        gone_after: Option<usize>,
    }

    enum Hold {
        Open,
        /// Waiting, with this many bytes still to go.
        Waiting(usize),
        /// The write fails, and the reader sees why a little later.
        Gone,
    }

    const SEEN_AFTER: Duration = Duration::from_millis(100);

    impl Outgoing for Device {
        fn send(&self, data: &[u8], give_up: &mut dyn FnMut(usize) -> bool) -> Result<(), String> {
            loop {
                let mut state = self.0.lock().unwrap();
                let hold = state.hold.take();
                let now = match hold {
                    Some(mut hold) => {
                        let now = hold(&state);
                        state.hold = Some(hold);
                        now
                    }
                    None => Hold::Open,
                };
                match now {
                    Hold::Gone => {
                        let seen = Instant::now() + SEEN_AFTER;
                        state.end.get_or_insert((PortEnd::Lost, seen));
                        return Err("port closed".into());
                    }
                    Hold::Open => break,
                    Hold::Waiting(left) => {
                        drop(state);
                        if give_up(left) {
                            return Err("gave up".into());
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            }
            let mut state = self.0.lock().unwrap();
            state.heard.extend_from_slice(data);
            let answer = state.reply.as_mut().map(|reply| reply(data));
            if let (Some(answer), Some(line)) = (answer, state.line.upgrade()) {
                line.lock().unwrap().extend(answer);
            }
            if let Some(left) = &mut state.gone_after {
                *left -= 1;
                if *left == 0 {
                    state.end = Some((PortEnd::Lost, Instant::now()));
                }
            }
            Ok(())
        }

        fn discard(&self) {
            self.0.lock().unwrap().discarded = true;
        }

        fn port_end(&self) -> Option<PortEnd> {
            let end = self.0.lock().unwrap().end;
            end.filter(|(_, seen)| Instant::now() >= *seen)
                .map(|(end, _)| end)
        }
    }

    impl Device {
        fn replying(reply: impl FnMut(&[u8]) -> Vec<u8> + Send + 'static) -> Self {
            let device = Self::default();
            device.0.lock().unwrap().reply = Some(Box::new(reply));
            device
        }

        fn held(hold: impl FnMut(&DeviceState) -> Hold + Send + 'static) -> Self {
            let device = Self::default();
            device.0.lock().unwrap().hold = Some(Box::new(hold));
            device
        }

        /// The line to this device, with `greeting` already received.
        fn line(&self, greeting: &[u8]) -> Line {
            let received = Arc::new(Mutex::new(greeting.iter().copied().collect()));
            self.0.lock().unwrap().line = Arc::downgrade(&received);
            Line::new(Box::new(self.clone()), received, Arc::default())
        }

        fn close(&self, end: PortEnd) {
            self.0.lock().unwrap().end = Some((end, Instant::now()));
        }

        fn heard(&self) -> Vec<u8> {
            self.0.lock().unwrap().heard.clone()
        }

        fn times_cancelled(&self) -> usize {
            self.heard()
                .windows(CANCEL_SEQUENCE.len())
                .filter(|w| *w == CANCEL_SEQUENCE)
                .count()
        }
    }

    /// What is still waiting must not be moved for each byte that is taken (gh #441).
    #[test]
    fn a_long_backlog_does_not_slow_a_receive_down() {
        let line = Device::default().line(&vec![0x55; 16 << 20]);
        let start = Instant::now();
        for _ in 0..20_000 {
            assert_eq!(line.receive(1, Duration::ZERO), Some(vec![0x55]));
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    const EVERY_KIND: [(TransferProtocol, TransferDirection); 6] = [
        (TransferProtocol::Xmodem, TransferDirection::Send),
        (TransferProtocol::Xmodem, TransferDirection::Receive),
        (TransferProtocol::Ymodem, TransferDirection::Send),
        (TransferProtocol::Ymodem, TransferDirection::Receive),
        (TransferProtocol::Zmodem, TransferDirection::Send),
        (TransferProtocol::Zmodem, TransferDirection::Receive),
    ];

    /// Run a transfer of a small file and cancel it after `cancel_after`.
    fn run_and_cancel(
        kind: (TransferProtocol, TransferDirection),
        line: &Line,
        cancel_after: Duration,
    ) -> (Outcome, Duration) {
        std::thread::scope(|scope| {
            let transfer =
                scope.spawn(|| run(kind.0, kind.1, &[0x37; 5000], "f.bin", line, |_| {}));
            std::thread::sleep(cancel_after);
            line.cancel.store(true, Ordering::Relaxed);
            let cancelled = Instant::now();
            (transfer.join().unwrap(), cancelled.elapsed())
        })
    }

    #[test]
    fn a_cancel_tells_the_device_in_every_protocol_and_direction() {
        for kind in EVERY_KIND {
            // It answers the way lrzsz does, and its shell is back.
            let device = Device::replying(|data| {
                if data == CANCEL_SEQUENCE {
                    [&CANCEL_SEQUENCE[..], b"\r\n$ "].concat()
                } else {
                    Vec::new()
                }
            });
            let line = device.line(b"");
            let (outcome, took) = run_and_cancel(kind, &line, Duration::from_millis(50));
            assert!(
                matches!(outcome, Outcome::Cancelled),
                "{kind:?}: {outcome:?}"
            );
            assert!(device.heard().ends_with(&CANCEL_SEQUENCE), "{kind:?}");
            assert_eq!(device.times_cancelled(), 1, "{kind:?}");
            assert!(took < Duration::from_secs(1), "{kind:?} took {took:?}");
            assert!(line.received.lock().unwrap().is_empty(), "{kind:?}");
        }
    }

    /// lrzsz drops its input after each reply, and a cancel sequence with it.
    #[test]
    fn a_device_that_goes_on_is_told_again() {
        let mut cancels = 0;
        let device = Device::replying(move |data| {
            if data != CANCEL_SEQUENCE {
                return Vec::new();
            }
            cancels += 1;
            match cancels {
                1 => vec![ACK],
                2 => vec![CRC_INIT],
                _ => CANCEL_SEQUENCE.to_vec(),
            }
        });
        device.line(b"").hang_up();
        assert_eq!(device.times_cancelled(), 3);
    }

    #[test]
    fn a_device_that_never_stops_is_told_a_limited_number_of_times() {
        let device = Device::replying(|_| vec![NAK]);
        device.line(b"").hang_up();
        assert_eq!(device.times_cancelled(), MAX_CANCELS);
    }

    #[test]
    fn an_error_on_our_side_tells_the_device() {
        // A header that has no place at the start of a receive.
        let header = b"**\x18B0100000023be50\r\n\x11";
        let device = Device::default();
        let outcome = run(
            TransferProtocol::Zmodem,
            TransferDirection::Receive,
            &[],
            "",
            &device.line(header),
            |_| {},
        );
        assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
        assert!(device.times_cancelled() > 0);
    }

    /// It may have thrown the sequence away without a word, and is told again.
    #[test]
    fn a_silent_device_is_told_again() {
        let mut cancels = 0;
        let device = Device::replying(move |_| {
            cancels += 1;
            match cancels {
                1 => Vec::new(),
                _ => CANCEL_SEQUENCE.to_vec(),
            }
        });
        let line = device.line(b"");
        line.hang_up();
        assert_eq!(device.times_cancelled(), 2);
        assert!(line.received.lock().unwrap().is_empty());
    }

    /// What was queued before the cancel goes out first, so the answer can begin late.
    /// The rest of it must not reach the terminal.
    #[test]
    fn a_late_answer_is_heard_out() {
        let device = Device::default();
        let line = device.line(b"");
        let received = line.received.clone();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(TALKATIVE);
            received.lock().unwrap().extend(CANCEL_SEQUENCE);
            std::thread::sleep(Duration::from_millis(100));
            received.lock().unwrap().extend(b"removed.\r\n$ ");
        });
        line.hang_up();
        assert!(sender.is_finished());
        assert!(line.received.lock().unwrap().is_empty());
        assert_eq!(device.times_cancelled(), 1);
    }

    /// The device that cancelled is back at its console, which the sequence
    /// would only disturb. What it sent along is dropped all the same.
    #[test]
    fn a_device_that_cancelled_is_not_told() {
        let device = Device::default();
        let line = device.line(&CANCEL_SEQUENCE);
        let outcome = run(
            TransferProtocol::Xmodem,
            TransferDirection::Send,
            &[1, 2, 3],
            "f.bin",
            &line,
            |_| {},
        );
        assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
        assert!(device.heard().is_empty());
        assert!(line.received.lock().unwrap().is_empty());
    }

    #[test]
    fn a_completed_transfer_does_not_send_the_sequence() {
        let device = Device::replying(|_| vec![ACK]);
        let outcome = run(
            TransferProtocol::Xmodem,
            TransferDirection::Send,
            &[0x37; 300],
            "f.bin",
            &device.line(&[CRC_INIT]),
            |_| {},
        );
        assert!(matches!(outcome, Outcome::Sent), "{outcome:?}");
        assert_eq!(device.times_cancelled(), 0);
    }

    /// It has the whole file. It may be writing it, or have started it already: then
    /// any byte can stop the autoboot.
    #[test]
    fn a_device_that_did_not_confirm_the_end_is_left_alone() {
        let device = Device::default();
        let line = device.line(b"\r\nHit any key to stop autoboot: 2");
        let outcome = let_go(&line, Err(XmodemError::EndNotConfirmed.into()));
        assert!(matches!(outcome, Outcome::Unconfirmed), "{outcome:?}");
        assert!(device.heard().is_empty());
    }

    /// A device with USB of its own takes the port with it when it restarts (gh #412).
    #[test]
    fn a_port_that_is_gone_at_the_end_is_not_a_failed_send() {
        use TransferProtocol::{Xmodem, Ymodem};
        // A file of 300 bytes is three blocks, or the offer and one block. After so many
        // pieces the port is gone; `answer` is to the end of the file.
        for (protocol, pieces, answer, expected) in [
            (Xmodem, 2, &[][..], "Failed"),
            (Xmodem, 3, &[], "Unconfirmed"),
            (Xmodem, 4, &[NAK], "Unconfirmed"),
            (Ymodem, 1, &[], "Failed"),
            (Ymodem, 2, &[], "Unconfirmed"),
            (Ymodem, 3, &[NAK], "Unconfirmed"),
            (Ymodem, 3, &[CRC_INIT], "Unconfirmed"),
            (Ymodem, 3, &[ACK, CRC_INIT], "Sent"),
        ] {
            let device = Device::replying(move |data| match data {
                [EOT] => answer.to_vec(),
                [SOH, 0, ..] => vec![ACK, CRC_INIT],
                _ => vec![ACK],
            });
            let mut left = pieces;
            device.0.lock().unwrap().hold = Some(Box::new(move |_| {
                left -= 1;
                match left {
                    0.. => Hold::Open,
                    _ => Hold::Gone,
                }
            }));
            let line = device.line(&[CRC_INIT]);
            let send = TransferDirection::Send;
            let outcome = run(protocol, send, &[0x37; 300], "f.bin", &line, |_| {});
            assert!(
                format!("{outcome:?}").starts_with(expected),
                "{protocol:?}, {pieces} pieces, {answer:02x?}: {outcome:?}"
            );
        }
    }

    /// The bytes in the blocks that the device accepted, and not the whole file (gh
    /// #412).
    #[test]
    fn a_cancelled_send_counts_what_the_device_accepted() {
        for (protocol, accepted) in [
            (TransferProtocol::Xmodem, 3 * 128),
            (TransferProtocol::Ymodem, 3 * 1024),
        ] {
            let device = Device::replying(|data| match data {
                // YMODEM's offer of the file.
                [SOH, 0, ..] => vec![ACK, CRC_INIT],
                [CAN, ..] => CANCEL_SEQUENCE.to_vec(),
                _ => vec![ACK],
            });
            let line = device.line(&[CRC_INIT]);
            let file = [0x37; 5000];
            let mut progress = TransferProgress {
                total_bytes: Some(5000),
                ..TransferProgress::idle()
            };
            let send = TransferDirection::Send;
            let outcome = run(protocol, send, &file, "f.bin", &line, |step| {
                progress.advance(step);
                if matches!(step, Step::Blocks { done: 3, .. }) {
                    line.cancel.store(true, Ordering::Relaxed);
                }
            });
            progress.finish(outcome, |_, _| unreachable!());
            assert_eq!(progress.state, TransferState::Cancelled);
            assert_eq!(progress.bytes_transferred, accepted, "{protocol:?}");
            assert_eq!(progress.total_bytes, Some(5000));
        }
    }

    /// `sb` with one file, and with two. It answers our refusal of the second with a
    /// cancel of its own.
    #[test]
    fn further_files_are_noticed_and_the_first_is_kept() {
        use crate::transfer::ymodem::{build_block0, build_packet};
        for (next, more_files) in [(build_block0("b.bin", 3), true), (vec![0; 128], false)] {
            let mut data = b"abc".to_vec();
            data.resize(128, 0x1A);
            let mut turns = [
                build_packet(&build_block0("a.bin", 3), 0, false),
                build_packet(&data, 1, false),
                vec![EOT],
                vec![EOT],
                Vec::new(),
                build_packet(&next, 0, false),
                CANCEL_SEQUENCE.to_vec(),
            ]
            .into_iter();
            let device = Device::replying(move |_| turns.next().unwrap_or_default());
            let outcome = run(
                TransferProtocol::Ymodem,
                TransferDirection::Receive,
                &[],
                "",
                &device.line(b""),
                |_| {},
            );
            let Outcome::Received {
                name,
                data,
                more_files: noticed,
            } = outcome
            else {
                panic!("{outcome:?}");
            };
            assert_eq!((name.as_str(), &data[..]), ("a.bin", &b"abc"[..]));
            assert_eq!(noticed, more_files);
            assert_eq!(device.times_cancelled(), usize::from(more_files));
        }
    }

    /// Flow control that never lets go: the cancel does not wait for it. What
    /// is stuck makes room for the sequence, which goes out when the line does.
    #[test]
    fn a_cancel_is_quick_on_a_stuck_line() {
        let device = Device::held(|state| match state.discarded {
            true => Hold::Open,
            false => Hold::Waiting(100),
        });
        let kind = (TransferProtocol::Xmodem, TransferDirection::Send);
        let line = device.line(&[CRC_INIT]);
        let (outcome, took) = run_and_cancel(kind, &line, Duration::from_millis(50));
        assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
        assert_eq!(device.heard(), CANCEL_SEQUENCE.repeat(2));
        assert!(took < Duration::from_secs(4), "{took:?}");
    }

    #[test]
    fn a_cancel_is_quick_when_the_port_is_gone() {
        let device = Device::held(|_| Hold::Gone);
        let kind = (TransferProtocol::Zmodem, TransferDirection::Receive);
        let line = device.line(b"");
        let (outcome, took) = run_and_cancel(kind, &line, Duration::from_millis(50));
        assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    const FAILED: [(PortEnd, &str); 2] = [
        (PortEnd::Lost, "The device was unplugged"),
        (PortEnd::Closed, "The session was disconnected"),
    ];

    fn failed_with(outcome: &Outcome, message: &str) -> bool {
        matches!(outcome, Outcome::Failed(e) if e == message)
    }

    /// The port closes at several points of a transfer with one of our own engines at the
    /// other end, while ours waits for the next piece (gh #443).
    #[test]
    fn every_transfer_ends_at_once_when_the_port_closes() {
        for (protocol, direction) in EVERY_KIND {
            let opposite = match direction {
                TransferDirection::Send => TransferDirection::Receive,
                TransferDirection::Receive => TransferDirection::Send,
            };
            // ZMODEM's receiver has confirmed the file with its third.
            for pieces in 0..3 {
                let (end, message) = FAILED[pieces % 2];
                let what = format!("{protocol:?} {direction:?}, {pieces} pieces, {end:?}");
                let to_app = Arc::new(Mutex::new(VecDeque::new()));
                let to_peer = Arc::new(Mutex::new(VecDeque::new()));
                let (app_out, peer_out) = (to_peer.clone(), to_app.clone());
                let app = Device::replying(move |data| {
                    app_out.lock().unwrap().extend(data);
                    Vec::new()
                });
                let mut left = pieces;
                let peer = Device::replying(move |data| {
                    if left > 0 {
                        left -= 1;
                        peer_out.lock().unwrap().extend(data);
                    }
                    Vec::new()
                });
                let app_line = Line::new(Box::new(app.clone()), to_app, Arc::default());
                let peer_line = Line::new(Box::new(peer.clone()), to_peer, Arc::default());
                let file = [0x37; 5000];
                let (outcome, took) = std::thread::scope(|scope| {
                    let ours =
                        scope.spawn(|| run(protocol, direction, &file, "f.bin", &app_line, |_| {}));
                    scope.spawn(|| run(protocol, opposite, &file, "f.bin", &peer_line, |_| {}));
                    std::thread::sleep(Duration::from_millis(100));
                    assert!(!ours.is_finished(), "{what}");
                    app.close(end);
                    let closed = Instant::now();
                    let outcome = ours.join().unwrap();
                    peer.close(end);
                    (outcome, closed.elapsed())
                });
                assert!(failed_with(&outcome, message), "{what}: {outcome:?}");
                assert!(took < Duration::from_secs(1), "{what}: {took:?}");
                assert_eq!(app.times_cancelled(), 0, "{what}");
            }
        }
    }

    /// The write fails before the session's reader has seen the port go.
    #[test]
    fn every_transfer_says_why_a_write_failed() {
        for kind in EVERY_KIND {
            let device = Device::held(|_| Hold::Gone);
            // Enough for each to answer.
            let line = device.line(&[CRC_INIT]);
            let started = Instant::now();
            let outcome = run(kind.0, kind.1, &[0x37; 300], "f.bin", &line, |_| {});
            let took = started.elapsed();
            assert!(failed_with(&outcome, FAILED[0].1), "{kind:?}: {outcome:?}");
            // ZMODEM first gives a sender half a second to speak.
            assert!(took < Duration::from_millis(1500), "{kind:?}: {took:?}");
        }
    }

    /// The answer to the last block is in, and the device restarts (gh #391, #412).
    #[test]
    fn what_came_before_the_unplug_still_counts() {
        use TransferProtocol::{Xmodem, Ymodem};
        let unplugged = || TransferState::Failed(FAILED[0].1.into());
        // The file is three blocks, or the offer and one block.
        for (protocol, pieces, state, bytes) in [
            (Xmodem, 2, unplugged(), 256),
            (Xmodem, 3, TransferState::Unconfirmed, 300),
            (Xmodem, 4, TransferState::Complete, 300),
            (Ymodem, 1, unplugged(), 0),
            (Ymodem, 2, TransferState::Unconfirmed, 300),
            (Ymodem, 3, TransferState::Complete, 300),
        ] {
            let device = Device::replying(|data| match data {
                [SOH, 0, ..] => vec![ACK, CRC_INIT],
                _ => vec![ACK],
            });
            device.0.lock().unwrap().gone_after = Some(pieces);
            let line = device.line(&[CRC_INIT]);
            let mut progress = TransferProgress {
                total_bytes: Some(300),
                ..TransferProgress::idle()
            };
            let started = Instant::now();
            let send = TransferDirection::Send;
            let outcome = run(protocol, send, &[0x37; 300], "f.bin", &line, |step| {
                progress.advance(step)
            });
            assert!(started.elapsed() < Duration::from_secs(1), "{protocol:?}");
            progress.finish(outcome, |_, _| unreachable!());
            assert_eq!(progress.state, state, "{protocol:?}, {pieces} pieces");
            assert_eq!(progress.bytes_transferred, bytes, "{protocol:?}, {pieces}");
        }
    }

    /// The session has reconnected, and `received` gets what the device says now.
    #[test]
    fn what_comes_after_a_reconnect_is_not_for_the_transfer() {
        let device = Device::default();
        let line = device.line(b"abc");
        device.close(PortEnd::Lost);
        let long = Duration::from_secs(5);
        let started = Instant::now();
        assert_eq!(line.receive(1, long), Some(b"a".to_vec()));
        line.received.lock().unwrap().extend(b"boot");
        assert_eq!(line.receive(3, long), None);
        assert_eq!(line.receive(2, long), Some(b"bc".to_vec()));
        assert_eq!(line.receive(1, long), None);
        assert_eq!(line.send(b"x"), Err(FAILED[0].1.into()));
        assert!(device.heard().is_empty());
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// The device cancelled, and that is why the transfer ended.
    #[test]
    fn a_cancel_by_the_device_before_the_unplug_is_the_reason() {
        let device = Device::default();
        let line = device.line(&CANCEL_SEQUENCE);
        device.close(PortEnd::Lost);
        let kind = (TransferProtocol::Xmodem, TransferDirection::Send);
        let outcome = run(kind.0, kind.1, &[1, 2, 3], "f.bin", &line, |_| {});
        assert!(
            failed_with(&outcome, "Transfer cancelled by remote"),
            "{outcome:?}"
        );
    }

    /// Whether the device goes before the cancel or while it is told of it.
    #[test]
    fn a_cancel_wins_over_an_unplug() {
        for kind in EVERY_KIND {
            let device = Device::default();
            let line = device.line(b"");
            line.cancel.store(true, Ordering::Relaxed);
            device.close(PortEnd::Lost);
            let started = Instant::now();
            let outcome = run(kind.0, kind.1, &[0x37; 300], "f.bin", &line, |_| {});
            assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
            assert!(started.elapsed() < Duration::from_millis(500), "{kind:?}");
            assert!(device.heard().is_empty(), "{kind:?}");
        }
        let device = Device::default();
        let line = device.line(b"");
        std::thread::scope(|scope| {
            let telling = scope.spawn(|| line.hang_up());
            std::thread::sleep(Duration::from_millis(100));
            assert!(!telling.is_finished());
            device.close(PortEnd::Lost);
            let closed = Instant::now();
            telling.join().unwrap();
            assert!(closed.elapsed() < Duration::from_millis(500));
        });
    }

    /// The device would take the sequence for the rest of a block that is cut
    /// short, so a line that is only slow gets to finish it.
    #[test]
    fn a_cancel_lets_a_slow_line_finish_the_packet() {
        let mut left = 400;
        let device = Device::held(move |_| {
            left -= 1;
            match left {
                0.. => Hold::Waiting(left as usize),
                _ => Hold::Open,
            }
        });
        let kind = (TransferProtocol::Xmodem, TransferDirection::Send);
        let line = device.line(&[CRC_INIT]);
        run_and_cancel(kind, &line, Duration::from_millis(50));
        let heard = device.heard();
        assert_eq!(heard[0], SOH);
        assert_eq!(heard[133..], CANCEL_SEQUENCE.repeat(2));
    }

    /// A sender has data under way when it is cancelled. None of it may reach
    /// the terminal, which gets the line when `hang_up` returns.
    #[test]
    fn what_is_still_under_way_is_dropped() {
        let device = Device::default();
        let line = device.line(b"");
        let received = line.received.clone();
        let sender = std::thread::spawn(move || {
            for _ in 0..40 {
                received.lock().unwrap().extend([0x18, 0x58, 0x00, 0xFF]);
                std::thread::sleep(Duration::from_millis(10));
            }
            received.lock().unwrap().extend(CANCEL_SEQUENCE);
            received.lock().unwrap().extend(b"$ ");
        });
        line.hang_up();
        assert!(sender.is_finished());
        assert!(line.received.lock().unwrap().is_empty());
    }

    /// A device with more than a second of the file still under way. What has come
    /// by then ends in text, as most files do, and that is not a prompt.
    #[test]
    fn a_long_rest_of_the_file_is_dropped() {
        let device = Device::default();
        let line = device.line(b"");
        let received = line.received.clone();
        let sender = std::thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(1500) {
                received
                    .lock()
                    .unwrap()
                    .extend([&[0x01][..], &[b'x'; 127]].concat());
                std::thread::sleep(Duration::from_millis(5));
            }
            received
                .lock()
                .unwrap()
                .extend([&CANCEL_SEQUENCE[..], b"$ "].concat());
        });
        line.hang_up();
        assert!(sender.is_finished());
        assert!(line.received.lock().unwrap().is_empty());
        assert_eq!(device.times_cancelled(), 2);
    }

    /// One that streams data whatever it is told does not keep the line either.
    #[test]
    fn a_device_that_never_falls_silent_does_not_keep_the_line() {
        let device = Device::default();
        let line = device.line(b"");
        let received = line.received.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let stream = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                received.lock().unwrap().extend([0xA5; 128]);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let started = Instant::now();
        line.hang_up();
        let took = started.elapsed();
        stop.store(true, Ordering::Relaxed);
        stream.join().unwrap();
        assert!(took < Duration::from_secs(6), "{took:?}");
        assert_eq!(device.times_cancelled(), MAX_CANCELS);
    }

    /// A device that logs all the time does not keep the line.
    #[test]
    fn a_talking_console_gets_the_line_back() {
        let device = Device::default();
        let line = device.line(b"");
        let received = line.received.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let console = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                received.lock().unwrap().extend(b"temperature 21.5\r\n");
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = Instant::now();
        line.hang_up();
        let took = started.elapsed();
        stop.store(true, Ordering::Relaxed);
        console.join().unwrap();
        assert!(took < Duration::from_secs(2), "{took:?}");
        assert_eq!(device.times_cancelled(), 1);
    }

    #[test]
    fn knows_a_console_from_a_transfer() {
        for left in [
            &b"\r\n$ "[..],
            b"$ ",
            b"C:\\> ",
            &CANCEL_SEQUENCE,
            b"\x01\x02\x18\x18\x18\x18\x18",
            b"\x18\x18\x18\x18\x18\x08\x08\r\n\xE2\x9E\x9C ",
        ] {
            assert!(has_left(left) && ends_at_a_console(left), "{left:?}");
        }
        for going_on in [
            &[NAK][..],
            b"C",
            b"CC",
            &[ACK, CRC_INIT],
            b"rz\r**\x18B00",
            b"\x01\x01\xFEtext in a block\xE1\x05",
            b"\x01\x01\xFE\x18\x18\x18\x18\x18\x18\xE1\x05",
        ] {
            assert!(!has_left(going_on), "{going_on:?}");
            assert!(!ends_at_a_console(going_on), "{going_on:?}");
        }
        // Text at the end of what has come so far may be the file.
        let prompt_after_a_block = b"\x01\x01\xFEabc\xE1\x05\r\n$ ";
        assert!(!has_left(prompt_after_a_block));
        assert!(ends_at_a_console(prompt_after_a_block));
    }
}
