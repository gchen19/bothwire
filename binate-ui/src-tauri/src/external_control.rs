//! Driving a session another process owns (gh #220).
//!
//! [`discovery`](crate::discovery) looks, [`external_follow`](crate::external_follow)
//! listens, and this writes. Every function here is a deliberate act by the
//! user on a session the app does not own, so they share three properties:
//!
//! * **One command per connection.** No state is kept; there is nothing to
//!   leak if the far side vanishes between actions.
//! * **The far side's answer is returned verbatim.** "No serial connection",
//!   "Session is already closed" — those are the useful sentences, and
//!   rewording them here would only hide what happened.
//! * **They count as driving clients**, unlike a `ping` probe. That is the
//!   point: the owning process should show that someone reached in.

use crate::ipc::{self, LocalStream};
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;
use std::time::Duration;

/// Ceiling for a single request. Generous next to a `ping` probe because these
/// commands touch the device (a `send` waits on the port), but still bounded so
/// a wedged session can't hang the UI thread that called us.
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

/// The far side's reply to one command.
#[derive(Debug, Serialize, PartialEq)]
pub struct ControlResult {
    pub ok: bool,
    /// Present when `ok` is false — the owner's own wording, unedited.
    pub error: Option<String>,
}

/// Send one JSON command to `session_id`'s socket and return its reply.
///
/// Bounded with a worker thread + `recv_timeout` rather than
/// `set_read_timeout`, which is a no-op for named pipes on Windows.
pub fn send_command(
    session_id: &str,
    command: serde_json::Value,
    timeout: Duration,
) -> Result<ControlResult, String> {
    let socket_path = ipc::session_socket_path(session_id);
    let mut stream = LocalStream::connect(&socket_path).map_err(|e| {
        if ipc::error_means_not_running(e.kind()) {
            format!("Session {} is no longer listening", session_id)
        } else {
            format!("Connect {}: {}", socket_path, e)
        }
    })?;
    stream.set_read_timeout(Some(timeout)).ok();

    let mut line = command.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("Write {}: {}", socket_path, e))?;
    stream
        .flush()
        .map_err(|e| format!("Write {}: {}", socket_path, e))?;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut response = String::new();
        let parsed = match stream.into_split() {
            Ok((reader, _writer)) => BufReader::new(reader)
                .read_line(&mut response)
                .ok()
                .filter(|n| *n > 0)
                .and_then(|_| serde_json::from_str::<serde_json::Value>(response.trim()).ok()),
            Err(_) => None,
        };
        let _ = tx.send(parsed);
    });

    match rx.recv_timeout(timeout) {
        Ok(Some(value)) => Ok(ControlResult {
            ok: value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
            error: value
                .get("error")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        }),
        Ok(None) => Err(format!("Session {} sent an unreadable reply", session_id)),
        Err(_) => Err(format!(
            "Session {} did not answer within {:?} — it may be busy, paused, or wedged",
            session_id, timeout
        )),
    }
}

/// Write text to the session's port.
pub fn send_text(session_id: &str, data: &str) -> Result<ControlResult, String> {
    send_command(
        session_id,
        serde_json::json!({"cmd": "send", "data": data}),
        CONTROL_TIMEOUT,
    )
}

/// Write hex bytes (whitespace-separated, as `send_hex` expects).
pub fn send_hex(session_id: &str, data: &str) -> Result<ControlResult, String> {
    send_command(
        session_id,
        serde_json::json!({"cmd": "send_hex", "data": data}),
        CONTROL_TIMEOUT,
    )
}

/// Assert a break condition on the session's port.
pub fn send_break(session_id: &str) -> Result<ControlResult, String> {
    send_command(
        session_id,
        serde_json::json!({"cmd": "send_break"}),
        CONTROL_TIMEOUT,
    )
}

