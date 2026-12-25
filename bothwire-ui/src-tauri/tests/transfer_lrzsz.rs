//! File transfers against lrzsz, the programs most Linux devices have (gh #391,
//! #392).
//!
//! The device is a shell on a virtual serial line, and the transfer runs over a
//! real `SerialSession`, the way the app does it. After each one the shell has
//! to answer, whether the transfer completed or not.
//!
//! Needs `sx`, `rx`, `sb`, `rb`, `sz` and `rz`, from the `lrzsz` package. Set
//! `BOTHWIRE_LRZSZ_DIR` if they are not on the `PATH`:
//!
//! ```sh
//! cargo test --test transfer_lrzsz -- --ignored
//! ```
//!
//! Linux-only: `serialport` can't open a macOS pty, and Windows has no pty.
#![cfg(target_os = "linux")]

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_lib::serial::{SerialConfig, SerialSession};
use app_lib::transfer::line::{Line, CANCEL_SEQUENCE};
use app_lib::transfer::TransferDirection::{Receive, Send};
use app_lib::transfer::TransferProtocol::{Xmodem, Ymodem, Zmodem};
use app_lib::transfer::{run, Outcome, TransferDirection, TransferProtocol};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

/// As short as they get: it must be told from a stray byte.
const PROMPT: &str = "# ";
const FILE_SIZE: usize = 20_000;
const NOW: Duration = Duration::ZERO;

/// One direction of the serial line, as it was seen on the wire.
type Wire = Arc<Mutex<Vec<u8>>>;

/// What the line does to the bytes that pass.
#[derive(Default)]
struct Faults {
    /// Bytes a second in each direction, or 0 for as fast as it goes.
    speed: AtomicU32,
    /// Lose every `C` on its way to the device, which then acts like one that
    /// knows only the checksum.
    lose_crc_requests: AtomicBool,
    /// Lose the byte that comes after this many more, or none at 0: from the
    /// device, and on its way there.
    lose_from_device: AtomicU32,
    lose_to_device: AtomicU32,
    /// Becomes `lose_to_device` when the next transfer starts.
    lose_in_transfer: AtomicU32,
    /// Lose this byte when it comes alone, as ACK and EOT do, for the n-th time.
    lose_alone: Mutex<Option<Alone>>,
}

struct Alone {
    byte: u8,
    to_device: bool,
    nth: u32,
}

/// Whether to lose `data`, and count down.
fn lose_alone(alone: &mut Option<Alone>, data: &[u8], to_device: bool) -> bool {
    let Some(lose) = alone else { return false };
    if data != [lose.byte] || to_device != lose.to_device {
        return false;
    }
    lose.nth -= 1;
    let now = lose.nth == 0;
    if now {
        *alone = None;
    }
    now
}

/// A shell on the far end of a serial line, and the app's session on this one.
struct Bench {
    session: SerialSession,
    /// What the terminal has shown.
    terminal: Wire,
    transfer_active: Arc<AtomicBool>,
    transfer_received: Arc<Mutex<VecDeque<u8>>>,
    cancel: Arc<AtomicBool>,
    to_device: Wire,
    from_device: Wire,
    faults: Arc<Faults>,
    folder: tempfile::TempDir,
    shell: Box<dyn portable_pty::Child + std::marker::Send + Sync>,
    /// The device's end of the serial port.
    port: File,
    _master: Box<dyn portable_pty::MasterPty + std::marker::Send>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.shell.kill();
        let _ = self.shell.wait();
    }
}

