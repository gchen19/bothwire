//! Serial I/O end to end (gh #315): a real headless `bothwire direct` session
//! against the fake Zephyr-shell device from gh #314, driven over the session's
//! script socket — the path the CLI, the MCP and Python scripts all use.
//!
//! Every case checks two sides: what the session returned (`get_buffer`,
//! `wait_for`, `hex_dump`, `session_info`, the session log) and what the
//! device's own oracle says crossed the wire (`rx_raw`, `rx_line`, `upload`,
//! hexdump SHA-256, byte counters). That is what tells "Bothwire sent the wrong
//! bytes" apart from "Bothwire showed the right bytes wrongly".
//!
//! Deterministic: every device is seeded, so content is fixed and only the
//! arrival timing of chunked writes varies, which is the thing under test.
//!
//! Linux-only: `serialport` can't open a macOS pty (see `direct_lifecycle.rs`),
//! and Windows has no pty. Hardware RTS/CTS can't be modelled on a pty at all;
//! that belongs to the HIL lane (gh #319).
#![cfg(target_os = "linux")]

mod fake_device;
mod session_client;

use std::time::{Duration, Instant};

use fake_device::FakeDevice;
use serde_json::{json, Value};
use session_client::{fake_hexdump_bytes, find, hex_lower, sha256_hex, Session};

const PROMPT: &str = "uart:~$ ";

/// A device with the given extra flags; always at the session's baud rate, so
/// the device's baud check also proves `bothwire direct --baud 115200` took.
fn device(extra: &[&str]) -> FakeDevice {
    let mut args = vec!["--baud", "115200"];
    args.extend_from_slice(extra);
    FakeDevice::spawn(&args)
}

