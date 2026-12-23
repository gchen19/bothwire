//! Finding sessions this process doesn't own (gh #186).
//!
//! A `bothwire direct` session started while the app was down — or deliberately
//! with `--standalone` (gh #218) — lives in another process with its own
//! registry. The app can't list it, but it *can* find it: every live session
//! serves `/tmp/bothwire-<uuid>.sock`, and asking that socket who it is costs one
//! round trip.
//!
//! Two rules this module exists to keep:
//!
//! * **Probe with `ping`, never `session_info`.** A probe is not a client. Any
//!   other command marks the connection as a driving client and lights the
//!   GUI's "driven from outside" indicator (gh #182) — on a poll, permanently.
//! * **Reap only what is confirmed dead.** A timeout means busy, paused, or
//!   wedged; only "nothing is listening" (ECONNREFUSED / NotFound) proves the
//!   socket file is a leftover, and only then is it safe to unlink.

use crate::ipc::{self, LocalStream};
use serde::Serialize;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;
use std::time::Duration;

/// How long a single probe may take before the session is called unresponsive.
/// Sessions answer `ping` off the pause gate, so a live one replies in
/// microseconds; this budget only bounds the pathological cases.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// A session found on a socket that this process does not own.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ExternalSession {
    pub id: String,
    pub socket: String,
    /// Serial port path, or empty if the owner reports no open port.
    pub port: String,
    pub baud: Option<u32>,
    pub connected: bool,
    /// `"direct"` for a headless `bothwire direct` session, `"gui"` for one owned
    /// by an app process (this one or another).
    pub host: String,
    /// Present for `host: "direct"` sessions, which report their own pid so a
    /// supervisor can adopt them (gh #172).
    pub pid: Option<u32>,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Clients driving that session right now (scripts, CLI, agents). Probes
    /// are not counted, so this is the *other* process's attachment count.
    pub clients: u64,
    /// True when the socket answered but the session is not usable — kept
    /// visible rather than hidden, because a wedged session is exactly what a
    /// user is looking for when they go hunting.
    pub unresponsive: bool,
    /// A script run owns the session right now (gh #220). Writing into it is
    /// still possible, but the UI should make the user mean it.
    pub run_active: bool,
}

/// Outcome of one discovery sweep.
#[derive(Debug, Default, Serialize)]
pub struct Discovery {
    pub sessions: Vec<ExternalSession>,
    /// Socket files removed because nothing was listening on them.
    pub reaped: Vec<String>,
}

enum ProbeOutcome {
    Alive(serde_json::Value),
    /// Answered nothing in time: busy, paused, or wedged — never reaped.
    Unresponsive,
    /// Nothing is listening: the socket file is a leftover.
    Dead,
}

/// Send `{"cmd":"ping"}` and read one response line, bounded by `timeout`.
///
/// The read runs on a worker thread and is awaited with `recv_timeout` because
/// `set_read_timeout` is a **no-op for named pipes on Windows** — the same
/// reason the MCP reads through a channel.
fn probe(socket_path: &str, timeout: Duration) -> ProbeOutcome {
    let mut stream = match LocalStream::connect(socket_path) {
        Ok(s) => s,
        Err(e) if ipc::error_means_not_running(e.kind()) => return ProbeOutcome::Dead,
        Err(_) => return ProbeOutcome::Unresponsive,
    };
    stream.set_read_timeout(Some(timeout)).ok();
    if stream.write_all(b"{\"cmd\":\"ping\"}\n").is_err() {
        return ProbeOutcome::Unresponsive;
    }

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = match stream.into_split() {
            Ok((reader, _writer)) => BufReader::new(reader)
                .read_line(&mut line)
                .ok()
                .filter(|n| *n > 0)
                .and_then(|_| serde_json::from_str::<serde_json::Value>(line.trim()).ok()),
            Err(_) => None,
        };
        let _ = tx.send(result);
    });

    match rx.recv_timeout(timeout) {
        Ok(Some(value)) => ProbeOutcome::Alive(value),
        // Answered garbage, or hung up mid-answer: it is listening, so never
        // reap it — just report it as not usable.
        Ok(None) | Err(_) => ProbeOutcome::Unresponsive,
    }
}