/// Read a session's recent activity (gh #221).
///
/// Unlike everything else in this module this is an *observation*: the far
/// side treats `activity_log` as a probe, so polling it doesn't register the
/// app as a client driving the session.
pub fn activity_log(session_id: &str, limit: usize) -> Result<serde_json::Value, String> {
    let socket_path = ipc::session_socket_path(session_id);
    let mut stream = LocalStream::connect(&socket_path).map_err(|e| {
        if ipc::error_means_not_running(e.kind()) {
            format!("Session {} is no longer listening", session_id)
        } else {
            format!("Connect {}: {}", socket_path, e)
        }
    })?;
    stream.set_read_timeout(Some(CONTROL_TIMEOUT)).ok();
    let mut line = serde_json::json!({"cmd": "activity_log", "limit": limit}).to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Write {}: {}", socket_path, e))?;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut response = String::new();
        let parsed = match stream.into_split() {
            Ok((reader, _writer)) => BufReader::new(reader)
                .read_line(&mut response)
                .ok()
                .filter(|n| *n > 0)
                .and_then(|_| serde_json::from_str::<serde_json::Value>(response.trim()).ok()),
            Err(_) => None,
        };
        let _ = tx.send(parsed);
    });
    rx.recv_timeout(CONTROL_TIMEOUT)
        .ok()
        .flatten()
        .ok_or_else(|| format!("Session {} did not return its activity log", session_id))
}

/// Ask the session to end itself (gh #220's `shutdown`).
///
/// This is the labelled, deliberate action — the app never closes an external
/// session as a side effect of anything else.
pub fn shutdown(session_id: &str) -> Result<ControlResult, String> {
    send_command(
        session_id,
        serde_json::json!({"cmd": "shutdown"}),
        CONTROL_TIMEOUT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn fixture_id(label: &str) -> String {
        format!(
            "test-ctrl-{}-{}-{}",
            label,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// Record each command received, reply with `response`.
    fn spawn_session(id: &str, response: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
        let socket = ipc::session_socket_path(id);
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = seen.clone();
        let listener = ipc::LocalListener::bind(&socket).expect("bind fixture socket");
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let Ok((reader, mut writer)) = stream.into_split() else {
                    continue;
                };
                let mut line = String::new();
                let _ = BufReader::new(reader).read_line(&mut line);
                seen_cb.lock().unwrap().push(line.trim().to_string());
                let _ = writer.write_all(response.as_bytes());
                let _ = writer.write_all(b"\n");
                let _ = writer.flush();
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        (socket, seen)
    }

    #[test]
    fn test_send_text_reaches_the_session() {
        let id = fixture_id("send");
        let (socket, seen) = spawn_session(&id, r#"{"ok":true}"#);

        let result = send_text(&id, "AT\r").expect("command sent");
        assert!(result.ok);
        assert_eq!(result.error, None);
        // The escape survives JSON encoding: the far side must receive a
        // carriage return, not a literal backslash-r.
        assert_eq!(seen.lock().unwrap()[0], r#"{"cmd":"send","data":"AT\r"}"#);

        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn test_break_and_shutdown_use_the_right_commands() {
        let id = fixture_id("cmds");
        let (socket, seen) = spawn_session(&id, r#"{"ok":true}"#);

        send_break(&id).unwrap();
        shutdown(&id).unwrap();

        let commands = seen.lock().unwrap().clone();
        assert!(
            commands[0].contains(r#""cmd":"send_break""#),
            "{commands:?}"
        );
        assert!(commands[1].contains(r#""cmd":"shutdown""#), "{commands:?}");

        let _ = std::fs::remove_file(&socket);
    }

    /// The owner's refusal is the useful sentence — don't reword it.
    #[test]
    fn test_failure_is_returned_verbatim() {
        let id = fixture_id("refuse");
        let (socket, _seen) = spawn_session(&id, r#"{"ok":false,"error":"No serial connection"}"#);

        let result = send_text(&id, "hi").expect("transport worked");
        assert!(!result.ok);
        assert_eq!(result.error.as_deref(), Some("No serial connection"));

        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn test_dead_session_is_an_actionable_error() {
        let err = send_text(&fixture_id("dead"), "hi").unwrap_err();
        assert!(err.contains("no longer listening"), "{err}");
    }

    /// A session that accepts but never answers must not hang the caller.
    #[test]
    fn test_silent_session_times_out() {
        let id = fixture_id("silent");
        let socket = ipc::session_socket_path(&id);
        let listener = ipc::LocalListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok(stream) = listener.accept() {
                held.push(stream);
            }
        });
        std::thread::sleep(Duration::from_millis(50));

        let started = std::time::Instant::now();
        let err = send_command(
            &id,
            serde_json::json!({"cmd": "send", "data": "x"}),
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert!(err.contains("did not answer"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2));

        let _ = std::fs::remove_file(&socket);
    }
}
