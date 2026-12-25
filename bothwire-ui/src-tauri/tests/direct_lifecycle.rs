//! Process lifecycle of a real headless `bothwire direct` session (gh #172,
//! #177) — the part no unit test can reach, because it needs the actual
//! binary, an actual open port, and actual signals.
//!
//! * **Shutdown.** `ctrlc` only traps SIGTERM/SIGHUP with its `termination`
//!   feature enabled — without it, a plain `kill` or a service manager stopping
//!   the session kills the process outright, leaving a stale socket file behind
//!   for the next client to hang on. Nothing asserted that: the MCP's registry
//!   tests kill a `/bin/sh` stand-in, which proves `kill_adopted_pid` works,
//!   not that the real binary shuts down cleanly.
//! * **Announcement.** A supervisor normally reads the `Session:` line and then
//!   stops reading, closing the pipe.
//!
//! Linux-only: the session needs a real openable port, and `serialport` can't
//! open macOS PTYs (Windows has no `openpty` at all).
#![cfg(target_os = "linux")]

use std::ffi::CStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the child gets to exit after the signal. `bothwire direct` polls its
/// stop flag every 100 ms, so this is ~50× the expected latency.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Create a PTY pair and return `(master, slave_path)`. Mirrors the helper in
/// `serial.rs`'s tests. The master must stay alive for the whole test — the
/// session reads "disconnected" the moment it closes.
fn create_pty_pair() -> (std::fs::File, String) {
    unsafe {
        let mut master: libc::c_int = 0;
        let mut slave: libc::c_int = 0;
        let mut name_buf = [0u8; 256];
        let ret = libc::openpty(
            &mut master,
            &mut slave,
            name_buf.as_mut_ptr() as *mut libc::c_char,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert_eq!(ret, 0, "openpty failed");
        let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
            .to_str()
            .unwrap()
            .to_string();
        libc::close(slave);
        // Not inherited: a child with a copy would never see the device go.
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        (std::fs::File::from_raw_fd(master), slave_name)
    }
}

/// Start `bothwire direct <pty> --background` and return the child plus the
/// session id it reports on stdout.
fn spawn_direct(port: &str) -> (Child, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bothwire"))
        .args(["direct", port, "--baud", "115200", "--background"])
        // Set, so that it does not look for old settings in the real home (gh #368).
        .env("BOTHWIRE_MCP_REGISTRY", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // Kept, not silenced: a failed shutdown assertion is unreadable
        // without whatever the child complained about.
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bothwire direct");

    let stdout = child.stdout.take().expect("stdout");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(id) = line.strip_prefix("Session:") {
                let _ = tx.send(id.trim().to_string());
                return;
            }
        }
    });
    let session_id = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("bothwire direct must report a session id");
    (child, session_id)
}

/// Whatever the exited child wrote to stderr, for failure messages.
fn drain_stderr(child: &mut Child) -> String {
    let mut text = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut text);
    }
    text.trim().to_string()
}

fn wait_until(deadline: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    cond()
}

/// Send `signal`, then assert the process exits cleanly *and* unlinks its
/// socket — the two halves of "shut down cleanly".
fn assert_clean_shutdown_on(signal: libc::c_int, signal_name: &str) {
    let (_master, port) = create_pty_pair();
    let (mut child, session_id) = spawn_direct(&port);
    let socket = app_lib::ipc::session_socket_path(&session_id);

    assert!(
        wait_until(Duration::from_secs(10), || std::path::Path::new(&socket)
            .exists()),
        "session socket {} never appeared",
        socket
    );

    // SAFETY: plain syscall against a child we own; no memory is touched.
    let rc = unsafe { libc::kill(child.id() as libc::pid_t, signal) };
    assert_eq!(rc, 0, "kill({}) failed", signal_name);

    let mut status = None;
    let exited = wait_until(SHUTDOWN_TIMEOUT, || match child.try_wait() {
        Ok(Some(s)) => {
            status = Some(s);
            true
        }
        _ => false,
    });
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
        panic!(
            "bothwire direct ignored {} — it must trap it and shut down (ctrlc's \
             `termination` feature, gh #172)",
            signal_name
        );
    }

    let status = status.unwrap();
    assert!(
        status.success(),
        "{} shutdown must be clean, got {:?}; child stderr: {}",
        signal_name,
        status,
        drain_stderr(&mut child)
    );

    assert!(
        wait_until(Duration::from_secs(2), || !std::path::Path::new(&socket)
            .exists()),
        "socket {} survived a {} shutdown — the next client would hang on a \
         stale address",
        socket,
        signal_name
    );
}