/// Delete a session socket file confirmed to have no listener.
///
/// Unix only: Windows named pipes vanish with their owning process, so there is
/// no leftover to clean up. Returns true if a file was removed.
fn reap(socket_path: &str) -> bool {
    #[cfg(windows)]
    {
        let _ = socket_path;
        false
    }
    #[cfg(not(windows))]
    {
        std::fs::remove_file(socket_path).is_ok()
    }
}

/// Probe `candidate_ids`, skipping any this process owns.
///
/// `candidate_ids` is a parameter rather than an `ipc::list_session_ids()` call
/// so tests can point it at fixture sockets instead of scattering
/// UUID-named files in `/tmp` that a *running* app would then discover.
pub fn discover_from(
    candidate_ids: impl IntoIterator<Item = String>,
    owned: &HashSet<String>,
    timeout: Duration,
) -> Discovery {
    let mut result = Discovery::default();
    for id in candidate_ids {
        if owned.contains(&id) {
            continue;
        }
        let socket = ipc::session_socket_path(&id);
        match probe(&socket, timeout) {
            ProbeOutcome::Alive(info) => {
                result.sessions.push(ExternalSession {
                    id,
                    socket,
                    port: info
                        .get("port")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    baud: info.get("baud").and_then(|v| v.as_u64()).map(|b| b as u32),
                    connected: info
                        .get("connected")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    host: info
                        .get("host")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string(),
                    pid: info.get("pid").and_then(|v| v.as_u64()).map(|p| p as u32),
                    bytes_sent: info.get("bytes_sent").and_then(|v| v.as_u64()).unwrap_or(0),
                    bytes_received: info
                        .get("bytes_received")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    clients: info.get("clients").and_then(|v| v.as_u64()).unwrap_or(0),
                    run_active: info
                        .get("run_active")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    unresponsive: false,
                });
            }
            ProbeOutcome::Unresponsive => {
                result.sessions.push(ExternalSession {
                    id,
                    socket,
                    port: String::new(),
                    baud: None,
                    connected: false,
                    host: "unknown".to_string(),
                    pid: None,
                    bytes_sent: 0,
                    bytes_received: 0,
                    clients: 0,
                    run_active: false,
                    unresponsive: true,
                });
            }
            ProbeOutcome::Dead => {
                if reap(&socket) {
                    result.reaped.push(socket);
                }
            }
        }
    }
    result
}

/// Sweep every session socket on the machine.
pub fn discover(owned: &HashSet<String>, timeout: Duration) -> Discovery {
    discover_from(ipc::list_session_ids(), owned, timeout)
}

/// The session a client means when it names none: the only one there is.
///
/// With several open this is an error that lists them, never a pick. A guess
/// sends to whichever device sorts first (gh #357). `how` tells the caller
/// how to name one, e.g. "pass --session <id>".
pub fn only_session(sessions: &[ExternalSession], how: &str) -> Result<String, String> {
    match sessions {
        [] => Err(format!("No active session; {how}")),
        [only] => Ok(only.id.clone()),
        several => Err(format!(
            "{} sessions are open; {}. Open: {}",
            several.len(),
            how,
            describe(several)
        )),
    }
}

/// `sessions` as a list of ids and ports, for a message.
pub fn describe(sessions: &[ExternalSession]) -> String {
    let list: Vec<String> = sessions
        .iter()
        .map(|s| match s.port.as_str() {
            "" => format!("{} (not answering)", s.id),
            port => format!("{} ({})", s.id, port),
        })
        .collect();
    list.join(", ")
}

/// True if `error` is the OS refusing an open because someone else holds the
/// port. Serial ports are exclusive (`serialport` sets `TIOCEXCL`; Windows
/// `COM` handles are exclusive by default), so this is the common failure when
/// two things want the same adapter.
pub fn looks_like_port_busy(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("busy")            // Linux/macOS: EBUSY
        || lower.contains("access is denied") // Windows: ERROR_ACCESS_DENIED
        || lower.contains("permission denied") && lower.contains("com")
}

/// Find a live session anywhere on the machine that reports holding `port`.
pub fn find_port_holder(
    port: &str,
    owned: &HashSet<String>,
    timeout: Duration,
) -> Option<ExternalSession> {
    find_port_holder_from(ipc::list_session_ids(), port, owned, timeout)
}

