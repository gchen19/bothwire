//! XMODEM and YMODEM over a line that loses, changes, doubles or adds a byte (gh
//! #391).
//!
//! Both ends run on a simulated line with its own clock, so a transfer that waits
//! for a minute takes no time, and every run is the same. The other end is our own
//! engine, or a separate and simple model of what a device does.

use super::line::CANCEL_SEQUENCE;
use super::xmodem::{
    build_packet_checksum, build_packet_crc, receive_xmodem, send_xmodem, XmodemMode, ACK,
    BLOCK_SIZE, CAN, CRC_INIT, EOT, LARGE_BLOCK_SIZE, NAK, SOH, STX, SUB,
};
use super::ymodem::{build_block0, receive_ymodem, send_ymodem};
use super::SIMULATED_NOW;
use crate::test_rng::check;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ---- The line ----

/// A byte takes this long, about as at 9600 baud.
const BYTE: Duration = Duration::from_millis(1);

const DEVICE: usize = 0;
const APP: usize = 1;

#[derive(Debug, Clone, Copy)]
enum Fault {
    Lose,
    Double,
    /// Replace the byte, unless it is this one already.
    Change(u8),
    Flip(u8),
    /// Add a byte behind it.
    Insert(u8),
    /// The port is gone before this byte.
    Unplug,
}

/// What happens to the byte with this number, of those that one end sends.
type Faults = Vec<(usize, usize, Fault)>;

#[derive(Default)]
struct End {
    /// What is on its way here, and when it arrives.
    inbox: VecDeque<(Duration, u8)>,
    /// While it does not run: how many bytes it waits for, and until when.
    waiting: Option<(usize, Duration)>,
    /// Everything it sent, piece by piece.
    sent: Vec<Vec<u8>>,
    done: bool,
}

/// What each end sent, piece by piece.
type Sent = [Vec<Vec<u8>>; 2];

struct State {
    now: Duration,
    running: usize,
    ends: [End; 2],
    faults: Faults,
    unplugged: Option<Duration>,
}

impl State {
    fn has(&self, end: usize, count: usize) -> bool {
        let last = self.ends[end].inbox.get(count - 1);
        let now = self.unplugged.map_or(self.now, |at| self.now.min(at));
        last.is_some_and(|(at, _)| *at <= now)
    }

    fn check_port(&self) -> Result<(), String> {
        match self.unplugged {
            Some(at) if at <= self.now => Err("port closed".into()),
            _ => Ok(()),
        }
    }
}

/// A serial line. One end runs at a time, until it waits; then the clock moves to
/// the next thing that happens.
struct Wire {
    state: Mutex<State>,
    turn: Condvar,
    start: Instant,
}

/// One end of the line, with the functions the engines need.
#[derive(Clone, Copy)]
struct Port<'a> {
    wire: &'a Wire,
    end: usize,
}

impl Port<'_> {
    fn send(&self, data: &[u8]) -> Result<(), String> {
        let mut state = self.wire.state.lock().unwrap();
        state.check_port()?;
        let mut at = state.now;
        let before: usize = state.ends[self.end].sent.iter().map(Vec::len).sum();
        state.ends[self.end].sent.push(data.to_vec());
        for (i, &byte) in data.iter().enumerate() {
            let number = before + i;
            let fault = state
                .faults
                .iter()
                .find(|(end, n, _)| (*end, *n) == (self.end, number))
                .map(|(_, _, fault)| *fault);
            let arrives: &[u8] = match fault {
                None => &[byte],
                Some(Fault::Lose) => &[],
                Some(Fault::Double) => &[byte, byte],
                Some(Fault::Change(other)) => &[other],
                Some(Fault::Flip(bits)) => &[byte ^ bits],
                Some(Fault::Insert(other)) => &[byte, other],
                Some(Fault::Unplug) => {
                    state.unplugged = Some(at);
                    break;
                }
            };
            // A lost byte takes its time as well.
            at += BYTE;
            for (i, &b) in arrives.iter().enumerate() {
                at += BYTE * i as u32;
                state.ends[1 - self.end].inbox.push_back((at, b));
            }
        }
        self.wait(state, usize::MAX, at).check_port()
    }

    /// Exactly `count` bytes, or `None` after `timeout` or when the port is gone, with
    /// nothing taken, as `Line::receive` does it.
    fn receive(&self, count: usize, timeout: Duration) -> Option<Vec<u8>> {
        let mut state = self.wire.state.lock().unwrap();
        let deadline = state.now + timeout;
        if !state.has(self.end, count) {
            state = self.wait(state, count, deadline);
        }
        let here = state.has(self.end, count);
        here.then(|| {
            let bytes = state.ends[self.end].inbox.drain(..count);
            bytes.map(|(_, b)| b).collect()
        })
    }

    fn byte(&self, timeout: Duration) -> Option<u8> {
        self.receive(1, timeout).map(|b| b[0])
    }

    fn sleep(&self, time: Duration) {
        let state = self.wire.state.lock().unwrap();
        let end = state.now + time;
        drop(self.wait(state, usize::MAX, end));
    }

    fn now(&self) -> Duration {
        self.wire.state.lock().unwrap().now
    }

    /// Let the other end run until `count` bytes are here, or it is `until`.
    fn wait<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        count: usize,
        until: Duration,
    ) -> MutexGuard<'a, State> {
        state.ends[self.end].waiting = Some((count, until));
        self.hand_over(&mut state);
        self.await_turn(state)
    }

    fn await_turn<'a>(&'a self, mut state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        while state.running != self.end {
            state = self.wire.turn.wait(state).unwrap();
        }
        state.ends[self.end].waiting = None;
        SIMULATED_NOW.set(Some(self.wire.start + state.now));
        state
    }

    fn hand_over(&self, state: &mut State) {
        let next = |end: &End| {
            let (count, until) = end.waiting?;
            let until = state.unplugged.map_or(until, |at| until.min(at));
            let here = end.inbox.get(count - 1);
            Some(here.map_or(until, |(at, _)| until.min(*at)))
        };
        let due = [next(&state.ends[0]), next(&state.ends[1])];
        let first = (0..2)
            .filter(|&end| !state.ends[end].done)
            .min_by_key(|&end| due[end].unwrap_or(state.now));
        if let Some(first) = first {
            state.now = state.now.max(due[first].unwrap_or(state.now));
            state.running = first;
            if first != self.end {
                self.wire.turn.notify_all();
            }
        }
    }

    fn finish(&self) {
        let mut state = self.wire.state.lock().unwrap();
        state.ends[self.end].done = true;
        self.hand_over(&mut state);
    }
}