/// Copy one direction of the line, until an end of it closes.
fn pump(
    mut from: impl Read + std::marker::Send + 'static,
    mut to: impl Write + std::marker::Send + 'static,
    seen: Wire,
    faults: Arc<Faults>,
    to_device: bool,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            let speed = faults.speed.load(Ordering::Relaxed);
            let room = if speed > 0 { 64 } else { buf.len() };
            let n = match from.read(&mut buf[..room]) {
                Ok(n) if n > 0 => n,
                // The app has not opened its end yet, or has closed it.
                Err(e) if e.raw_os_error() == Some(libc::EIO) && to_device => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                _ => return,
            };
            let mut data = buf[..n].to_vec();
            if to_device && faults.lose_crc_requests.load(Ordering::Relaxed) {
                data.retain(|&b| b != b'C');
            }
            if lose_alone(&mut faults.lose_alone.lock().unwrap(), &data, to_device) {
                continue;
            }
            let lose = match to_device {
                true => &faults.lose_to_device,
                false => &faults.lose_from_device,
            };
            match lose.load(Ordering::Relaxed) as usize {
                0 => {}
                at if at <= data.len() => {
                    data.remove(at - 1);
                    lose.store(0, Ordering::Relaxed);
                }
                at => lose.store((at - data.len()) as u32, Ordering::Relaxed),
            }
            if speed > 0 {
                std::thread::sleep(Duration::from_secs_f64(n as f64 / speed as f64));
            }
            seen.lock().unwrap().extend_from_slice(&data);
            if to.write_all(&data).is_err() {
                return;
            }
        }
    });
}