/// [`find_port_holder`] over an explicit candidate list.
///
/// Tests must use this. The machine-wide sweep *reaps* socket files it finds
/// dead, so a test that calls the real one deletes whatever stale fixtures
/// other tests are relying on — which is exactly how this broke
/// `ipc::tests::test_list_session_ids_still_lists_a_stale_socket_file` when the
/// two ran concurrently.
pub fn find_port_holder_from(
    candidate_ids: impl IntoIterator<Item = String>,
    port: &str,
    owned: &HashSet<String>,
    timeout: Duration,
) -> Option<ExternalSession> {
    discover_from(candidate_ids, owned, timeout)
        .sessions
        .into_iter()
        .find(|s| !s.port.is_empty() && s.port == port)
}

/// Turn a raw open failure into something a user can act on (gh #219).
///
/// `Device or resource busy` is technically accurate and practically useless:
/// it doesn't say *who*. When the port is busy this asks around — every live
/// session socket knows which port it holds — and names the holder, including
/// its pid, which is what you need to go stop it. When nothing Bothwire knows
/// about claims the port, saying so is itself the answer: the culprit is
/// another program.
pub fn explain_open_failure(port: &str, error: &str, owned: &HashSet<String>) -> String {
    explain_open_failure_from(ipc::list_session_ids(), port, error, owned)
}