/// What came of a transfer.
struct Ran<D, A> {
    device: D,
    app: A,
    /// When the app's side was done.
    took: Duration,
    sent: Sent,
    unplugged: Option<Duration>,
}

fn run<D: Send, A: Send>(
    faults: Faults,
    device: impl FnOnce(Port) -> D + Send,
    app: impl FnOnce(Port) -> A + Send,
) -> Ran<D, A> {
    let wire = Wire {
        state: Mutex::new(State {
            now: Duration::ZERO,
            running: DEVICE,
            ends: Default::default(),
            faults,
            unplugged: None,
        }),
        turn: Condvar::new(),
        start: Instant::now(),
    };
    let port = |end| Port { wire: &wire, end };
    let (device, (app, took)) = std::thread::scope(|scope| {
        let device = scope.spawn(|| {
            drop(port(DEVICE).await_turn(wire.state.lock().unwrap()));
            let result = device(port(DEVICE));
            port(DEVICE).finish();
            result
        });
        let app = scope.spawn(|| {
            drop(port(APP).await_turn(wire.state.lock().unwrap()));
            let result = app(port(APP));
            let took = port(APP).now();
            port(APP).finish();
            (result, took)
        });
        (device.join().unwrap(), app.join().unwrap())
    });
    let state = wire.state.into_inner().unwrap();
    let unplugged = state.unplugged;
    let sent = state.ends.map(|end| end.sent);
    Ran {
        device,
        app,
        took,
        sent,
        unplugged,
    }
}

// ---- The device ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Checksum,
    Crc,
    Ymodem,
}

const SECOND: Duration = Duration::from_secs(1);

fn packet(kind: Kind, block: &[u8], number: u8) -> Vec<u8> {
    match kind {
        Kind::Checksum => build_packet_checksum(block, number),
        _ => build_packet_crc(block, number, block.len() == LARGE_BLOCK_SIZE),
    }
}

/// The blocks of a file as a device sends them, numbered from 1, or from 0 with the
/// name first.
fn blocks(kind: Kind, file: &[u8]) -> Vec<Vec<u8>> {
    let mut blocks = Vec::new();
    if kind == Kind::Ymodem {
        blocks.push(build_block0("f.bin", file.len()));
    }
    let mut rest = file;
    while !rest.is_empty() {
        let size = match kind {
            Kind::Ymodem if rest.len() > BLOCK_SIZE => LARGE_BLOCK_SIZE,
            _ => BLOCK_SIZE,
        };
        let (block, after) = rest.split_at(size.min(rest.len()));
        rest = after;
        let mut block = block.to_vec();
        block.resize(size, SUB);
        blocks.push(block);
    }
    blocks
}

/// A device that sends a file, along the lines of `sx` and `sb`.
fn device_sends(port: Port, kind: Kind, file: &[u8]) -> Result<(), String> {
    let request = if kind == Kind::Checksum {
        NAK
    } else {
        CRC_INIT
    };
    let wait_for = |wanted: &[u8], seconds: u32| {
        let end = port.now() + seconds * SECOND;
        loop {
            match port.byte(end.saturating_sub(port.now())) {
                Some(b) if wanted.contains(&b) => return Some(b),
                Some(_) => {}
                None => return None,
            }
        }
    };
    // Until it is acknowledged. A device clears its input first.
    let deliver = |packet: &[u8]| {
        for _ in 0..10 {
            while port.byte(Duration::ZERO).is_some() {}
            port.send(packet)?;
            if wait_for(&[ACK, NAK, CRC_INIT], 10) == Some(ACK) {
                return Ok(());
            }
        }
        Err(match packet {
            [EOT] => "the app did not confirm the end".to_string(),
            _ => format!("no ACK for block {}", packet[1]),
        })
    };

    wait_for(&[request], 60).ok_or("not asked for the file")?;
    let first = if kind == Kind::Ymodem { 0 } else { 1 };
    for (i, block) in blocks(kind, file).iter().enumerate() {
        deliver(&packet(kind, block, (first + i) as u8))?;
        if kind == Kind::Ymodem && i == 0 {
            wait_for(&[CRC_INIT], 10);
        }
    }
    deliver(&[EOT])?;
    if kind == Kind::Ymodem {
        wait_for(&[CRC_INIT], 15).ok_or("not asked for the next file")?;
        deliver(&packet(kind, &[0; BLOCK_SIZE], 0))
            .map_err(|_| "the app did not confirm the end of the batch")?;
    }
    Ok(())
}

enum Heard {
    Block(u8, Vec<u8>),
    End,
    Damaged,
    Nothing,
}