/// A pty in raw mode: the master, and the path of the port the app opens.
fn serial_port() -> (File, String) {
    unsafe {
        let (mut master, mut slave) = (0, 0);
        let mut name = [0 as libc::c_char; 256];
        let opened = libc::openpty(
            &mut master,
            &mut slave,
            name.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert_eq!(opened, 0, "openpty failed");
        let mut mode = std::mem::zeroed();
        libc::tcgetattr(slave, &mut mode);
        libc::cfmakeraw(&mut mode);
        libc::tcsetattr(slave, libc::TCSANOW, &mode);
        libc::close(slave);
        let name = std::ffi::CStr::from_ptr(name.as_ptr());
        (File::from_raw_fd(master), name.to_str().unwrap().to_owned())
    }
}

fn eventually(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    while !done() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn text(wire: &Wire) -> String {
    String::from_utf8_lossy(&wire.lock().unwrap()).into_owned()
}

impl Bench {
    fn new() -> Self {
        Self::with_config(&SerialConfig::default())
    }

    fn with_config(config: &SerialConfig) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut path = std::env::var("PATH").unwrap_or_default();
        if let Ok(dir) = std::env::var("BOTHWIRE_LRZSZ_DIR") {
            path = format!("{dir}:{path}");
        }

        let device = native_pty_system().openpty(PtySize::default()).unwrap();
        let mut shell = CommandBuilder::new("bash");
        shell.args(["--noprofile", "--norc", "-i"]);
        shell.cwd(folder.path());
        shell.env("PATH", path);
        shell.env("PS1", PROMPT);
        shell.env("TERM", "dumb");
        shell.env("HISTFILE", "/dev/null");
        let shell = device.slave.spawn_command(shell).unwrap();
        drop(device.slave);

        let (port, port_path) = serial_port();
        let (to_device, from_device) = (Wire::default(), Wire::default());
        let faults = Arc::new(Faults::default());
        let session = SerialSession::open(&port_path, config).unwrap();
        pump(
            port.try_clone().unwrap(),
            device.master.take_writer().unwrap(),
            to_device.clone(),
            faults.clone(),
            true,
        );
        pump(
            device.master.try_clone_reader().unwrap(),
            port.try_clone().unwrap(),
            from_device.clone(),
            faults.clone(),
            false,
        );

        // The app's reader, as far as a transfer is concerned.
        let terminal = Wire::default();
        let transfer_active = Arc::new(AtomicBool::new(false));
        let transfer_received = Arc::<Mutex<VecDeque<u8>>>::default();
        let (shown, active, taken) = (
            terminal.clone(),
            transfer_active.clone(),
            transfer_received.clone(),
        );
        session.start_reader(move |data| {
            if active.load(Ordering::Relaxed) {
                taken.lock().unwrap().extend(data);
            } else {
                shown.lock().unwrap().extend_from_slice(data);
            }
        });

        let bench = Self {
            session,
            terminal,
            transfer_active,
            transfer_received,
            cancel: Arc::default(),
            to_device,
            from_device,
            faults,
            folder,
            shell,
            port,
            _master: device.master,
        };
        assert!(
            eventually(Duration::from_secs(5), || text(&bench.terminal)
                .contains(PROMPT)),
            "no prompt: {:?}",
            text(&bench.terminal)
        );
        bench.type_command("command -v sx rx sb rb sz rz | wc -l; echo found");
        assert!(
            eventually(Duration::from_secs(5), || text(&bench.terminal)
                .contains("6\r\nfound\r\n")),
            "lrzsz is not installed: {:?}",
            text(&bench.terminal)
        );
        bench
    }

    fn type_command(&self, command: &str) {
        self.session
            .write(format!("{command}\r").as_bytes())
            .unwrap();
    }

    fn put(&self, name: &str, data: &[u8]) {
        std::fs::write(self.folder.path().join(name), data).unwrap();
    }

    fn get(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.folder.path().join(name)).unwrap_or_default()
    }

    /// Start `command` on the device, and a transfer `later`. `while_running` is
    /// called with the number of steps done so far.
    fn transfer(
        &self,
        command: &str,
        protocol: TransferProtocol,
        direction: TransferDirection,
        file: &[u8],
        later: Duration,
        mut while_running: impl FnMut(&Self, u32),
    ) -> Outcome {
        let line = format!("{command}; echo exit=$?");
        self.type_command(&line);
        // All of it, or a fault set for the transfer would hit the command.
        assert!(
            eventually(Duration::from_secs(5), || text(&self.from_device)
                .contains(&line)),
            "the command was not echoed"
        );
        std::thread::sleep(later);
        self.to_device.lock().unwrap().clear();
        self.from_device.lock().unwrap().clear();
        self.transfer_received.lock().unwrap().clear();
        self.transfer_active.store(true, Ordering::Relaxed);
        let lose = self.faults.lose_in_transfer.swap(0, Ordering::Relaxed);
        self.faults.lose_to_device.store(lose, Ordering::Relaxed);

        let line = Line::new(
            Box::new(self.session.writer()),
            self.transfer_received.clone(),
            self.cancel.clone(),
        );
        let steps = AtomicU32::new(0);
        let outcome = std::thread::scope(|scope| {
            let transfer = scope.spawn(|| {
                run(protocol, direction, file, "sent.bin", &line, |_| {
                    steps.fetch_add(1, Ordering::Relaxed);
                })
            });
            while !transfer.is_finished() {
                while_running(self, steps.load(Ordering::Relaxed));
                std::thread::sleep(Duration::from_millis(1));
            }
            transfer.join().unwrap()
        });
        self.terminal.lock().unwrap().clear();
        self.transfer_active.store(false, Ordering::Relaxed);
        outcome
    }

    /// The exit code of the last command, once it has ended.
    fn exit_code(&self) -> Option<i32> {
        let seen = text(&self.from_device);
        let (_, code) = seen.rsplit_once("exit=")?;
        code.split_once('\r')?.0.parse().ok()
    }

    /// The end of what the device has sent, for a message.
    fn last_from_device(&self) -> String {
        let seen = self.from_device.lock().unwrap();
        String::from_utf8_lossy(&seen[seen.len().saturating_sub(120)..]).into_owned()
    }

    /// The shell answers at once, and that is all the terminal shows.
    fn assert_console_answers(&self, what: &str) {
        assert!(
            eventually(Duration::from_secs(1), || self.exit_code().is_some()
                && text(&self.from_device).contains(PROMPT)),
            "{what} is still running: {:?}",
            self.last_from_device()
        );
        self.terminal.lock().unwrap().clear();
        self.type_command("echo $((6 * 7))");
        assert!(
            eventually(Duration::from_secs(1), || {
                let shown = text(&self.terminal);
                shown.contains("\n42\r\n") && shown.ends_with(PROMPT)
            }),
            "{what}: the console does not answer: {:?}",
            text(&self.terminal)
        );
        // Nothing of the transfer turns up later either.
        std::thread::sleep(Duration::from_millis(500));
        let shown = text(&self.terminal);
        assert!(shown.len() < 100, "{what}: the terminal shows {shown:?}");
        assert!(!shown.contains(['\x18', '\u{FFFD}']), "{what}: {shown:?}");
    }
}