/// [`explain_open_failure`] over an explicit candidate list — see
/// [`find_port_holder_from`] for why tests must not sweep the real `/tmp`.
pub fn explain_open_failure_from(
    candidate_ids: impl IntoIterator<Item = String>,
    port: &str,
    error: &str,
    owned: &HashSet<String>,
) -> String {
    if !looks_like_port_busy(error) {
        return error.to_string();
    }
    match find_port_holder_from(candidate_ids, port, owned, PROBE_TIMEOUT) {
        Some(holder) => {
            // The advice has to match the holder: a headless session isn't in
            // the app's registry, so telling the user to close it there would
            // send them somewhere it doesn't exist.
            let (who, fix) = match (holder.host.as_str(), holder.pid) {
                ("direct", pid) => (
                    match pid {
                        Some(pid) => format!("a headless session (pid {})", pid),
                        None => "a headless session".to_string(),
                    },
                    format!(
                        "Stop it (bothwire sessions close {}), or pick another port.",
                        holder.id
                    ),
                ),
                ("gui", _) => (
                    "another Bothwire window".to_string(),
                    format!(
                        "Close it there (bothwire sessions close {}), or pick another port.",
                        holder.id
                    ),
                ),
                _ => (
                    "another Bothwire session".to_string(),
                    "Close it, or pick another port.".to_string(),
                ),
            };
            format!("{} is already open by {} — session {}. {}", port, who, holder.id, fix)
        }
        None => format!(
            "{} is busy — another program on this machine has it open. No Bothwire session is holding it.",
            port
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_session_never_picks_between_several() {
        let session = |id: &str, port: &str| ExternalSession {
            id: id.into(),
            socket: String::new(),
            port: port.into(),
            baud: None,
            connected: true,
            host: "gui".into(),
            pid: None,
            bytes_sent: 0,
            bytes_received: 0,
            clients: 0,
            unresponsive: port.is_empty(),
            run_active: false,
        };
        let (a, b) = (session("sid-a", "/dev/ttyUSB0"), session("sid-b", ""));

        assert_eq!(
            only_session(std::slice::from_ref(&a), "x"),
            Ok("sid-a".into())
        );
        assert_eq!(
            only_session(&[], "pass session_id"),
            Err("No active session; pass session_id".into())
        );
        let err = only_session(&[a, b], "pass session_id").unwrap_err();
        assert_eq!(
            err,
            "2 sessions are open; pass session_id. \
             Open: sid-a (/dev/ttyUSB0), sid-b (not answering)"
        );
    }

    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    /// Fixture ids are deliberately **not** UUIDs: a `/tmp/bothwire-<uuid>.sock`
    /// would be picked up as a real session by any app or MCP running
    /// alongside the test.
    fn fixture_id(label: &str) -> String {
        format!(
            "test-disc-{}-{}-{}",
            label,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// Serve one canned response per connection.
    fn spawn_stub(id: &str, response: Option<&'static str>) -> String {
        let socket = ipc::session_socket_path(id);
        let listener = ipc::LocalListener::bind(&socket).expect("bind fixture socket");
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let Ok((reader, mut writer)) = stream.into_split() else {
                    continue;
                };
                let mut line = String::new();
                let _ = BufReader::new(reader).read_line(&mut line);
                if let Some(body) = response {
                    let _ = writer.write_all(body.as_bytes());
                    let _ = writer.write_all(b"\n");
                    let _ = writer.flush();
                }
                // `None` = accept and stay silent (a wedged session).
                if response.is_none() {
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        socket
    }

    fn owned(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn test_discovers_a_live_headless_session() {
        let id = fixture_id("live");
        let socket = spawn_stub(
            &id,
            Some(
                r#"{"ok":true,"connected":true,"port":"/dev/ttyUSB0","host":"direct","pid":4242,"bytes_sent":7,"bytes_received":9,"clients":1}"#,
            ),
        );

        let found = discover_from([id.clone()], &owned(&[]), PROBE_TIMEOUT);
        assert_eq!(found.sessions.len(), 1);
        let s = &found.sessions[0];
        assert_eq!(s.id, id);
        assert_eq!(s.port, "/dev/ttyUSB0");
        assert_eq!(s.host, "direct");
        assert_eq!(s.pid, Some(4242));
        assert!(s.connected);
        assert_eq!(s.bytes_received, 9);
        assert_eq!(s.clients, 1);
        assert!(!s.unresponsive);
        assert!(found.reaped.is_empty());

        let _ = std::fs::remove_file(&socket);
    }

    /// The app's own sessions already reach the UI through `list_sessions`
    /// (gh #178); discovering them again would double every row.
    #[test]
    fn test_skips_sessions_this_process_owns() {
        let id = fixture_id("owned");
        let socket = spawn_stub(&id, Some(r#"{"ok":true,"connected":true,"host":"gui"}"#));

        let found = discover_from([id.clone()], &owned(&[&id]), PROBE_TIMEOUT);
        assert!(found.sessions.is_empty());

        let _ = std::fs::remove_file(&socket);
    }

    /// A socket file with no listener is a leftover from a crashed process:
    /// reap it so the sidebar doesn't grow a phantom row.
    #[test]
    fn test_reaps_a_stale_socket_file() {
        let id = fixture_id("stale");
        let socket = ipc::session_socket_path(&id);
        // Bind and drop: the file stays, the listener doesn't.
        {
            let _listener = ipc::LocalListener::bind(&socket).expect("bind");
        }

        let found = discover_from([id], &owned(&[]), PROBE_TIMEOUT);
        assert!(found.sessions.is_empty(), "a dead socket is not a session");
        #[cfg(not(windows))]
        {
            assert_eq!(found.reaped, vec![socket.clone()]);
            assert!(!std::path::Path::new(&socket).exists());
        }
        let _ = std::fs::remove_file(&socket);
    }

    /// Busy, paused and wedged all look the same from outside — and none of
    /// them mean "gone". Report the session, never reap it.
    #[test]
    fn test_unresponsive_session_is_reported_not_reaped() {
        let id = fixture_id("wedged");
        let socket = spawn_stub(&id, None);

        let started = std::time::Instant::now();
        let found = discover_from([id.clone()], &owned(&[]), Duration::from_millis(200));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "probe must be bounded"
        );
        assert_eq!(found.sessions.len(), 1);
        assert!(found.sessions[0].unresponsive);
        assert!(found.reaped.is_empty());
        assert!(std::path::Path::new(&socket).exists());

        let _ = std::fs::remove_file(&socket);
    }

    /// One bad socket must not abort the sweep.
    #[test]
    fn test_sweep_continues_past_a_dead_socket() {
        let dead = fixture_id("mixed-dead");
        let dead_socket = ipc::session_socket_path(&dead);
        {
            let _listener = ipc::LocalListener::bind(&dead_socket).expect("bind");
        }
        let live = fixture_id("mixed-live");
        let live_socket = spawn_stub(
            &live,
            Some(r#"{"ok":true,"connected":true,"port":"/dev/ttyS1","host":"direct","pid":9}"#),
        );

        let found = discover_from([dead.clone(), live.clone()], &owned(&[]), PROBE_TIMEOUT);
        assert_eq!(found.sessions.len(), 1);
        assert_eq!(found.sessions[0].id, live);

        let _ = std::fs::remove_file(&dead_socket);
        let _ = std::fs::remove_file(&live_socket);
    }

    // ── Naming the holder of a busy port (gh #219) ───────────────────────

    #[test]
    fn test_recognises_a_busy_port_error() {
        assert!(looks_like_port_busy("Device or resource busy"));
        assert!(looks_like_port_busy("Access is denied."));
        assert!(!looks_like_port_busy("No such file or directory"));
        assert!(!looks_like_port_busy("Invalid baud rate"));
    }

    /// The point of the issue: say *who*, with a pid to go stop.
    #[test]
    fn test_explains_a_busy_port_by_naming_the_holder() {
        let id = fixture_id("holder");
        let socket = spawn_stub(
            &id,
            Some(
                r#"{"ok":true,"connected":true,"port":"/dev/ttyUSB9","host":"direct","pid":4242}"#,
            ),
        );

        // `discover` sweeps real sockets, so drive the lookup the same way the
        // app does but against our fixture id.
        let holder =
            find_port_holder_from([id.clone()], "/dev/ttyUSB9", &owned(&[]), PROBE_TIMEOUT)
                .expect("holder found");
        assert_eq!(holder.pid, Some(4242));
        assert_eq!(holder.host, "direct");

        // …and the message names it, with something to act on.
        let msg = explain_open_failure_from(
            [id.clone()],
            "/dev/ttyUSB9",
            "Device or resource busy",
            &owned(&[]),
        );
        assert!(msg.contains("pid 4242"), "{msg}");
        assert!(
            msg.contains(&format!("bothwire sessions close {id}")),
            "{msg}"
        );

        let _ = std::fs::remove_file(&socket);
    }

    /// A non-busy failure is passed through untouched — inventing a holder for
    /// "no such device" would be worse than the raw errno.
    #[test]
    fn test_non_busy_errors_are_left_alone() {
        let msg =
            explain_open_failure_from([], "/dev/ttyNOPE", "No such file or directory", &owned(&[]));
        assert_eq!(msg, "No such file or directory");
    }

    /// Busy, but nothing Bothwire knows about holds it: saying so *is* the
    /// answer — it means the culprit is another program.
    #[test]
    fn test_busy_with_no_bothwire_holder_says_so() {
        // An empty candidate list, not the real sweep: `discover` reaps dead
        // socket files, and other tests keep deliberately-stale ones around.
        let msg =
            explain_open_failure_from([], "/dev/ttyUSB404", "Device or resource busy", &owned(&[]));
        assert!(msg.contains("another program"), "{msg}");
        assert!(msg.contains("/dev/ttyUSB404"), "{msg}");
    }

    /// Probing must not register as a driving client — the whole reason the
    /// `ping` command exists (gh #186 vs the gh #182 indicator).
    #[test]
    fn test_probe_sends_ping_and_nothing_else() {
        let id = fixture_id("cmd");
        let socket = ipc::session_socket_path(&id);
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = seen.clone();
        let listener = ipc::LocalListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let Ok((reader, mut writer)) = stream.into_split() else {
                    continue;
                };
                let mut line = String::new();
                let _ = BufReader::new(reader).read_line(&mut line);
                seen_cb.lock().unwrap().push(line.trim().to_string());
                let _ = writer.write_all(b"{\"ok\":true,\"host\":\"direct\",\"pid\":1}\n");
                let _ = writer.flush();
            }
        });
        std::thread::sleep(Duration::from_millis(50));

        discover_from([id], &owned(&[]), PROBE_TIMEOUT);
        let commands = seen.lock().unwrap().clone();
        assert_eq!(commands, vec![r#"{"cmd":"ping"}"#.to_string()]);

        let _ = std::fs::remove_file(&socket);
    }
}