/// Read a block, if one starts within `patience`. A device gives up on it soon after
/// its bytes stop coming.
fn hear(port: Port, kind: Kind, patience: Duration) -> Heard {
    let size = match port.byte(patience) {
        Some(SOH) => BLOCK_SIZE,
        Some(STX) => LARGE_BLOCK_SIZE,
        Some(EOT) if port.byte(SECOND / 10).is_none() => return Heard::End,
        Some(_) => 0,
        None => return Heard::Nothing,
    };
    let check = if kind == Kind::Checksum { 1 } else { 2 };
    let body = match size {
        0 => None,
        _ => port.receive(2 + size + check, 2 * SECOND),
    };
    if let Some(body) = body {
        let block = &body[2..2 + size];
        if packet(kind, block, body[0])[1..] == body {
            return Heard::Block(body[0], block.to_vec());
        }
    }
    while port.byte(SECOND / 10).is_some() {}
    Heard::Damaged
}

/// How a device receives.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Manner {
    /// Along the lines of `rx` and `rb`.
    Plain,
    /// It answers the first EOT with NAK, as many do.
    RefusesEnd,
    /// It asks for a block again with `C`, as bootloaders do (ST's IAP example, U-Boot),
    /// and cancels after a few seconds without one.
    AsksAgain,
}

fn device_receives(port: Port, kind: Kind, manner: Manner) -> Result<Vec<u8>, String> {
    let request = if kind == Kind::Checksum {
        NAK
    } else {
        CRC_INIT
    };
    let mut file = Vec::new();
    let mut size = None;
    let mut refuse_end = manner == Manner::RefusesEnd;
    let (again, patience, most_problems) = match manner {
        Manner::AsksAgain => (request, SECOND, 6),
        _ => (NAK, 5 * SECOND, 15),
    };
    let mut next = if kind == Kind::Ymodem { 0u8 } else { 1 };
    let mut started = false;
    port.send(&[request])?;
    let mut problems = 0;
    loop {
        match hear(port, kind, patience) {
            Heard::Block(number, block) if number == next => {
                problems = 0;
                started = true;
                next = next.wrapping_add(1);
                port.send(&[ACK])?;
                if kind == Kind::Ymodem && size.is_none() {
                    let digits = block[6..].split(|&b| b == 0).next().unwrap();
                    size = Some(std::str::from_utf8(digits).unwrap().parse().unwrap());
                    port.send(&[CRC_INIT])?;
                } else {
                    file.extend(block);
                }
            }
            Heard::Block(number, _) if started && number == next.wrapping_sub(1) => {
                port.send(&[ACK])?;
            }
            Heard::End if refuse_end => {
                refuse_end = false;
                port.send(&[NAK])?;
            }
            Heard::End => {
                port.send(&[ACK])?;
                break;
            }
            Heard::Block(..) | Heard::Damaged | Heard::Nothing => {
                problems += 1;
                if problems == most_problems {
                    port.send(&[CAN, CAN])?;
                    return Err("gave up".into());
                }
                port.send(&[if started { again } else { request }])?;
            }
        }
    }
    if let Some(size) = size {
        // The next file, of which there is none.
        for _ in 0..10 {
            port.send(&[CRC_INIT])?;
            match hear(port, kind, 5 * SECOND) {
                Heard::Block(0, _) => {
                    port.send(&[ACK])?;
                    break;
                }
                Heard::End => port.send(&[ACK])?,
                _ => {}
            }
        }
        file.truncate(size);
    }
    Ok(file)
}

fn app_sends(port: Port, kind: Kind, file: &[u8]) -> Result<(), String> {
    let send = |data: &[u8]| port.send(data);
    let receive = |count, timeout| port.receive(count, timeout);
    match kind {
        Kind::Ymodem => {
            send_ymodem(file, "f.bin", send, receive, |_, _| {}).map_err(|e| e.to_string())
        }
        _ => {
            send_xmodem(file, XmodemMode::Crc, send, receive, |_, _| {}).map_err(|e| e.to_string())
        }
    }
}

fn app_receives(port: Port, kind: Kind) -> Result<Vec<u8>, String> {
    let send = |data: &[u8]| port.send(data);
    let receive = |count, timeout| port.receive(count, timeout);
    match kind {
        Kind::Ymodem => receive_ymodem(send, receive, |_, _| {})
            .map(|file| {
                assert_eq!(file.name, "f.bin");
                file.data
            })
            .map_err(|e| e.to_string()),
        _ => receive_xmodem(XmodemMode::Crc, send, receive, |_, _| {}).map_err(|e| e.to_string()),
    }
}

// ---- The tests ----

/// Bytes that mean something in the protocol, and no SUB at the end.
fn file(size: usize) -> Vec<u8> {
    let bytes = [0x37, EOT, CAN, CAN, SOH, 0xFB, NAK, 0x00, ACK, 0xA5, STX];
    let mut file: Vec<u8> = (0..size)
        .map(|i| bytes[(i + i / 100) % bytes.len()])
        .collect();
    file[size - 1] = b'.';
    file
}

/// `XMODEM` fills the last block up.
fn is_file(got: &[u8], file: &[u8]) -> bool {
    let end = got.iter().rposition(|&b| b != SUB).map_or(0, |i| i + 1);
    got[..end] == *file
}

/// For a byte in the middle of a block, which can only make the check fail.
const DAMAGE: [Fault; 4] = [
    Fault::Lose,
    Fault::Double,
    Fault::Flip(0x01),
    Fault::Insert(CAN),
];
/// For a byte with a meaning, or beside one.
const FAULTS: [Fault; 14] = [
    Fault::Lose,
    Fault::Double,
    Fault::Flip(0x01),
    Fault::Flip(0x80),
    Fault::Change(EOT),
    Fault::Change(CAN),
    Fault::Change(CRC_INIT),
    Fault::Change(b'x'),
    Fault::Insert(EOT),
    Fault::Insert(CAN),
    Fault::Insert(SOH),
    Fault::Insert(ACK),
    Fault::Insert(NAK),
    Fault::Insert(CRC_INIT),
];

type Results = (Result<(), String>, Result<Vec<u8>, String>, Sent);