/// Every byte value, and no SUB at the end, which XMODEM would lose.
fn file(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 7 + i / 251) as u8 | 1).collect()
}

/// `rx` discards its unsent output when it exits, and with it, now and then, its last
/// ACK. Then we must say so, and not log its shell out.
fn assert_sent(bench: &Bench, outcome: &Outcome, protocol: TransferProtocol, blocks: usize) {
    if let (Outcome::Unconfirmed, Xmodem) = (outcome, protocol) {
        let seen = bench.from_device.lock().unwrap();
        let acks = seen.iter().filter(|&&b| b == 0x06).count();
        assert!(acks <= blocks, "the end was acknowledged: {acks} ACKs");
        eprintln!("rx lost its last ACK");
        return;
    }
    let last = bench.last_from_device();
    assert!(matches!(outcome, Outcome::Sent), "{outcome:?}, {last:?}");
}

/// XMODEM fills the last block up.
fn assert_padded(got: &[u8], sent: &[u8]) {
    assert_eq!(got.len(), sent.len().next_multiple_of(128));
    assert!(got.starts_with(sent), "the file differs");
    assert!(got[sent.len()..].iter().all(|&b| b == 0x1A));
}

#[test]
#[ignore = "needs lrzsz"]
fn xmodem_sends_with_the_check_the_receiver_wants() {
    let data = file(FILE_SIZE);
    let blocks = data.len().div_ceil(128);
    for (command, block_size) in [("rx got.bin", 132), ("rx -c got.bin", 133)] {
        let bench = Bench::new();
        let outcome = bench.transfer(command, Xmodem, Send, &data, NOW, |_, _| {});
        assert_sent(&bench, &outcome, Xmodem, blocks);
        assert_padded(&bench.get("got.bin"), &data);
        let sent = bench.to_device.lock().unwrap().len();
        // Whole blocks and the EOT. A busy machine can have one sent again.
        assert_eq!((sent - 1) % block_size, 0, "{command}: {sent} bytes");
        assert!(sent > blocks * block_size, "{command}: {sent} bytes");
        bench.assert_console_answers(command);
    }
}

#[test]
#[ignore = "needs lrzsz"]
fn xmodem_receives_with_a_crc_and_falls_back_to_the_checksum() {
    let data = file(FILE_SIZE);
    for checksum_only in [false, true] {
        let bench = Bench::new();
        bench.put("file.bin", &data);
        let lose = &bench.faults.lose_crc_requests;
        lose.store(checksum_only, Ordering::Relaxed);
        let outcome = bench.transfer("sx file.bin", Xmodem, Receive, &[], NOW, |_, _| {});
        lose.store(false, Ordering::Relaxed);
        let Outcome::Received { data: got, .. } = outcome else {
            panic!("checksum only {checksum_only}: {outcome:?}");
        };
        assert!(got == data, "the file differs");
        // Each block leaves room for only one kind of check.
        let wire = bench.from_device.lock().unwrap().clone();
        let start = wire.windows(3).position(|w| w == [1, 1, 254]).unwrap();
        let block_size = if checksum_only { 132 } else { 133 };
        assert_eq!(wire[start + block_size..][..3], [1, 2, 253]);
        bench.assert_console_answers("sx");
    }
}

#[test]
#[ignore = "needs lrzsz"]
fn ymodem_and_zmodem_complete_in_both_directions() {
    let data = file(FILE_SIZE);
    for (command, protocol) in [("rb", Ymodem), ("rz", Zmodem)] {
        let bench = Bench::new();
        let outcome = bench.transfer(command, protocol, Send, &data, NOW, |_, _| {});
        assert!(matches!(outcome, Outcome::Sent), "{command}: {outcome:?}");
        assert!(bench.get("sent.bin") == data, "{command}: the file differs");
        bench.assert_console_answers(command);
    }
    for (command, protocol) in [("sb file.bin", Ymodem), ("sz file.bin", Zmodem)] {
        let bench = Bench::new();
        bench.put("file.bin", &data);
        let outcome = bench.transfer(command, protocol, Receive, &[], NOW, |_, _| {});
        let Outcome::Received {
            name,
            data: got,
            more_files,
        } = outcome
        else {
            panic!("{command}: {outcome:?}");
        };
        assert_eq!((name.as_str(), more_files), ("file.bin", false));
        assert!(got == data, "{command}: the file differs");
        bench.assert_console_answers(command);
    }
}