/// The `rx_line` texts the device has recognised so far.
fn rx_lines(dev: &FakeDevice) -> Vec<String> {
    dev.events_of("rx_line")
        .iter()
        .map(|e| e["line"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// `bothwire <args>` against session `s`.
fn cli(s: &Session, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_bothwire"))
        .args(args)
        .args(["--session", &s.id])
        .env("BOTHWIRE_SOCKET_DIR", s.socket_dir())
        .output()
        .expect("run bothwire")
}

/// Poll `cond` for up to `timeout`.
fn eventually(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait until the device has received at least `n` raw bytes since the last
/// `rx_raw(true)`, then return them.
fn wire_bytes(dev: &FakeDevice, n: usize) -> Vec<u8> {
    let mut got = Vec::new();
    eventually(Duration::from_secs(3), || {
        got = dev.rx_raw(false);
        got.len() >= n
    });
    got
}

fn event_index(events: &[Value], pred: impl Fn(&Value) -> bool) -> Option<usize> {
    events.iter().position(pred)
}

// ── TX line endings ──────────────────────────────────────────────────────────
//
// Bothwire has no TX line-ending *translation* (the `line_ending` setting is an
// RX display option in the GUI), so the contract is: `send` puts exactly the
// bytes it was given on the wire, whichever terminator the caller chose. Each
// device `eol_in` mode then decides whether that terminator ends a line, and
// the oracle's `rx_line` events show the device saw what the wire carried.

fn tx_line_endings(eol_in: &str) {
    let dev = device(&["--seed", "1", "--no-echo", "--eol-in", eol_in]);
    let mut s = Session::start(&dev.link, &[]);
    let mut sent: Vec<u8> = Vec::new();

    for (name, term) in [("cr", "\r"), ("lf", "\n"), ("crlf", "\r\n")] {
        let tag = format!("tx-{eol_in}-{name}");
        let line = format!("echo {tag}{term}");
        let honoured = match eol_in {
            "any" => true,
            "cr" => term.contains('\r'),
            "lf" => term.contains('\n'),
            "crlf" => term == "\r\n",
            other => panic!("unknown eol_in {other}"),
        };

        dev.rx_raw(true);
        s.get_buffer(true);
        s.send_ok(&line);
        sent.extend_from_slice(line.as_bytes());

        assert_eq!(
            wire_bytes(&dev, line.len()),
            line.as_bytes(),
            "eol_in={eol_in}: `send` of {line:?} must reach the wire byte for byte"
        );
        if honoured {
            s.wait_for(&format!("{tag}\r\n{PROMPT}"), 3.0);
        } else {
            // A terminator the device doesn't honour: nothing may come back.
            std::thread::sleep(Duration::from_millis(150));
            assert!(
                !s.get_buffer(false).contains(&tag),
                "eol_in={eol_in} answered {line:?}, which it should not honour"
            );
        }
        assert_eq!(
            rx_lines(&dev).contains(&format!("echo {tag}")),
            honoured,
            "eol_in={eol_in}, terminator {name}: oracle lines {:?}",
            rx_lines(&dev)
        );
        if !honoured {
            // Ctrl-C discards the half-typed line, as on a real shell.
            assert_eq!(s.send_hex(&[0x03])["ok"], true);
            sent.push(0x03);
            s.wait_for(&format!("^C\r\n{PROMPT}"), 3.0);
        }
    }

    if eol_in == "any" {
        // The CLI's escape handling, end to end: `bothwire send 'echo …\r\n'`
        // must put a real CR LF on the wire, not backslashes.
        dev.rx_raw(true);
        let out = cli(&s, &["send", r"echo cli-esc\r\n"]);
        assert!(out.status.success(), "bothwire send: {out:?}");
        sent.extend_from_slice(b"echo cli-esc\r\n");
        assert_eq!(wire_bytes(&dev, 14), b"echo cli-esc\r\n");
        s.wait_for(&format!("cli-esc\r\n{PROMPT}"), 3.0);
    }

    // The session's own record of what it sent agrees with the wire.
    assert_eq!(s.hex_bytes("TX"), sent, "hex view TX vs what was sent");
    assert_eq!(s.session_info()["bytes_sent"], sent.len() as u64);
    assert_eq!(dev.state()["rx_bytes"], sent.len() as u64);
}

#[test]
fn tx_line_endings_reach_the_wire_unchanged_eol_in_any() {
    tx_line_endings("any");
}

#[test]
fn tx_line_endings_reach_the_wire_unchanged_eol_in_cr() {
    tx_line_endings("cr");
}

#[test]
fn tx_line_endings_reach_the_wire_unchanged_eol_in_lf() {
    tx_line_endings("lf");
}

#[test]
fn tx_line_endings_reach_the_wire_unchanged_eol_in_crlf() {
    tx_line_endings("crlf");
}

// ── `bothwire send`, then `bothwire receive` ─────────────────────────────────

/// Each `receive --wait-for` is for the answer to the last `send`, however quick
/// the device was, and not for an older one (gh #408).
#[test]
fn cli_receive_waits_for_the_answer_to_the_last_send() {
    let dev = device(&["--no-echo"]);
    let s = Session::start(&dev.link, &[]);
    let wait = |args: &[&str]| cli(&s, &[&["receive", "--timeout", "0.5"], args].concat());

    for (flag, pattern) in [("--wait-for", "one"), ("--wait-for-regex", "o.e")] {
        assert!(cli(&s, &["send", r"echo one\r"]).status.success());
        // Long enough for the answer to be there before the wait starts.
        std::thread::sleep(Duration::from_millis(300));
        let out = wait(&[flag, pattern]);
        assert!(out.status.success(), "{flag}: {out:?}");

        // This one gets no answer with `one` in it.
        assert!(cli(&s, &["send", r"echo two\r"]).status.success());
        let out = wait(&[flag, pattern]);
        assert_eq!(out.status.code(), Some(1), "{flag}: {out:?}");
        let out = wait(&[flag, pattern, "--whole-buffer"]);
        assert!(out.status.success(), "{flag}: {out:?}");
    }
}

// ── RX line endings ──────────────────────────────────────────────────────────
//
// A headless session does no RX translation: `\r`, `\n` and `\r\n` must reach
// the receive buffer, `wait_for`/`wait_for_regex` and the raw log exactly as
// the device sent them — including a lone `\r` and a lone `\n`.

fn rx_line_endings(eol_out: &str, eol: &str, eol_re: &str) {
    let dev = device(&["--seed", "3", "--no-echo", "--eol-out", eol_out]);
    let facts = dev.facts();
    let mut s = Session::start(&dev.link, &[]);
    let logdir = tempfile::tempdir().unwrap();
    let log = logdir.path().join("raw.log");
    let resp = s.call(json!({"cmd": "log_start", "path": log.to_str().unwrap()}));
    assert_eq!(resp["ok"], true, "{resp}");

    // One line.
    let temp = facts["sensors"]["3"].as_f64().unwrap();
    let sensor = format!("sensor 3: temp={temp:.2} C{eol}{PROMPT}");
    s.send_ok("sensor get 3\r\n");
    let snapshot = s.wait_for(&sensor, 3.0);
    assert_eq!(snapshot, sensor, "wait_for's buffer, eol_out={eol_out}");
    assert_eq!(s.get_buffer(true), sensor, "get_buffer, eol_out={eol_out}");

    // Two lines, matched across the line ending with a regex.
    let fw = facts["fw_version"].as_str().unwrap();
    let build = facts["build"].as_str().unwrap();
    let version = format!("fw {fw} build {build}{eol}Zephyr version 3.7.0{eol}{PROMPT}");
    s.send_ok("version\r\n");
    let m = s.wait_for_regex(
        &format!(r"fw (\S+) build [0-9a-f]{{8}}{eol_re}Zephyr version \S+{eol_re}"),
        3.0,
    );
    assert_eq!(
        m,
        format!("fw {fw} build {build}{eol}Zephyr version 3.7.0{eol}")
    );
    s.wait_for(&version, 3.0);
    let buf = s.get_buffer(false);
    assert_eq!(buf, version, "eol_out={eol_out}");
    match eol_out {
        "cr" => assert!(!buf.contains('\n'), "a lone CR grew an LF: {buf:?}"),
        "lf" => assert!(!buf.contains('\r'), "a lone LF grew a CR: {buf:?}"),
        _ => {}
    }

    assert_eq!(s.call(json!({"cmd": "log_stop"}))["ok"], true);
    let logged = std::fs::read(&log).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&logged),
        format!("{sensor}{version}"),
        "raw log, eol_out={eol_out}"
    );
}

#[test]
fn rx_crlf_reaches_buffer_wait_for_and_log_unchanged() {
    rx_line_endings("crlf", "\r\n", r"\r\n");
}

#[test]
fn rx_lone_lf_reaches_buffer_wait_for_and_log_unchanged() {
    rx_line_endings("lf", "\n", r"\n");
}

#[test]
fn rx_lone_cr_reaches_buffer_wait_for_and_log_unchanged() {
    rx_line_endings("cr", "\r", r"\r");
}

/// A timestamped log stamps each received line. Run for each device line
/// ending; the expectation is the same for all three.
fn timestamped_log_stamps_each_line(eol_out: &str) {
    let dev = device(&["--seed", "3", "--no-echo", "--eol-out", eol_out]);
    let mut s = Session::start(&dev.link, &[]);
    let logdir = tempfile::tempdir().unwrap();
    let log = logdir.path().join("ts.log");
    let resp = s.call(json!({
        "cmd": "log_start", "path": log.to_str().unwrap(), "timestamped": true
    }));
    assert_eq!(resp["ok"], true, "{resp}");
    s.send_ok("version\r\n");
    s.wait_for(PROMPT, 3.0);
    assert_eq!(s.call(json!({"cmd": "log_stop"}))["ok"], true);
    let text = String::from_utf8_lossy(&std::fs::read(&log).unwrap()).to_string();
    for line in ["fw ", "Zephyr version 3.7.0"] {
        assert!(
            text.contains(&format!("] {line}")),
            "eol_out={eol_out}: {line:?} has no timestamp of its own in {text:?}"
        );
    }
}

#[test]
fn timestamped_log_stamps_crlf_lines() {
    timestamped_log_stamps_each_line("crlf");
}

#[test]
fn timestamped_log_stamps_lf_lines() {
    timestamped_log_stamps_each_line("lf");
}

#[test]
fn timestamped_log_stamps_lone_cr_lines() {
    timestamped_log_stamps_each_line("cr");
}

// ── Binary data ──────────────────────────────────────────────────────────────

/// Host → device: every byte value through `send_hex`, into the device's
/// binary `upload` command, which hashes exactly what it got.
#[test]
fn binary_every_byte_value_goes_out_through_send_hex_unaltered() {
    let dev = device(&["--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);

    // All 256 values ascending and descending, then the pairs a line
    // discipline would most like to "fix": CR LF, LF CR, CR NUL, XON/XOFF, ESC.
    let mut payload: Vec<u8> = (0..=255u8).collect();
    payload.extend((0..=255u8).rev());
    payload.extend_from_slice(b"\r\n\n\r\r\x00\x11\x13\x1b\x03\x7f");
    let n = payload.len();

    dev.rx_raw(true);
    s.send_ok(&format!("upload {n}\r\n"));
    s.wait_for(&format!("READY {n}\r\n"), 3.0);
    let resp = s.send_hex(&payload);
    assert_eq!(resp["ok"], true, "send_hex: {resp}");
    let digest = sha256_hex(&payload);
    s.wait_for(&format!("GOT {n} sha256 {digest}\r\n{PROMPT}"), 3.0);

    let uploads = dev.events_of("upload");
    assert_eq!(uploads.len(), 1, "{uploads:?}");
    assert_eq!(uploads[0]["sha256"], digest);
    assert_eq!(uploads[0]["data"], hex_lower(&payload));

    let mut expected = format!("upload {n}\r\n").into_bytes();
    expected.extend_from_slice(&payload);
    assert_eq!(dev.rx_raw(false), expected, "wire bytes");
    assert_eq!(s.hex_bytes("TX"), expected, "hex view TX");
}

/// `bothwire send` puts one byte on the wire for each `\xNN` (gh #409).
#[test]
fn cli_send_hex_escapes_go_out_as_single_bytes() {
    let dev = device(&["--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    dev.rx_raw(true);
    let high: String = (0x80..=0xFF).map(|b| format!(r"\x{b:02X}")).collect();
    let out = cli(&s, &["send", &format!("é{high}")]);
    assert!(out.status.success(), "bothwire send: {out:?}");
    let expected: Vec<u8> = [0xC3, 0xA9].into_iter().chain(0x80..=0xFF).collect();
    assert_eq!(wire_bytes(&dev, expected.len()), expected);
    assert_eq!(s.hex_bytes("TX"), expected);
    assert_eq!(s.session_info()["bytes_sent"], expected.len());
}

/// A `send_hex` with a token that isn't hex is rejected whole, with an error
/// naming the token, and nothing reaches the wire (gh #333): sending the
/// valid bytes around a typo would put a different frame on the bus.
#[test]
fn send_hex_with_a_bad_token_is_rejected_and_sends_nothing() {
    let dev = device(&["--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    dev.rx_raw(true);

    let resp = s.call(json!({"cmd": "send_hex", "data": "41 ZZ 42"}));
    assert_eq!(resp["ok"], false, "{resp}");
    let err = resp["error"].as_str().unwrap_or_default();
    assert!(
        err.contains("\"ZZ\"") && err.contains("position 2"),
        "{err}"
    );

    // A good send afterwards is the only thing on the wire.
    assert_eq!(s.send_hex(b"\x43")["ok"], true);
    assert_eq!(wire_bytes(&dev, 1), b"C");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(dev.rx_raw(false), b"C", "bytes of the rejected send leaked");
    assert_eq!(s.hex_bytes("TX"), b"C");
}

/// Device → host: `hexdump 4096` (which, for this seed, holds all 256 byte
/// values) must come back byte-exact through `hex_dump` and the raw log, and
/// its ASCII bytes intact through the text buffer.
#[test]
fn binary_every_byte_value_comes_in_byte_exact() {
    const SEED: u64 = 9;
    const N: usize = 4096;
    let dev = device(&["--seed", "9", "--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    let logdir = tempfile::tempdir().unwrap();
    let log = logdir.path().join("bin.log");
    assert_eq!(
        s.call(json!({"cmd": "log_start", "path": log.to_str().unwrap()}))["ok"],
        true
    );

    s.send_ok(&format!("hexdump {N}\r\n"));
    s.wait_for(&format!("\r\nEND\r\n{PROMPT}"), 5.0);

    let rx = s.hex_bytes("RX");
    let head = format!("BEGIN {N}\r\n");
    let start = find(&rx, head.as_bytes()).expect("BEGIN line") + head.len();
    let data = &rx[start..start + N];
    assert_eq!(&rx[start + N..], format!("\r\nEND\r\n{PROMPT}").as_bytes());

    let oracle = dev
        .events_of("cmd")
        .into_iter()
        .find(|e| e["cmd"] == format!("hexdump {N}"))
        .expect("hexdump in the oracle");
    assert_eq!(
        oracle["sha256"],
        sha256_hex(data),
        "hex_dump vs oracle hash"
    );
    assert_eq!(data, fake_hexdump_bytes(SEED, N).as_slice());
    let distinct: std::collections::BTreeSet<u8> = data.iter().copied().collect();
    assert_eq!(distinct.len(), 256, "the payload must exercise every value");

    // Counters agree with the device and with each other.
    assert_eq!(s.session_info()["bytes_received"], rx.len() as u64);
    assert_eq!(dev.state()["tx_bytes"], rx.len() as u64);

    // The raw log is the RX stream, byte for byte.
    assert_eq!(s.call(json!({"cmd": "log_stop"}))["ok"], true);
    assert_eq!(std::fs::read(&log).unwrap(), rx, "raw log");

    // `get_buffer` is text, so bytes >= 0x80 can't round-trip through it, but
    // no ASCII byte (NUL, CR, LF, XON, XOFF, ESC…) may be lost, added or moved.
    let buf = s.get_buffer(false);
    let from = buf.find(&head).expect("BEGIN in buffer") + head.len();
    let to = buf.rfind("\r\nEND\r\n").expect("END in buffer");
    let ascii_in: Vec<u8> = buf[from..to]
        .chars()
        .filter(|c| c.is_ascii())
        .map(|c| c as u8)
        .collect();
    let ascii_sent: Vec<u8> = data.iter().copied().filter(|b| b.is_ascii()).collect();
    assert_eq!(ascii_in, ascii_sent, "ASCII projection of get_buffer");
}

// ── Chunking ─────────────────────────────────────────────────────────────────
//
// The device splits every write into seeded random chunks with a pause in
// between, so one response spans many reads (and the echo of each typed byte
// is its own read). `wait_for`/`wait_for_regex` must still see whole matches,
// including a CR LF or a multi-byte UTF-8 character split across reads.

fn chunked(chunk: &str, delay_ms: &str) {
    let dev = device(&["--seed", "6", "--chunk", chunk, "--byte-delay-ms", delay_ms]);
    let facts = dev.facts();
    let mut s = Session::start(&dev.link, &[]);

    s.send_ok("sensor get 5\r\n");
    let temp = facts["sensors"]["5"].as_f64().unwrap();
    assert_eq!(
        s.wait_for_regex(r"sensor 5: temp=-?\d+\.\d{2} C\r\n", 5.0),
        format!("sensor 5: temp={temp:.2} C\r\n")
    );

    s.send_ok("token\r\n");
    let token = format!("token: {}\r\n", facts["token"].as_str().unwrap());
    assert_eq!(s.wait_for_regex(r"token: [0-9a-f]{16}\r\n", 5.0), token);

    // The prompt is still trickling in after the regex matched; let it land
    // before clearing, or its tail starts the next buffer.
    s.wait_for(&format!("{token}{PROMPT}"), 5.0);
    s.get_buffer(true);
    s.send_ok("device list\r\n");
    let devices = facts["devices"].as_array().unwrap();
    let mut listing = String::from("devices:\r\n");
    for d in devices {
        listing.push_str(&format!(
            "- {} ({})\r\n",
            d["name"].as_str().unwrap(),
            d["status"].as_str().unwrap()
        ));
    }
    listing.push_str(PROMPT);
    s.wait_for(&listing, 5.0);
    assert_eq!(s.get_buffer(true), format!("device list\r\n{listing}"));

    // Multi-byte UTF-8 split across reads.
    let text = "23.5°C ±0.1 µs → ok";
    s.send_ok(&format!("echo {text}\r\n"));
    s.wait_for(&format!("\r\n{text}\r\n{PROMPT}"), 5.0);

    // Nothing was lost or duplicated in the reassembly.
    assert!(eventually(Duration::from_secs(2), || {
        s.session_info()["bytes_received"] == dev.state()["tx_bytes"]
    }));
}

#[test]
fn chunked_one_byte_at_a_time_still_satisfies_wait_for() {
    chunked("1", "1");
}

#[test]
fn chunked_random_three_byte_writes_still_satisfy_wait_for() {
    chunked("3", "2");
}

// ── Large transfer ───────────────────────────────────────────────────────────

/// 1 MiB of binary payload (16 × `hexdump 65536`) through the session: every
/// round hashes right, the raw log is the exact wire stream, and the session's
/// byte counters agree with the device's.
#[test]
fn a_one_mebibyte_transfer_loses_nothing_and_the_counters_agree() {
    const SEED: u64 = 2;
    const N: usize = 65536;
    const ROUNDS: usize = 16;
    let dev = device(&["--seed", "2", "--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    let logdir = tempfile::tempdir().unwrap();
    let log = logdir.path().join("big.log");
    assert_eq!(
        s.call(json!({"cmd": "log_start", "path": log.to_str().unwrap()}))["ok"],
        true
    );

    let payload = fake_hexdump_bytes(SEED, N);
    let digest = sha256_hex(&payload);
    let mut expected: Vec<u8> = Vec::new();
    for round in 0..ROUNDS {
        // Keep the text buffer (and so each wait_for answer) one round long.
        s.get_buffer(true);
        s.send_ok(&format!("hexdump {N}\r\n"));
        s.wait_for(&format!("\r\nEND\r\n{PROMPT}"), 5.0);
        expected.extend_from_slice(format!("BEGIN {N}\r\n").as_bytes());
        expected.extend_from_slice(&payload);
        expected.extend_from_slice(format!("\r\nEND\r\n{PROMPT}").as_bytes());
        let hashes: Vec<Value> = dev
            .events_of("cmd")
            .into_iter()
            .filter_map(|e| e.get("sha256").cloned())
            .collect();
        assert_eq!(hashes.len(), round + 1);
        assert_eq!(hashes[round], digest, "round {round}");
    }

    assert_eq!(s.call(json!({"cmd": "log_stop"}))["ok"], true);
    let logged = std::fs::read(&log).unwrap();
    assert!(
        logged.len() >= ROUNDS * N,
        "only {} bytes logged",
        logged.len()
    );
    assert!(
        logged == expected,
        "the raw log differs from the wire stream"
    );

    let info = s.session_info();
    let state = dev.state();
    assert_eq!(info["bytes_received"], expected.len() as u64);
    assert_eq!(state["tx_bytes"], expected.len() as u64);
    assert_eq!(info["bytes_sent"], state["rx_bytes"]);
}

// ── Reconnect ────────────────────────────────────────────────────────────────

/// The port disappears (the pty is closed and the link removed) and comes back
/// as a fresh pty under the same link. `bothwire direct --reconnect` must notice
/// the drop, reopen the link, and keep the same session working.
#[test]
fn reconnect_after_unplug_and_replug_keeps_the_session_working() {
    let dev = device(&["--seed", "4", "--no-echo"]);
    let mut s = Session::start(&dev.link, &["--reconnect", "--reconnect-timeout", "10"]);

    s.send_ok("kernel version\r\n");
    s.wait_for(&format!("Zephyr version 3.7.0\r\n{PROMPT}"), 3.0);

    assert_eq!(dev.control("unplug")["ok"], true);
    assert!(
        s.wait_connected(false, Duration::from_secs(3)),
        "the session never noticed the unplug"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dev.control("replug")["ok"], true);
    assert!(
        s.wait_connected(true, Duration::from_secs(4)),
        "the session never came back after replug"
    );

    let token = dev.facts()["token"].as_str().unwrap().to_string();
    s.get_buffer(true);
    s.send_ok("token\r\n");
    s.wait_for(&format!("token: {token}\r\n{PROMPT}"), 3.0);

    // The device saw the second command on the new pty.
    let events = dev.events();
    let replug = event_index(&events, |e| e["event"] == "replug").expect("replug event");
    let token_line = event_index(&events, |e| e["event"] == "rx_line" && e["line"] == "token")
        .expect("token reached the device");
    assert!(token_line > replug);
    assert_eq!(s.session_info()["connected"], true);
}

/// The device comes back under another name, twice. The session follows it each
/// time by its USB identity, and `session_info` names the port it is on now
/// (gh #302).
#[test]
fn reconnect_follows_a_device_that_comes_back_under_another_name() {
    let dev = device(&["--seed", "5", "--no-echo"]);
    let names = [
        dev.link.clone(),
        format!("{}-2", dev.link),
        format!("{}-3", dev.link),
    ];
    let ports = names
        .iter()
        .map(|n| format!("{n}=2fe3:0004:00C0FFEE"))
        .collect::<Vec<_>>()
        .join(",");
    let mut s = Session::start_with_env(
        &dev.link,
        &["--reconnect", "--reconnect-timeout", "10"],
        &[
            ("BOTHWIRE_PORTS_ONLY", "1"),
            ("BOTHWIRE_EXTRA_PORTS", &ports),
        ],
    );
    let token = dev.facts()["token"].as_str().unwrap().to_string();

    for name in &names[1..] {
        assert_eq!(dev.control("unplug")["ok"], true);
        assert!(
            s.wait_connected(false, Duration::from_secs(3)),
            "the session never noticed the unplug"
        );
        assert_eq!(
            dev.request(json!({"cmd": "replug", "link": name}))["ok"],
            true
        );
        assert!(
            s.wait_connected(true, Duration::from_secs(5)),
            "the session never followed the device to {name}"
        );
        assert_eq!(s.session_info()["port"], name.as_str());

        s.get_buffer(true);
        s.send_ok("token\r\n");
        s.wait_for(&format!("token: {token}\r\n{PROMPT}"), 3.0);
    }
}

// ── Multi-port ───────────────────────────────────────────────────────────────

/// Three sessions on three devices at once, driven concurrently. Each sees only
/// its own device's answers, and each device only its own session's commands.
#[test]
fn three_concurrent_sessions_on_separate_devices_have_no_cross_talk() {
    let seeds = [21u64, 22, 23];
    let devs: Vec<FakeDevice> = seeds
        .iter()
        .map(|seed| device(&["--seed", &seed.to_string(), "--no-echo"]))
        .collect();
    let tokens: Vec<String> = devs
        .iter()
        .map(|d| d.facts()["token"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        tokens
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3,
        "seeds must give distinct tokens"
    );

    std::thread::scope(|scope| {
        for (i, dev) in devs.iter().enumerate() {
            let tokens = &tokens;
            scope.spawn(move || {
                let mut s = Session::start(&dev.link, &[]);
                // Each answer is waited for in a fresh buffer — a pattern that
                // repeats every round would otherwise match the previous
                // round's copy — and the buffers are kept for the checks below.
                let mut buf = String::new();
                for round in 0..5 {
                    let tag = format!("s{i}-r{round}");
                    let token = format!("token: {}\r\n{PROMPT}", tokens[i]);
                    for (cmd, answer) in [
                        (format!("echo {tag}\r\n"), format!("{tag}\r\n{PROMPT}")),
                        ("token\r\n".to_string(), token),
                        (
                            "hexdump 2048\r\n".to_string(),
                            format!("\r\nEND\r\n{PROMPT}"),
                        ),
                    ] {
                        buf.push_str(&s.get_buffer(true));
                        s.send_ok(&cmd);
                        s.wait_for(&answer, 3.0);
                    }
                }
                buf.push_str(&s.get_buffer(true));
                for (j, t) in tokens.iter().enumerate() {
                    assert_eq!(
                        buf.contains(t.as_str()),
                        i == j,
                        "session {i} buffer vs device {j}'s token"
                    );
                }
                for j in 0..3 {
                    assert_eq!(
                        buf.contains(&format!("s{j}-r")),
                        i == j,
                        "session {i} saw session {j}'s echo"
                    );
                }
                assert_eq!(s.session_info()["bytes_received"], dev.state()["tx_bytes"]);
            });
        }
    });

    for (i, dev) in devs.iter().enumerate() {
        let lines = rx_lines(dev);
        assert_eq!(lines.len(), 15, "device {i}: {lines:?}");
        for line in lines.iter().filter(|l| l.starts_with("echo ")) {
            assert!(
                line.starts_with(&format!("echo s{i}-")),
                "device {i} got {line:?}"
            );
        }
    }
}

// ── Nobody reading stderr (gh #363) ──────────────────────────────────────────

/// Every line a background session prints about its state goes to a stderr that
/// may be long gone. The port drops, fails to come back in time or comes back,
/// and the session must end or carry on by its own rules, not by a panic.
#[test]
fn a_port_drop_with_stderr_closed_does_not_kill_the_session() {
    let dev = device(&["--seed", "4", "--no-echo"]);
    let mut s =
        Session::start_with_closed_stderr(&dev.link, &["--reconnect", "--reconnect-timeout", "10"]);
    s.send_ok("token\r\n");
    s.wait_for("token: ", 3.0);

    assert_eq!(dev.control("unplug")["ok"], true);
    assert!(s.wait_connected(false, Duration::from_secs(3)));
    // Past the "Disconnected" line, which the main loop prints within 100 ms.
    assert_eq!(s.exit_status(Duration::from_millis(400)), None);
    assert_eq!(dev.control("replug")["ok"], true);
    assert!(s.wait_connected(true, Duration::from_secs(5)));
    assert_eq!(s.exit_status(Duration::from_millis(400)), None);
    assert!(
        s.get_buffer(false).contains("token: "),
        "what was captured before the drop is gone"
    );
}

#[test]
fn a_session_that_ends_with_stderr_closed_exits_cleanly() {
    for args in [&[][..], &["--reconnect", "--reconnect-timeout", "1"]] {
        let dev = device(&["--seed", "4"]);
        let mut s = Session::start_with_closed_stderr(&dev.link, args);
        assert_eq!(dev.control("unplug")["ok"], true);
        let status = s.exit_status(Duration::from_secs(8));
        assert!(
            status.is_some_and(|c| c.success()),
            "{args:?}: exited with {status:?}"
        );
    }
}

// ── bothwire receive ───────────────────────────────────────────────────────────

/// `--timeout` is the wait asked for. The CLI gave up on the session after
/// 10 s whatever it said (gh #363).
#[test]
fn receive_waits_past_ten_seconds_when_asked_to() {
    let dev = device(&["--seed", "4", "--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    let waiter = std::process::Command::new(env!("CARGO_BIN_EXE_bothwire"))
        .args(["receive", "--session", &s.id])
        .args(["--wait-for", "token: ", "--timeout", "30"])
        .env("BOTHWIRE_SOCKET_DIR", s.socket_dir())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run bothwire receive");
    std::thread::sleep(Duration::from_secs(11));
    s.send_ok("token\r\n");
    let out = waiter.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
}

/// `session_info` gives the rate in use, also after a change.
#[test]
fn session_info_reports_the_baud_in_use() {
    let dev = device(&["--seed", "4"]);
    let mut s = Session::start(&dev.link, &[]);
    assert_eq!(s.session_info()["baud"], 115200);
    let resp = s.call(json!({"cmd": "config_update", "baud_rate": 9600}));
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(s.session_info()["baud"], 9600);
}

// ── Software flow control ────────────────────────────────────────────────────

/// What a script or an agent sends is decoded too, marked as sent, and listed before
/// the answer. Sent a key at a time it is still one message (gh #390).
#[test]
fn what_a_client_sends_is_decoded_as_sent() {
    let dev = device(&["--seed", "9", "--no-echo"]);
    let mut s = Session::start(&dev.link, &[]);
    let on = s.call(json!({"cmd": "decoder_enable", "id": "at-commands"}));
    assert_eq!(on["ok"], true, "{on}");

    for key in "echo answer\r".chars() {
        s.send_ok(&key.to_string());
    }
    s.wait_for(&format!("answer\r\n{PROMPT}"), 3.0);

    let decoded = s.call(json!({"cmd": "decoder_messages"}));
    let got: Vec<(&str, &str)> = decoded["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["direction"].as_str().unwrap(),
                m["summary"].as_str().unwrap(),
            )
        })
        .filter(|(_, summary)| summary.ends_with("answer"))
        .collect();
    assert_eq!(got, [("tx", "echo answer"), ("rx", "answer")], "{decoded}");
}

/// With `--flow-control software`, an XOFF from the device must hold the
/// session's TX until XON, and then deliver what was sent in the meantime.
/// The XON/XOFF bytes themselves are flow control, not data.
#[test]
fn xoff_from_the_device_pauses_tx_and_xon_resumes_it() {
    let dev = device(&["--seed", "5", "--no-echo"]);
    let mut s = Session::start(&dev.link, &["--flow-control", "software"]);
    assert_eq!(
        s.call(json!({"cmd": "config_get"}))["config"]["flow_control_xon"],
        true
    );

    s.send_ok("echo before\r\n");
    s.wait_for(&format!("before\r\n{PROMPT}"), 3.0);

    assert_eq!(dev.control("xoff")["ok"], true);
    // Let the host tty see the XOFF before sending into it.
    std::thread::sleep(Duration::from_millis(100));

    // `send` may block until XON or return at once with the bytes queued; it
    // must not fail and must not lose them.
    let socket = s.socket_path.clone();
    let sender = std::thread::spawn(move || {
        let mut c = std::os::unix::net::UnixStream::connect(socket).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        use std::io::{BufRead, Write};
        writeln!(c, "{}", json!({"cmd": "send", "data": "echo held\r\n"})).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(c).read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    });

    std::thread::sleep(Duration::from_millis(400));
    let state = dev.state();
    assert_eq!(
        state["rx_while_xoff"], 0,
        "TX kept flowing after XOFF: {state}"
    );
    assert!(!rx_lines(&dev).contains(&"echo held".to_string()));

    assert_eq!(dev.control("xon")["ok"], true);
    let resp = sender.join().unwrap();
    assert_eq!(resp["ok"], true, "send while XOFF'd: {resp}");
    s.wait_for(&format!("held\r\n{PROMPT}"), 3.0);

    let events = dev.events();
    let xon = event_index(&events, |e| e["event"] == "xon").unwrap();
    let held = event_index(&events, |e| {
        e["event"] == "rx_line" && e["line"] == "echo held"
    })
    .expect("the held line reached the device");
    assert!(held > xon, "the held line arrived before XON");

    // XON/XOFF were consumed by flow control, not delivered as data.
    let rx = s.hex_bytes("RX");
    assert!(!rx.contains(&0x13) && !rx.contains(&0x11), "{rx:?}");
}

/// An XOFF that never lifts: the send must not wait forever, and must not
/// pretend it worked. It fails within the write timeout (5 s) with an error
/// that names flow control, and the session records no TX it didn't send.
#[test]
fn a_send_held_by_xoff_past_the_write_timeout_fails_loudly() {
    let dev = device(&["--seed", "5", "--no-echo"]);
    let mut s = Session::start(&dev.link, &["--flow-control", "software"]);
    assert_eq!(dev.control("xoff")["ok"], true);
    std::thread::sleep(Duration::from_millis(100));
    dev.rx_raw(true);

    let started = Instant::now();
    let resp = s.call(json!({"cmd": "send", "data": "echo never\r\n"}));
    let waited = started.elapsed();
    assert_eq!(resp["ok"], false, "{resp}");
    let err = resp["error"].as_str().unwrap_or_default();
    assert!(
        err.contains("XON"),
        "the error should name flow control: {err}"
    );
    assert!(err.contains("0 of 12 bytes sent"), "{err}");
    assert!(
        waited >= Duration::from_secs(4) && waited < Duration::from_secs(8),
        "waited {waited:?}"
    );

    assert_eq!(s.hex_bytes("TX"), b"", "TX recorded for bytes never sent");
    assert_eq!(s.session_info()["bytes_sent"], 0);
    assert_eq!(dev.control("xon")["ok"], true);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dev.rx_raw(false), b"", "a failed send leaked onto the wire");
}

/// XOFF/XON are consumed rather than delivered as data, and a send *after*
/// XON flows normally.
#[test]
fn xon_xoff_bytes_are_flow_control_not_data() {
    let dev = device(&["--seed", "5", "--no-echo"]);
    let mut s = Session::start(&dev.link, &["--flow-control", "software"]);
    assert_eq!(dev.control("xoff")["ok"], true);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(dev.control("xon")["ok"], true);
    std::thread::sleep(Duration::from_millis(50));
    s.send_ok("echo after\r\n");
    s.wait_for(&format!("after\r\n{PROMPT}"), 3.0);
    let rx = s.hex_bytes("RX");
    assert!(!rx.contains(&0x13) && !rx.contains(&0x11), "{rx:?}");
    assert_eq!(rx, format!("after\r\n{PROMPT}").as_bytes());
}

// ---------------------------------------------------------------------------
// The Python examples (gh #423)
// ---------------------------------------------------------------------------

/// `bothwire script run python/examples/<name>`: whether it passed, and its output.
fn run_example(s: &Session, name: &str) -> (bool, String) {
    let path = format!(
        "{}/../../python/examples/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let out = cli(s, &["script", "run", &path]);
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

/// A port that returns what it receives, like an adapter with TX wired to RX.
fn loopback() -> (portable_pty::PtyPair, String) {
    let pair = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize::default())
        .expect("open a pty");
    let mut from_port = pair.master.try_clone_reader().expect("pty reader");
    let mut to_port = pair.master.take_writer().expect("pty writer");
    std::thread::spawn(move || std::io::copy(&mut from_port, &mut to_port));
    let fd = pair.master.as_raw_fd().expect("pty fd");
    let mut name = [0; 64];
    // SAFETY: `fd` is open, and the call writes at most `name.len()` bytes.
    let result = unsafe { libc::ptsname_r(fd, name.as_mut_ptr(), name.len()) };
    assert_eq!(result, 0, "pty name");
    // SAFETY: the call above succeeded, so `name` ends in a zero.
    let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
    (pair, path.to_string_lossy().into_owned())
}

#[test]
fn python_examples_pass_on_the_port_they_ask_for() {
    let (_pty, port) = loopback();
    let s = Session::start(&port, &[]);
    for name in ["loopback_test.py", "protocol_stress.py", "self_test.py"] {
        let (passed, output) = run_example(&s, name);
        assert!(passed, "{name}: {output}");
    }

    let dev = device(&[]);
    let s = Session::start(&dev.link, &[]);
    let (passed, output) = run_example(&s, "zephyr_shell_test.py");
    assert!(passed, "zephyr_shell_test.py: {output}");
}

/// A batch goes by the exit code, so an example that only logs a failed check
/// would count as passed.
#[test]
fn a_python_example_exits_with_an_error_when_a_check_fails() {
    // A shell echoes too, but puts its prompt between the lines.
    let dev = device(&[]);
    let s = Session::start(&dev.link, &[]);
    let (passed, output) = run_example(&s, "loopback_test.py");
    assert!(!passed && output.contains("checks failed"), "{output}");
}