/// Run a transfer without a fault, and then with each fault at each place. It gives the
/// sender's result, the receiver's, and what went over the line.
fn with_every_fault(kind: Kind, file: &[u8], transfer: impl Fn(Faults) -> Results) {
    let (sent, received, wire) = transfer(Vec::new());
    assert_eq!(sent, Ok(()), "{kind:?}, no fault");
    assert!(is_file(&received.unwrap(), file), "{kind:?}, no fault");
    let receiver = if wire[DEVICE][0].len() == 1 {
        DEVICE
    } else {
        APP
    };

    let mut bad = Vec::new();
    for end in [DEVICE, APP] {
        let mut start = 0;
        let last = wire[end].len() - 1;
        for (piece, bytes) in wire[end].iter().enumerate() {
            for at in 0..bytes.len() {
                let inside = (4..bytes.len().saturating_sub(3)).contains(&at);
                let faults = if inside { &DAMAGE[..] } else { &FAULTS };
                for &fault in faults {
                    let (sent, received, _) = transfer(vec![(end, start + at, fault)]);
                    let arrived = received.as_ref().is_ok_and(|got| is_file(got, file));
                    // The receiver is gone after its last ACK, that of the end or, for
                    // YMODEM, of the batch. If that is lost, nobody answers when the
                    // sender asks again, and it cannot know.
                    let unknown = (end, piece) == (receiver, last);
                    // An ACK out of nowhere, for the block that is to show which check
                    // the sender uses: it goes on without that block.
                    let skipped = kind == Kind::Checksum
                        && end == APP
                        && piece == 3
                        && matches!(fault, Fault::Insert(ACK));
                    let right = match &sent {
                        Ok(()) => arrived,
                        Err(e) if unknown => arrived && e.contains("confirm the end"),
                        Err(_) => skipped && received.is_err(),
                    };
                    if !right {
                        let received = received.map(|got| got.len());
                        let byte = bytes[at];
                        bad.push(format!(
                            "{fault:?} at byte {at} ({byte:02x}) of piece {piece} from {end}: \
                             {sent:?}, {received:?}"
                        ));
                    }
                }
            }
            start += bytes.len();
        }
    }
    let shown = bad[..bad.len().min(30)].join("\n");
    assert!(bad.is_empty(), "{kind:?}, {} bad runs:\n{shown}", bad.len());
}

const KINDS: [(Kind, usize); 3] = [
    // Block 4 has the number of an EOT.
    (Kind::Crc, 600),
    (Kind::Checksum, 300),
    (Kind::Ymodem, 1100),
];

fn send_with_every_fault((kind, size): (Kind, usize), manner: Manner) {
    let file = file(size);
    with_every_fault(kind, &file, |faults| {
        let ran = run(
            faults,
            |port| device_receives(port, kind, manner),
            |port| app_sends(port, kind, &file),
        );
        (ran.app, ran.device, ran.sent)
    });
}

#[test]
fn one_fault_does_not_end_an_xmodem_send() {
    send_with_every_fault(KINDS[0], Manner::RefusesEnd);
    send_with_every_fault(KINDS[1], Manner::Plain);
}

#[test]
fn one_fault_does_not_end_a_ymodem_send() {
    send_with_every_fault(KINDS[2], Manner::Plain);
}

#[test]
fn one_fault_does_not_end_a_ymodem_send_that_is_refused_the_end() {
    send_with_every_fault(KINDS[2], Manner::RefusesEnd);
}

/// It does not wait as long as we do for an answer.
#[test]
fn one_fault_does_not_end_a_send_to_a_device_that_asks_again_with_c() {
    send_with_every_fault(KINDS[0], Manner::AsksAgain);
    send_with_every_fault(KINDS[2], Manner::AsksAgain);
}

#[test]
fn one_fault_does_not_end_a_receive() {
    for (kind, size) in KINDS {
        let file = file(size);
        with_every_fault(kind, &file, |faults| {
            let ran = run(
                faults,
                |port| device_sends(port, kind, &file),
                |port| app_receives(port, kind),
            );
            (ran.device, ran.app, ran.sent)
        });
    }
}

#[test]
fn one_fault_does_not_end_a_transfer_between_our_own_ends() {
    for (kind, size) in [KINDS[0], KINDS[2]] {
        let file = file(size);
        with_every_fault(kind, &file, |faults| {
            let ran = run(
                faults,
                |port| app_sends(port, kind, &file),
                |port| app_receives(port, kind),
            );
            (ran.device, ran.app, ran.sent)
        });
    }
}