/// The normal order: `sz` runs before the transfer starts, and its first word went to
/// the terminal. It says it again only after 20 s (gh #441).
#[test]
#[ignore = "needs lrzsz"]
fn zmodem_receives_at_once_from_a_waiting_sz() {
    let data = file(2_000_000);
    let bench = Bench::new();
    bench.put("file.bin", &data);
    let start = Instant::now();
    let later = Duration::from_secs(1);
    let outcome = bench.transfer("sz file.bin", Zmodem, Receive, &[], later, |_, _| {});
    let Outcome::Received { data: got, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert!(got == data, "the file differs");
    assert!(
        start.elapsed() < Duration::from_secs(15),
        "{:?}",
        start.elapsed()
    );
    bench.assert_console_answers("sz file.bin");
}

/// We take one file. `sb` must not wait for an answer to the offer of the next.
#[test]
#[ignore = "needs lrzsz"]
fn ymodem_takes_the_first_of_several_files() {
    let data = file(FILE_SIZE);
    let bench = Bench::new();
    bench.put("file.bin", &data);
    bench.put("next.bin", &data);
    let command = "sb file.bin next.bin";
    let outcome = bench.transfer(command, Ymodem, Receive, &[], NOW, |_, _| {});
    let Outcome::Received {
        name,
        data: got,
        more_files,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!((name.as_str(), more_files), ("file.bin", true));
    assert!(got == data, "the file differs");
    bench.assert_console_answers(command);
}

/// A lost byte costs a block, not the file. The data is full of the bytes that end a
/// transfer, which the rest of a damaged block must not do.
#[test]
#[ignore = "needs lrzsz"]
fn a_lost_byte_does_not_end_the_transfer() {
    let data = [0x04, 0x18, 0x18, 0x01].repeat(FILE_SIZE / 4);
    for (command, protocol) in [("sx file.bin", Xmodem), ("sb file.bin", Ymodem)] {
        for at in [5_000, 5_100] {
            let bench = Bench::new();
            bench.put("file.bin", &data);
            let lose = &bench.faults.lose_from_device;
            let outcome = bench.transfer(command, protocol, Receive, &[], NOW, |_, steps| {
                if steps == 0 {
                    lose.store(at, Ordering::Relaxed);
                }
            });
            let Outcome::Received { data: got, .. } = outcome else {
                panic!("{command}: {outcome:?}");
            };
            assert_eq!(lose.load(Ordering::Relaxed), 0, "nothing was lost");
            assert!(got == data, "{command}: {} of {FILE_SIZE}", got.len());
            bench.assert_console_answers(command);
        }
    }

    // In the offer of the file, which `rz` then does not get.
    let bench = Bench::new();
    let mut lost = false;
    let outcome = bench.transfer("rz", Zmodem, Send, &data, NOW, |bench, _| {
        if !lost {
            let lose = &bench.faults.lose_to_device;
            lose.store(30, Ordering::Relaxed);
            lost = true;
        }
    });
    assert!(matches!(outcome, Outcome::Sent), "{outcome:?}");
    assert!(bench.get("sent.bin") == data, "rz: the file differs");
    bench.assert_console_answers("rz");
}

const SENDS: [(&str, TransferProtocol); 3] = [
    ("rx got.bin", Xmodem),
    ("rx -c got.bin", Xmodem),
    ("rb", Ymodem),
];

/// Send with whatever fault is set, and check the file on the device.
fn send_and_check(bench: &Bench, command: &str, protocol: TransferProtocol, what: &str) {
    let data = file(FILE_SIZE);
    let started = Instant::now();
    let outcome = bench.transfer(command, protocol, Send, &data, NOW, |_, _| {});
    eprintln!(
        "{command:15} {what}: {outcome:?} after {:?}",
        started.elapsed()
    );
    assert_sent(bench, &outcome, protocol, data.len().div_ceil(128));
    match protocol {
        Xmodem => assert_padded(&bench.get("got.bin"), &data),
        _ => assert!(bench.get("sent.bin") == data, "the file differs"),
    }
    bench.assert_console_answers(command);
}

/// In the first block, which is YMODEM's offer of the file, or in a later one.
#[test]
#[ignore = "needs lrzsz"]
fn a_lost_byte_does_not_end_a_send() {
    for (command, protocol) in SENDS {
        for at in [1, 2, 60, 5_000] {
            let bench = Bench::new();
            bench.faults.lose_in_transfer.store(at, Ordering::Relaxed);
            send_and_check(&bench, command, protocol, &format!("without byte {at}"));
            assert_eq!(bench.faults.lose_to_device.load(Ordering::Relaxed), 0);
        }
    }
}

#[test]
#[ignore = "needs lrzsz"]
fn a_lost_ack_or_eot_does_not_end_the_transfer() {
    const ACK: u8 = 0x06;
    const EOT: u8 = 0x04;
    let lose = |bench: &Bench, byte, to_device, nth| {
        *bench.faults.lose_alone.lock().unwrap() = Some(Alone {
            byte,
            to_device,
            nth,
        });
    };
    let is_lost = |bench: &Bench| bench.faults.lose_alone.lock().unwrap().is_none();

    for (command, protocol) in SENDS {
        for (byte, to_device, nth) in [(ACK, false, 5), (EOT, true, 1)] {
            let bench = Bench::new();
            lose(&bench, byte, to_device, nth);
            send_and_check(&bench, command, protocol, &format!("without a {byte:02x}"));
            assert!(is_lost(&bench), "nothing was lost");
        }
    }
    let data = file(FILE_SIZE);
    for (command, protocol) in [("sx file.bin", Xmodem), ("sb file.bin", Ymodem)] {
        for (byte, to_device, nth) in [(ACK, true, 5), (EOT, false, 1)] {
            let bench = Bench::new();
            bench.put("file.bin", &data);
            lose(&bench, byte, to_device, nth);
            let started = Instant::now();
            let outcome = bench.transfer(command, protocol, Receive, &[], NOW, |_, _| {});
            eprintln!("{command:15} without a {byte:02x}: {:?}", started.elapsed());
            let Outcome::Received { data: got, .. } = outcome else {
                panic!("{command}: {outcome:?}");
            };
            assert!(is_lost(&bench), "nothing was lost");
            assert!(got == data, "{command}: {} of {FILE_SIZE}", got.len());
            bench.assert_console_answers(command);
        }
    }
}

const EVERY_KIND: [(&str, TransferProtocol, TransferDirection); 7] = [
    ("rx got.bin", Xmodem, Send),
    ("rx -c got.bin", Xmodem, Send),
    ("sx file.bin", Xmodem, Receive),
    ("rb", Ymodem, Send),
    ("sb file.bin", Ymodem, Receive),
    ("rz", Zmodem, Send),
    ("sz file.bin", Zmodem, Receive),
];

/// Cancel each kind of transfer once `ready`, and check that the program on the
/// device ends at once and that the shell is usable.
fn cancel_every_kind(speed: u32, later: Duration, ready: impl Fn(u32) -> bool) {
    let data = file(4_000_000);
    for (command, protocol, direction) in EVERY_KIND {
        let bench = Bench::new();
        bench.put("file.bin", &data);
        let mut cancelled_at = None;
        let mut ended_after = None;
        let outcome = bench.transfer(
            command,
            protocol,
            direction,
            &data,
            later,
            |bench, steps| {
                bench.faults.speed.store(speed, Ordering::Relaxed);
                match cancelled_at {
                    None if ready(steps) => {
                        bench.cancel.store(true, Ordering::Relaxed);
                        cancelled_at = Some(Instant::now());
                    }
                    Some(at) if ended_after.is_none() && bench.exit_code().is_some() => {
                        ended_after = Some(at.elapsed());
                    }
                    _ => {}
                }
            },
        );
        let Some(cancelled_at) = cancelled_at else {
            let last = bench.last_from_device();
            panic!("{command}: over before the cancel: {outcome:?}, {last:?}");
        };
        let took = cancelled_at.elapsed();
        eprintln!("{command:15} at {speed:6} B/s: ended after {ended_after:?}, line free after {took:?}, exit {:?}", bench.exit_code());
        assert!(
            matches!(outcome, Outcome::Cancelled),
            "{command}: {outcome:?}"
        );
        assert!(
            // Two seconds when it threw the first cancel sequence away.
            ended_after.is_some_and(|t| t < Duration::from_secs(3)),
            "{command} did not end: {ended_after:?}"
        );
        assert_ne!(bench.exit_code(), Some(0), "{command}");
        assert!(took < Duration::from_secs(4), "{command}: {took:?}");
        bench.assert_console_answers(command);
    }
}

#[test]
#[ignore = "needs lrzsz"]
fn a_cancel_ends_lrzsz_at_once() {
    cancel_every_kind(0, NOW, |steps| steps >= 20);
}

#[test]
#[ignore = "needs lrzsz"]
fn a_cancel_ends_lrzsz_at_once_at_115200_baud() {
    cancel_every_kind(11_520, NOW, |steps| steps >= 5);
}

/// Before the first block. The program has been running for a while, so its first
/// request is gone, and both sides wait.
#[test]
#[ignore = "needs lrzsz"]
fn a_cancel_at_the_start_ends_lrzsz() {
    cancel_every_kind(0, Duration::from_millis(500), |_| true);
}

/// `rz` waits for a sender, and so does our receiver: the transfer fails on our
/// side, and `rz` must not be left waiting.
#[test]
#[ignore = "needs lrzsz"]
fn an_error_on_our_side_ends_lrzsz() {
    let bench = Bench::new();
    let outcome = bench.transfer("rz", Zmodem, Receive, &[], NOW, |_, _| {});
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    assert!(bench.exit_code().is_some(), "rz is still running");
    bench.assert_console_answers("rz");
}

/// Flow control holds the line: the cancel is quick all the same. (A pty that is
/// held takes nothing, so the sequence cannot be queued as on a real port.)
#[test]
#[ignore = "needs lrzsz"]
fn a_cancel_is_quick_while_flow_control_holds_the_line() {
    let bench = Bench::with_config(&SerialConfig {
        flow_control: "software".into(),
        ..SerialConfig::default()
    });
    let data = file(4_000_000);
    let mut cancelled_at: Option<Instant> = None;
    let mut held_at: Option<Instant> = None;
    let outcome = bench.transfer("rz", Zmodem, Send, &data, NOW, |bench, steps| {
        if steps >= 5 && held_at.is_none() {
            // XOFF
            (&bench.port).write_all(&[0x13]).unwrap();
            held_at = Some(Instant::now());
        }
        if held_at.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) && cancelled_at.is_none() {
            bench.cancel.store(true, Ordering::Relaxed);
            cancelled_at = Some(Instant::now());
        }
    });
    let took = cancelled_at.unwrap().elapsed();
    eprintln!("line free after {took:?}");
    assert!(matches!(outcome, Outcome::Cancelled), "{outcome:?}");
    assert!(took < Duration::from_secs(3), "{took:?}");
}

#[test]
#[ignore = "needs lrzsz"]
fn the_sequence_is_the_one_lrzsz_sends() {
    let bench = Bench::new();
    bench.transfer("rx got.bin", Xmodem, Send, &file(1000), NOW, |bench, _| {
        bench.cancel.store(true, Ordering::Relaxed);
    });
    let seen = bench.from_device.lock().unwrap().clone();
    assert!(seen
        .windows(CANCEL_SEQUENCE.len())
        .any(|w| w == CANCEL_SEQUENCE));
}