/// A supervisor that takes the child's stdout and then stops reading it (the
/// MCP's `read_session_id` drops its handle after the `Session:` line;
/// `bothwire direct … | head -1` closes the pipe outright) must not kill the
/// session: `println!` panics on EPIPE, and the process died moments after
/// announcing itself. Announcements are best-effort; the socket is the
/// interface.
#[test]
fn direct_session_survives_a_supervisor_that_stops_reading_stdout() {
    let (_master, port) = create_pty_pair();
    let before: Vec<String> = app_lib::ipc::list_session_ids();

    let mut child = Command::new(env!("CARGO_BIN_EXE_bothwire"))
        .args(["direct", &port, "--baud", "115200", "--background"])
        // Set, so that it does not look for old settings in the real home (gh #368).
        .env("BOTHWIRE_MCP_REGISTRY", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bothwire direct");
    // Close the read end before the child has written a byte — the worst case
    // of "supervisor stopped reading", and deterministic.
    drop(child.stdout.take());

    // It must reach its serving state…
    assert!(
        wait_until(Duration::from_secs(10), || {
            app_lib::ipc::list_session_ids()
                .iter()
                .any(|id| !before.contains(id))
        }),
        "no session socket appeared"
    );
    // …and stay there. The announcement happens *after* the socket is bound,
    // so a one-second liveness window is what catches a session that binds and
    // then dies on its own stdout.
    let watch_until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < watch_until {
        if !matches!(child.try_wait(), Ok(None)) {
            panic!(
                "bothwire direct died after its stdout pipe closed; stderr: {}",
                drain_stderr(&mut child)
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    let _ = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    let _ = child.wait();
}

#[test]
fn direct_session_shuts_down_cleanly_on_sigterm() {
    assert_clean_shutdown_on(libc::SIGTERM, "SIGTERM");
}

/// SIGHUP arrives when the launching terminal goes away; the same handler
/// covers it, and a regression there strands sockets just as SIGTERM would.
#[test]
fn direct_session_shuts_down_cleanly_on_sighup() {
    assert_clean_shutdown_on(libc::SIGHUP, "SIGHUP");
}

/// SIGINT is the interactive path (Ctrl+C) and the one the MCP sends first
/// when stopping an adopted session — same contract.
#[test]
fn direct_session_shuts_down_cleanly_on_sigint() {
    assert_clean_shutdown_on(libc::SIGINT, "SIGINT");
}

/// gh #410: `sessions close` stops the session without the app. The port must be
/// free when it returns, so that the next `direct` can have it.
#[test]
fn sessions_close_returns_once_the_port_is_free() {
    let sockets = tempfile::tempdir_in("/tmp").unwrap();
    let bothwire = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_bothwire"));
        cmd.args(args)
            .env("BOTHWIRE_SOCKET_DIR", sockets.path())
            .env("BOTHWIRE_MCP_REGISTRY", "/dev/null");
        cmd
    };
    let (_master, port) = create_pty_pair();
    // The second round opens the same port again at once, and closes it by id.
    for by_id in [false, true] {
        let mut child = bothwire(&["direct", &port, "--background"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn bothwire direct");
        let mut listed = serde_json::Value::Null;
        let up = wait_until(Duration::from_secs(20), || {
            let out = bothwire(&["sessions", "list", "--json"]).output().unwrap();
            listed = serde_json::from_slice(&out.stdout).unwrap_or_default();
            listed["sessions"][0]["connected"] == true
        });
        let id = listed["sessions"][0]["id"].as_str().unwrap_or_default();
        let closed = up.then(|| {
            let target = if by_id { id } else { &port };
            let out = bothwire(&["sessions", "close", target]).output().unwrap();
            // At once: the process may still be on its way out. `serialport` holds
            // a lock on the port for as long as it has it open.
            let port = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOCTTY)
                .open(&port)
                .expect("open the port");
            let lock = libc::LOCK_EX | libc::LOCK_NB;
            (out, unsafe { libc::flock(port.as_raw_fd(), lock) } == 0)
        });
        let mut status = None;
        let exited = wait_until(SHUTDOWN_TIMEOUT, || {
            status = child.try_wait().unwrap();
            status.is_some()
        });
        if !exited {
            let _ = child.kill();
            let _ = child.wait();
        }
        let err = drain_stderr(&mut child);
        let (closed, free) = closed.unwrap_or_else(|| panic!("never listed: {listed}; {err}"));
        assert!(closed.status.success(), "{closed:?}; child stderr: {err}");
        assert!(free, "returned while the session still had the port");
        assert!(status.is_some_and(|s| s.success()), "{status:?}: {err}");
        assert_eq!(listed["sessions"][0]["port"], port.as_str());
    }
}

/// gh #408: typing in `bothwire direct` is a send, so an older `OK` doesn't end a
/// wait after it. What the terminal answers by itself is not.
#[test]
fn typing_in_a_foreground_session_is_a_send() {
    let sockets = tempfile::tempdir_in("/tmp").unwrap();
    let bothwire = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_bothwire"));
        cmd.args(args)
            .env("BOTHWIRE_SOCKET_DIR", sockets.path())
            .env("BOTHWIRE_MCP_REGISTRY", "/dev/null");
        cmd
    };
    let (mut device, port) = create_pty_pair();
    let mut direct = bothwire(&["direct", &port]);
    direct
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // No controlling terminal: raw mode is not for the one that runs the tests.
    unsafe {
        direct.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let mut child = direct.spawn().expect("spawn bothwire direct");
    let mut keyboard = child.stdin.take().unwrap();
    let finds_ok = |timeout: &str| {
        let out = bothwire(&["receive", "--wait-for", "OK", "--timeout", timeout]).output();
        out.unwrap().status.success()
    };

    let up = wait_until(Duration::from_secs(20), || {
        let out = bothwire(&["sessions", "list"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&port)
    });
    device.write_all(b"OK\r\n# \x1b[6n").unwrap();
    let before = up && finds_ok("5");

    // Whatever is typed has been counted once the device has it.
    let mut type_in = |text: &[u8]| {
        keyboard.write_all(text).unwrap();
        let mut got = vec![0; text.len()];
        device.read_exact(&mut got).unwrap();
        assert_eq!(got, text);
    };
    let results = up.then(|| {
        type_in(b"\x1b[24;3R");
        let after_answer = finds_ok("0.2");
        type_in(b"AT\r");
        (after_answer, finds_ok("0.2"))
    });
    let _ = child.kill();
    let _ = child.wait();
    assert!(before, "never saw the first OK (listed: {up})");
    assert_eq!(results, Some((true, false)));
}

/// gh #430: Ctrl+] leaves the session, Ctrl+C belongs to the device, and
/// `--reconnect` works at the keyboard too.
#[test]
fn a_foreground_session_reconnects_and_ends_with_the_exit_key() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (link, messages) = (dir.path().join("dev"), dir.path().join("stderr"));
    let plug_in = || {
        let (device, port) = create_pty_pair();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(port, &link).unwrap();
        device
    };
    let said = |text: &str| {
        wait_until(Duration::from_secs(20), || {
            std::fs::read_to_string(&messages).is_ok_and(|m| m.contains(text))
        })
    };
    let line_mode = |tty: &std::fs::File| unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(tty.as_raw_fd(), &mut t), 0);
        t.c_lflag & libc::ICANON != 0
    };

    let mut device = plug_in();
    let (mut keyboard, tty) = create_pty_pair();
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(tty)
        .unwrap();
    let mut direct = Command::new(env!("CARGO_BIN_EXE_bothwire"));
    direct
        .arg("direct")
        .arg(&link)
        .arg("--reconnect")
        .env("BOTHWIRE_SOCKET_DIR", dir.path())
        .env("BOTHWIRE_MCP_REGISTRY", "/dev/null")
        .stdin(tty.try_clone().unwrap())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&messages).unwrap());
    unsafe {
        direct.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let mut child = KillOnDrop(direct.spawn().expect("spawn bothwire direct"));
    assert!(said("Ctrl+]"), "the message must name the exit key");
    assert!(
        wait_until(SHUTDOWN_TIMEOUT, || !line_mode(&tty)),
        "raw mode"
    );

    let mut got = [0u8; 1];
    keyboard.write_all(b"\x03").unwrap();
    device.read_exact(&mut got).unwrap();
    assert_eq!(got, *b"\x03", "Ctrl+C is for the device");

    drop(device);
    assert!(said("Attempting reconnect"));
    keyboard.write_all(b"lost").unwrap();
    let mut device = plug_in();
    assert!(said("Reconnected."));
    keyboard.write_all(b"x").unwrap();
    device.read_exact(&mut got).unwrap();
    assert_eq!(got, *b"x", "typed while the device was away: dropped");

    keyboard.write_all(b"\x1d").unwrap();
    let mut status = None;
    assert!(
        wait_until(SHUTDOWN_TIMEOUT, || {
            status = child.0.try_wait().unwrap();
            status.is_some()
        }),
        "Ctrl+] must end the session"
    );
    assert!(status.unwrap().success());
    assert!(line_mode(&tty), "the terminal must be as it was");
}

/// gh #433: without the app, what a script logs is on the terminal and not among the
/// device's data, and a breakpoint is an error instead of an endless wait.
#[test]
fn scripts_log_to_the_terminal_and_cannot_stop_at_a_breakpoint() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (data, messages) = (dir.path().join("stdout"), dir.path().join("stderr"));
    let read = |file: &std::path::Path| std::fs::read_to_string(file).unwrap_or_default();
    let (mut device, port) = create_pty_pair();
    let mut direct = Command::new(env!("CARGO_BIN_EXE_bothwire"));
    direct
        .args(["direct", &port])
        .env("BOTHWIRE_SOCKET_DIR", dir.path())
        .env("BOTHWIRE_MCP_REGISTRY", "/dev/null")
        // Kept open: the session has no need of a keyboard.
        .stdin(Stdio::piped())
        .stdout(std::fs::File::create(&data).unwrap())
        .stderr(std::fs::File::create(&messages).unwrap());
    // No controlling terminal: raw mode is not for the one that runs the tests.
    unsafe {
        direct.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let _child = KillOnDrop(direct.spawn().expect("spawn bothwire direct"));
    let socket = || {
        std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "sock"))
    };
    assert!(
        wait_until(Duration::from_secs(20), || read(&messages)
            .contains("Connected to")),
        "{}",
        read(&messages)
    );
    device.write_all(b"login: ").unwrap();
    assert!(wait_until(Duration::from_secs(5), || read(&data) == "login: "));

    let session = std::os::unix::net::UnixStream::connect(socket().expect("a socket")).unwrap();
    session
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut answers = BufReader::new(&session);
    let mut ask = |command: &str| {
        writeln!(&session, "{command}").unwrap();
        let mut answer = String::new();
        answers.read_line(&mut answer).expect("an answer");
        answer
    };
    for text in ["one", "two"] {
        let log = format!(r#"{{"cmd": "log", "message": "{text}", "level": "pass"}}"#);
        assert!(ask(&log).contains(r#""ok":true"#));
    }
    let stopped = ask(r#"{"cmd": "breakpoint", "message": "Ready?"}"#);
    assert!(stopped.contains("need the Bothwire app"), "{stopped}");

    let said = read(&messages);
    assert!(
        said.contains("\r\n[script:pass] one\r\n[script:pass] two\r\n"),
        "{said:?}"
    );
    assert_eq!(read(&data), "login: ");
}

/// gh #456: the session ended with its process, and what a slow client had yet to
/// read was lost.
#[test]
fn a_client_that_is_behind_gets_the_rest_when_the_session_ends() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let (mut device, port) = create_pty_pair();
    let mut direct = Command::new(env!("CARGO_BIN_EXE_bothwire"));
    direct
        .args(["direct", &port, "--background"])
        .env("BOTHWIRE_SOCKET_DIR", dir.path())
        .env("BOTHWIRE_MCP_REGISTRY", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut direct = KillOnDrop(direct.spawn().expect("spawn bothwire direct"));
    let connect = || {
        let entries = std::fs::read_dir(dir.path()).unwrap().flatten();
        let mut sockets = entries.map(|e| e.path());
        let socket = sockets.find(|p| p.extension().is_some_and(|e| e == "sock"))?;
        std::os::unix::net::UnixStream::connect(socket).ok()
    };
    assert!(wait_until(Duration::from_secs(20), || connect().is_some()));
    let ask = |stream: &mut BufReader<std::os::unix::net::UnixStream>, command: &str| {
        writeln!(stream.get_mut(), "{command}").unwrap();
        let mut answer = String::new();
        stream.read_line(&mut answer).expect("an answer");
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()
    };
    let mut behind = BufReader::new(connect().unwrap());
    let mut other = BufReader::new(connect().unwrap());
    let subscribe = r#"{"cmd": "subscribe", "channels": ["rx"]}"#;
    assert_eq!(ask(&mut behind, subscribe)["ok"], true);

    // As events several times this, and far more than fits in the socket.
    let sent = [b'x'; 1024 * 1024];
    device.write_all(&sent).unwrap();
    assert!(wait_until(Duration::from_secs(20), || {
        ask(&mut other, r#"{"cmd": "session_info"}"#)["bytes_received"] == sent.len()
    }));
    assert_eq!(ask(&mut other, r#"{"cmd": "shutdown"}"#)["ok"], true);
    // Without the fix, the process is gone by then.
    std::thread::sleep(Duration::from_millis(1000));

    let mut received = 0;
    for line in behind.lines().map_while(Result::ok) {
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["event"], "rx", "{line}");
        received += event["data"]["length"].as_u64().unwrap();
    }
    assert_eq!(received, sent.len() as u64);
    assert!(wait_until(SHUTDOWN_TIMEOUT, || {
        direct.0.try_wait().unwrap().is_some()
    }));
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
