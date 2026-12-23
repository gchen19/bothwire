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
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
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
    use std::io::Read;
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