/// Unplugged at each byte: the app ends within a second, and says that a file is complete
/// only if it is (gh #443).
#[test]
fn an_unplug_ends_a_transfer_at_any_byte() {
    for (kind, size) in KINDS {
        let file = file(size);
        let send = |faults| {
            let device = |port: Port| device_receives(port, kind, Manner::RefusesEnd);
            let ran = run(faults, device, |port| app_sends(port, kind, &file));
            (ran.app, ran.took, ran.sent, ran.unplugged)
        };
        let receive = |faults| {
            let device = |port: Port| device_sends(port, kind, &file);
            let ran = run(faults, device, |port| app_receives(port, kind));
            if let Ok(got) = &ran.app {
                assert!(is_file(got, &file), "{kind:?}: {} bytes", got.len());
            }
            (ran.app.map(drop), ran.took, ran.sent, ran.unplugged)
        };
        for (transfer, sending) in [
            (
                &send as &dyn Fn(Faults) -> (Result<(), String>, _, Sent, _),
                true,
            ),
            (&receive, false),
        ] {
            let (_, _, wire, _) = transfer(Vec::new());
            for end in [DEVICE, APP] {
                let ends_with = wire[end].iter().rposition(|piece| piece == &[EOT]);
                let end_at = ends_with.map(|i| wire[end][..i].iter().map(Vec::len).sum::<usize>());
                let total: usize = wire[end].iter().map(Vec::len).sum();
                let answers = if kind == Kind::Ymodem { 4 } else { 1 };
                for at in 0..total {
                    let (result, took, _, unplugged) = transfer(vec![(end, at, Fault::Unplug)]);
                    let what = format!("{kind:?}, sending: {sending}, byte {at} from {end}");
                    let waited = took.saturating_sub(unplugged.unwrap());
                    assert!(waited < SECOND, "{what}: {waited:?}");
                    // The sender's last EOT has every block before it.
                    match (end_at, result) {
                        (Some(end), Err(e)) if sending && at >= end => {
                            assert!(e.contains("confirm the end"), "{what}: {e}")
                        }
                        (Some(end), Err(e)) if at > end => panic!("{what}: {e}"),
                        // The app's last answers come after the whole file: that to the
                        // end, and for YMODEM those around it.
                        (_, Err(e)) if !sending && end == APP && at + answers >= total => {
                            panic!("{what}: {e}")
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

/// Files of any size and content on a line that is bad all the time. Such a transfer may
/// fail, but not with a wrong file, nor with a sender that thinks it arrived. The line
/// does not make up an ACK here: for the sender, that is one. (A CRC of 16 bits lets one
/// damaged block in 65,536 pass, so with a hundred times the cases this can fail.)
///
/// XMODEM from a device is left out. If the device counts an ACK for the wrong block it can
/// end the file early, and XMODEM does not say how long a file is.
#[test]
fn prop_no_number_of_faults_makes_a_wrong_file_complete() {
    let (complete, runs) = (Cell::new(0), Cell::new(0));
    check(
        "prop_no_number_of_faults_makes_a_wrong_file_complete",
        2000,
        |rng| {
            let size = rng.range(1, 4000);
            let mut file = rng.bytes_biased(size, &[SOH, STX, EOT, ACK, NAK, CAN, CRC_INIT]);
            file.push(b'.');
            let ends = rng.below(3);
            let kind = match ends {
                0 => Kind::Ymodem,
                _ => *rng.pick(&[Kind::Crc, Kind::Ymodem]),
            };
            let (sender, receiver) = (DEVICE, APP);
            let mut faults = Faults::new();
            for _ in 0..rng.range(2, 6) {
                let (end, bytes) = *rng.pick(&[(sender, size + 200), (receiver, 20)]);
                let noise = *rng.pick(&[EOT, NAK, CAN, CRC_INIT, SOH, b'x']);
                let fault = match rng.below(5) {
                    0 => Fault::Lose,
                    1 => Fault::Flip(1 << rng.below(8)),
                    2 => Fault::Change(noise),
                    3 if end == sender => Fault::Double,
                    _ => Fault::Insert(noise),
                };
                faults.push((end, rng.below(bytes), fault));
            }
            let what = format!("ends {ends}, {kind:?}, {size} bytes, {faults:?}");
            let (sent, received) = match ends {
                1 => {
                    let manner = *rng.pick(&[Manner::Plain, Manner::RefusesEnd, Manner::AsksAgain]);
                    let ran = run(
                        faults
                            .iter()
                            .map(|&(end, at, f)| (1 - end, at, f))
                            .collect(),
                        |port| device_receives(port, kind, manner),
                        |port| app_sends(port, kind, &file),
                    );
                    (ran.app, ran.device)
                }
                0 => {
                    let ran = run(
                        faults,
                        |port| device_sends(port, kind, &file),
                        |port| app_receives(port, kind),
                    );
                    (ran.device, ran.app)
                }
                _ => {
                    let ran = run(
                        faults,
                        |port| app_sends(port, kind, &file),
                        |port| app_receives(port, kind),
                    );
                    (ran.device, ran.app)
                }
            };
            let arrived = received.as_ref().is_ok_and(|got| is_file(got, &file));
            let result = received.map(|got| got.len());
            // What the device makes of a bad line (1) is not up to us.
            let fine = ends == 1 || arrived || result.is_err();
            assert!(fine, "{what}: {sent:?}, {result:?}");
            assert!(arrived || sent.is_err(), "{what}: {sent:?}, {result:?}");
            complete.set(complete.get() + u32::from(arrived));
            runs.set(runs.get() + 1);
        },
    );
    // Most get through, or this shows little.
    assert!(complete.get() * 2 > runs.get());
}

/// Send every block, each once it is asked for, and leave the end to the test.
fn all_but_the_end(port: Port, kind: Kind, file: &[u8]) {
    send_blocks(port, kind, &blocks(kind, file));
}

fn send_blocks(port: Port, kind: Kind, blocks: &[Vec<u8>]) {
    let first = if kind == Kind::Ymodem { 0 } else { 1 };
    port.byte(SECOND * 5);
    for (i, block) in blocks.iter().enumerate() {
        port.send(&packet(kind, block, (first + i) as u8)).unwrap();
        assert_eq!(port.byte(SECOND * 5), Some(ACK), "block {i}");
        if kind == Kind::Ymodem && i == 0 {
            port.byte(SECOND);
        }
    }
}

/// Simple firmware does not wait for our answer to the end, or repeats it quickly.
/// The file is complete, whatever its console says next.
#[test]
fn what_follows_the_end_does_not_undo_it() {
    let log = b"heap 20480 free\r\n".repeat(30);
    let file = file(300);
    for kind in [Kind::Crc, Kind::Ymodem] {
        for tail in [
            &b"\r\nsent 3 blocks\r\n> "[..],
            &[EOT, EOT],
            &[EOT, EOT, b'\r', b'\n', b'>'],
            "\r\n\u{279C} ~ ".as_bytes(),
            &log,
        ] {
            let ran = run(
                Vec::new(),
                |port| {
                    all_but_the_end(port, kind, &file);
                    port.send(&[&[EOT], tail].concat())
                },
                |port| app_receives(port, kind),
            );
            let what = format!("{kind:?}, {:?}", String::from_utf8_lossy(tail));
            assert_eq!(ran.app, Ok(file.clone()), "{what}");
            assert!(ran.took < 20 * SECOND, "{what}: {:?}", ran.took);
        }

        for (every, text) in [(200, &[EOT][..]), (300, &[EOT]), (100, b"tick\r\n")] {
            let ran = run(
                Vec::new(),
                |port| {
                    all_but_the_end(port, kind, &file);
                    port.send(&[EOT]).unwrap();
                    for _ in 0..200 {
                        port.sleep(Duration::from_millis(every));
                        if port.byte(Duration::ZERO) == Some(ACK) && text == [EOT] {
                            return;
                        }
                        port.send(text).unwrap();
                    }
                },
                |port| app_receives(port, kind),
            );
            let what = format!("{kind:?}, {text:?} every {every} ms");
            assert_eq!(ran.app, Ok(file.clone()), "{what}");
            assert!(ran.took < 20 * SECOND, "{what}: {:?}", ran.took);
        }
    }
}

/// The number of block 4 is an EOT as well, and a header can turn into one.
#[test]
fn a_damaged_block_is_not_the_end() {
    let file = file(600);
    for (at, fault) in [
        (3 * 133, Fault::Lose),
        (3 * 133, Fault::Change(EOT)),
        (2 * 133, Fault::Change(EOT)),
        (2 * 133 - 1, Fault::Insert(EOT)),
    ] {
        let ran = run(
            vec![(DEVICE, at, fault)],
            |port| device_sends(port, Kind::Crc, &file),
            |port| app_receives(port, Kind::Crc),
        );
        assert!(is_file(&ran.app.unwrap(), &file), "{at}");
        // Once is enough.
        let naks = ran.sent[APP].iter().filter(|b| **b == [NAK]).count();
        assert_eq!(naks, 1, "{fault:?} at {at}");
    }
}

/// Block 0 says how long the file is.
#[test]
fn a_ymodem_file_that_ends_early_is_not_complete() {
    let file = file(2048);
    let cut_off = Err("The device ended the file after 1024 of 2048 bytes".into());
    for (sent, expected) in [(1, cut_off), (2, Ok(file.clone()))] {
        let ran = run(
            Vec::new(),
            |port| {
                let mut short = blocks(Kind::Ymodem, &file);
                short.truncate(1 + sent);
                send_blocks(port, Kind::Ymodem, &short);
                for _ in 0..10 {
                    port.send(&[EOT]).unwrap();
                    if port.byte(SECOND * 5) == Some(ACK) {
                        break;
                    }
                }
            },
            |port| app_receives(port, Kind::Ymodem),
        );
        assert!(ran.app == expected, "{sent} blocks: {:?}", ran.app.err());
    }
    // The size is optional.
    let ran = run(
        Vec::new(),
        |port| {
            let mut block0 = b"f.bin".to_vec();
            block0.resize(BLOCK_SIZE, 0);
            port.byte(SECOND * 5);
            port.send(&packet(Kind::Ymodem, &block0, 0)).unwrap();
            port.byte(SECOND * 5);
            port.send(&packet(Kind::Ymodem, &[b'.'; BLOCK_SIZE], 1))
                .unwrap();
            port.byte(SECOND * 5);
            port.send(&[EOT]).unwrap();
            port.sleep(SECOND);
            port.send(&[EOT]).unwrap();
        },
        |port| app_receives(port, Kind::Ymodem),
    );
    assert_eq!(ran.app, Ok(vec![b'.'; BLOCK_SIZE]));
}

/// A device that stops after `acks` answers, the last of them for the last block.
fn stops_after(port: Port, kind: Kind, acks: usize) {
    port.send(&[CRC_INIT]).unwrap();
    for i in 0..acks {
        while !matches!(hear(port, kind, 5 * SECOND), Heard::Block(..)) {}
        port.send(&[ACK]).unwrap();
        if kind == Kind::Ymodem && i == 0 {
            port.send(&[CRC_INIT]).unwrap();
        }
    }
}

/// Some bootloaders start the new program at once. We cannot tell that from one that
/// lost the end, and say so.
#[test]
fn a_send_is_complete_only_when_the_device_says_so() {
    for (kind, acks, size) in [
        (Kind::Crc, 3, 300),
        (Kind::Crc, 0, 0),
        (Kind::Ymodem, 2, 300),
    ] {
        let ran = run(
            Vec::new(),
            |port| stops_after(port, kind, acks),
            |port| app_sends(port, kind, &vec![0x37; size]),
        );
        let error = ran.app.expect_err("nothing acknowledged the end");
        assert!(
            error.contains("did not confirm the end"),
            "{kind:?}: {error}"
        );
        assert!(ran.took < 40 * SECOND, "{kind:?}: {:?}", ran.took);
        assert!(ran.sent[APP].ends_with(&vec![vec![EOT]; 3]), "{kind:?}");
    }
}

/// `rx` can lose its own last ACK when it exits. Its shell is back then, and would take
/// another EOT for the end of the input, and log out.
#[test]
fn the_end_is_not_sent_again_to_a_shell() {
    let prompts = [
        &b"\r\nCount: 300\r\ndevice$ "[..],
        b"# ",
        b"$ ",
        b"> ",
        b"\0\xFFboot\r\n",
    ];
    let kinds = [(Kind::Crc, 3), (Kind::Ymodem, 2)];
    for ((kind, acks), prompt) in kinds.into_iter().flat_map(|k| prompts.map(|p| (k, p))) {
        let ran = run(
            Vec::new(),
            |port| {
                stops_after(port, kind, acks);
                while port.byte(60 * SECOND) != Some(EOT) {}
                port.send(prompt).unwrap();
                let mut typed = Vec::new();
                while let Some(byte) = port.byte(60 * SECOND) {
                    typed.push(byte);
                }
                typed
            },
            |port| app_sends(port, kind, &[0x37; 300]),
        );
        let error = ran.app.expect_err("nothing acknowledged the end");
        assert!(error.contains("did not confirm the end"), "{error}");
        let what = format!("{kind:?}, {:?}", String::from_utf8_lossy(prompt));
        assert!(ran.device.is_empty(), "{what}: {:02x?}", ran.device);
    }
}

/// A bootloader says what it does before it is done and confirms the end.
#[test]
fn an_ack_that_comes_after_text_counts() {
    for (kind, acks) in [(Kind::Crc, 3), (Kind::Ymodem, 2)] {
        for text in ["Writing flash...\r\n", "Checking the CRC\r\n"] {
            let ran = run(
                Vec::new(),
                |port| {
                    stops_after(port, kind, acks);
                    while port.byte(60 * SECOND) != Some(EOT) {}
                    port.send(text.as_bytes()).unwrap();
                    port.sleep(5 * SECOND);
                    port.send(&[ACK]).unwrap();
                },
                |port| app_sends(port, kind, &[0x37; 300]),
            );
            assert_eq!(ran.app, Ok(()), "{kind:?}, {text}");
            let ends = ran.sent[APP].iter().filter(|b| **b == [EOT]).count();
            assert_eq!(ends, 1, "{kind:?}, {text}");
        }
    }
}

/// A console does not have to speak UTF-8. In YMODEM the size says that the file is whole.
#[test]
fn a_whole_ymodem_file_ends_whatever_follows() {
    let file = file(300);
    let null_block = packet(Kind::Ymodem, &[0; BLOCK_SIZE], 0);
    for tail in [
        &b"done\r\n\0"[..],
        b"\r\nr\xE9ussi\r\n> ",
        b"\r\n\xCD\xEA\xB3\xC9\r\n> ",
        b"\x08\x08ok\r\n",
        b"\x0Cmenu",
        &null_block,
    ] {
        let ran = run(
            Vec::new(),
            |port| {
                all_but_the_end(port, Kind::Ymodem, &file);
                port.send(&[&[EOT], tail].concat()).unwrap();
            },
            |port| app_receives(port, Kind::Ymodem),
        );
        let what = String::from_utf8_lossy(tail);
        assert_eq!(ran.app, Ok(file.clone()), "{what:?}");
        assert!(ran.took < 20 * SECOND, "{what:?}: {:?}", ran.took);
    }
}

/// XMODEM does not say how long the file is, so what is left of a block that lost its
/// beginning must not pass for the end, even if it is much shorter than a block.
#[test]
fn an_xmodem_file_does_not_end_at_an_eot_in_a_block_that_lost_its_beginning() {
    let mut file = vec![0xE9; 384];
    file[BLOCK_SIZE + 90] = EOT;
    let lost = (133..133 + 3 + 90).map(|at| (DEVICE, at, Fault::Lose));
    let ran = run(
        lost.collect(),
        |port| device_sends(port, Kind::Crc, &file),
        |port| app_receives(port, Kind::Crc),
    );
    assert!(is_file(&ran.app.unwrap(), &file));
}

/// Its shell had the line before we answered the end.
#[test]
fn a_shell_that_is_back_gets_only_the_ack() {
    let file = file(300);
    for prompt in ["\r\nsent 1 block\r\ndevice$ ", "# "] {
        let ran = run(
            Vec::new(),
            |port| {
                all_but_the_end(port, Kind::Ymodem, &file);
                while port.byte(SECOND).is_some() {}
                port.send(&[&[EOT], prompt.as_bytes()].concat()).unwrap();
                let mut typed = Vec::new();
                while let Some(byte) = port.byte(60 * SECOND) {
                    typed.push(byte);
                }
                typed
            },
            |port| app_receives(port, Kind::Ymodem),
        );
        assert_eq!(ran.app, Ok(file.clone()), "{prompt}");
        assert_eq!(ran.device, [ACK], "{prompt}");
    }
}

/// We take one file. The sender would wait for our answer to the next.
#[test]
fn a_sender_with_another_file_is_told_to_stop() {
    let file = file(300);
    let ran = run(
        Vec::new(),
        |port| {
            all_but_the_end(port, Kind::Ymodem, &file);
            for answer in [NAK, ACK] {
                port.send(&[EOT]).unwrap();
                while port.byte(60 * SECOND) != Some(answer) {}
            }
            assert_eq!(port.byte(5 * SECOND), Some(CRC_INIT));
            let block0 = build_block0("next.bin", 300);
            port.send(&packet(Kind::Ymodem, &block0, 0)).unwrap();
            port.receive(CANCEL_SEQUENCE.len(), 5 * SECOND)
        },
        |port| app_receives(port, Kind::Ymodem),
    );
    assert_eq!(ran.app, Ok(file));
    assert_eq!(ran.device, Some(CANCEL_SEQUENCE.to_vec()));
}

/// A sender that knows nothing of a batch ends with its file.
#[test]
fn a_shell_is_not_asked_for_the_next_file() {
    let file = file(100);
    let ran = run(
        Vec::new(),
        |port| {
            while port.byte(60 * SECOND) != Some(CRC_INIT) {}
            for (number, block) in blocks(Kind::Ymodem, &file).iter().enumerate() {
                port.send(&packet(Kind::Ymodem, block, number as u8))
                    .unwrap();
                while port.byte(60 * SECOND) != Some(ACK) {}
            }
            while port.byte(SECOND).is_some() {}
            for answer in [NAK, ACK] {
                port.send(&[EOT]).unwrap();
                while port.byte(60 * SECOND) != Some(answer) {}
            }
            port.send(b"\r\ndevice$ ").unwrap();
            let mut typed = 0;
            while port.byte(60 * SECOND).is_some() {
                typed += 1;
            }
            typed
        },
        |port| app_receives(port, Kind::Ymodem),
    );
    assert!(is_file(&ran.app.unwrap(), &file));
    assert_eq!(ran.device, 1);
}

/// The shell echoes the command, and the program says what it does.
#[test]
fn what_the_device_prints_first_does_not_end_a_send() {
    let file = file(300);
    for kind in [Kind::Crc, Kind::Checksum, Kind::Ymodem] {
        let ran = run(
            Vec::new(),
            |port| {
                port.send("Waiting for a file. ".repeat(8).as_bytes())
                    .unwrap();
                port.sleep(3 * SECOND);
                device_receives(port, kind, Manner::Plain)
            },
            |port| app_sends(port, kind, &file),
        );
        assert_eq!(ran.app, Ok(()), "{kind:?}");
        assert!(is_file(&ran.device.unwrap(), &file), "{kind:?}");
    }
}

/// An empty file is only an end. The device can refuse it once, too.
#[test]
fn an_empty_file_waits_for_the_device() {
    for manner in [Manner::Plain, Manner::RefusesEnd] {
        let ran = run(
            Vec::new(),
            |port| {
                port.sleep(5 * SECOND);
                device_receives(port, Kind::Crc, manner)
            },
            |port| app_sends(port, Kind::Crc, &[]),
        );
        assert_eq!(
            (ran.app, ran.device),
            (Ok(()), Ok(Vec::new())),
            "{manner:?}"
        );
    }
}

/// A stray byte before an ACK used to give one ACK too many, which then counted for
/// a later block. With that one damaged, the device had a short file and we said Sent.
#[test]
fn a_late_ack_does_not_count_for_the_next_block() {
    let file = file(300);
    // Behind the request, before the ACK of block 1, or behind that.
    for (stray, fault) in [
        (0, Fault::Insert(b'x')),
        (1, Fault::Insert(b'x')),
        (1, Fault::Change(b'x')),
    ] {
        for damaged in 133..3 * 133 {
            let ran = run(
                vec![(DEVICE, stray, fault), (APP, damaged, Fault::Flip(0x01))],
                |port| device_receives(port, Kind::Crc, Manner::Plain),
                |port| app_sends(port, Kind::Crc, &file),
            );
            let arrived = ran.device.is_ok_and(|got| is_file(&got, &file));
            assert!(
                arrived && ran.app.is_ok(),
                "{fault:?}, {damaged}: {:?}",
                ran.app
            );
        }
    }
}

/// The device cancels just after its ACK, while we do not wait for anything.
#[test]
fn a_cancel_behind_an_ack_counts() {
    let ran = run(
        Vec::new(),
        |port| {
            port.send(&[CRC_INIT]).unwrap();
            assert!(matches!(
                hear(port, Kind::Crc, 5 * SECOND),
                Heard::Block(..)
            ));
            // The first ACK is noise, so that we are slow to go on.
            port.send(&[ACK, CAN, CAN]).unwrap();
            port.sleep(60 * SECOND);
        },
        |port| app_sends(port, Kind::Crc, &[0x37; 300]),
    );
    assert_eq!(ran.app, Err("Transfer cancelled by remote".into()));
}

/// The device goes away after the first block, or restarts and prints its log.
#[test]
fn a_receive_gives_up_in_the_end() {
    for kind in [Kind::Crc, Kind::Ymodem] {
        for log in [&b""[..], b"[12.5] temperature 21.5\r\n"] {
            let ran = run(
                Vec::new(),
                |port| {
                    all_but_the_end(
                        port,
                        kind,
                        &file(if kind == Kind::Crc { 100 } else { 1100 }),
                    );
                    for _ in 0..100 {
                        port.sleep(5 * SECOND);
                        port.send(log).unwrap();
                    }
                },
                |port| app_receives(port, kind),
            );
            assert!(ran.app.is_err(), "{kind:?}");
            let about_a_minute = 45 * SECOND..80 * SECOND;
            assert!(
                about_a_minute.contains(&ran.took),
                "{kind:?}: {:?}",
                ran.took
            );
            let to_console = ran.sent[APP].len();
            assert!(to_console < 20, "{kind:?}: {to_console} bytes");
        }
    }
}

/// Programs for these protocols hold the sequence that cancels a transfer.
#[test]
fn a_cancel_sequence_in_a_damaged_block_is_data() {
    let mut file = vec![0x37; 300];
    file[150..160].fill(CAN);
    file[160..170].fill(0x08);
    for kind in [Kind::Crc, Kind::Checksum] {
        let size = packet(kind, &[0; BLOCK_SIZE], 1).len();
        for fault in [Fault::Lose, Fault::Change(b'x')] {
            let ran = run(
                vec![(DEVICE, size, fault)],
                |port| device_sends(port, kind, &file),
                |port| app_receives(port, kind),
            );
            assert_eq!(ran.app.as_ref(), Ok(&file), "{kind:?}, {fault:?}");
        }
    }
}

/// The device's user stops it in the middle of a block.
#[test]
fn a_cancel_behind_half_a_block_counts() {
    for prompt in [&b""[..], b"\r\n$ "] {
        let ran = run(
            Vec::new(),
            |port| {
                port.byte(5 * SECOND);
                let blocks = blocks(Kind::Crc, &[0x37; 300]);
                port.send(&packet(Kind::Crc, &blocks[0], 1)).unwrap();
                port.byte(5 * SECOND);
                port.send(&packet(Kind::Crc, &blocks[1], 2)[..60]).unwrap();
                port.send(&CANCEL_SEQUENCE).unwrap();
                port.send(prompt).unwrap();
            },
            |port| app_receives(port, Kind::Crc),
        );
        assert_eq!(ran.app, Err("Transfer cancelled by remote".into()));
        assert!(ran.took < 25 * SECOND, "{:?}", ran.took);
    }
}
