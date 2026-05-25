//! App-level Unix domain socket server for CLI control.
//!
//! Listens on `/tmp/binate-app.sock`, accepts multiple concurrent clients,
//! reads newline-delimited JSON commands, and dispatches them to manage
//! sessions, ports, and profiles. Per-session data I/O uses the existing
//! `ScriptServer` sockets at `/tmp/binate-{UUID}.sock`.
//!
//! Port of Swift `AppControlServer.swift`. Both read-only commands and
//! write commands (create/close/select_session, connect/delete_profile)
//! are implemented — writes mutate the live `AppState` and emit the same
//! Tauri events (`sessions-changed`) the GUI listens for, so an agent
//! driving the CLI produces observable UI updates.

use crate::decoders::json_plugin::JSONDecoderDefinition;
use crate::decoders::protocol_dictionary::ProtocolDictionaryDefinition;
use crate::profiles::{ConnectionProfile, ProfileStore};
use crate::serial::{available_ports, PortInfo};
use crate::session::SessionEntry;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Callback the server invokes to open a new serial session. Returns the
/// new session id. Injected by `lib.rs` at server construction time so the
/// creation logic (which needs `AppHandle` for event emission and access
/// to plugin/dictionary state) can live there — this module stays
/// `AppHandle`-free and independently testable.
pub type CreateSerialFn = Arc<dyn Fn(CreateSerialParams) -> Result<String, String> + Send + Sync>;

/// Same idea for shell/PTY sessions.
pub type CreateShellFn = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

/// Parameters for creating a serial session via `CreateSerialFn`.
#[derive(Debug, Clone)]
pub struct CreateSerialParams {
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: String,
    pub flow_control: String,
}

impl Default for CreateSerialParams {
    fn default() -> Self {
        Self {
            port: String::new(),
            baud: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".to_string(),
            flow_control: "none".to_string(),
        }
    }
}

/// Default socket path for the app control server.
pub const DEFAULT_APP_SOCKET_PATH: &str = "/tmp/binate-app.sock";

/// Dependencies the app control server needs to access — Arc clones of
/// shared `AppState` fields plus injected creation callbacks for sessions
/// that need `AppHandle` plumbing to wire up event emission / plugin
/// application. This module stays independent of Tauri.
pub struct AppControlDeps {
    pub sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    pub active_session_id: Arc<Mutex<Option<String>>>,
    pub profile_store: Arc<Mutex<ProfileStore>>,

    /// Optional: creates a new serial session and returns its id. If
    /// `None`, `create_session` with `type=serial` returns an error. Set
    /// by `lib.rs` at startup; tests may leave it unset.
    pub create_serial: Option<CreateSerialFn>,

    /// Optional: creates a new shell session and returns its id.
    pub create_shell: Option<CreateShellFn>,

    /// JSON plugin / protocol dictionary definitions — read when an agent
    /// invokes `connect_profile` so the new session's decoder engine
    /// picks up the same plugins the GUI has loaded.
    pub json_plugin_defs: Arc<Mutex<Vec<JSONDecoderDefinition>>>,
    pub protocol_dict_defs: Arc<Mutex<Vec<ProtocolDictionaryDefinition>>>,
}

impl AppControlDeps {
    /// Minimal constructor for read-only use (tests that don't exercise
    /// write ops). Creation callbacks default to `None` — calls to
    /// `create_session` return `"serial session creation not wired"` etc.
    pub fn read_only(
        sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
        active_session_id: Arc<Mutex<Option<String>>>,
        profile_store: Arc<Mutex<ProfileStore>>,
    ) -> Self {
        Self {
            sessions,
            active_session_id,
            profile_store,
            create_serial: None,
            create_shell: None,
            json_plugin_defs: Arc::new(Mutex::new(Vec::new())),
            protocol_dict_defs: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

/// The app-level control server. Spawns a background accept loop that
/// handles multiple concurrent clients, each in its own thread.
pub struct AppControlServer {
    socket_path: String,
    listener_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl Default for AppControlServer {
    fn default() -> Self {
        Self::new()
    }
}

impl AppControlServer {
    /// Create a new server bound to the default socket path.
    pub fn new() -> Self {
        Self::with_path(DEFAULT_APP_SOCKET_PATH)
    }

    /// Create a new server bound to a custom path (used in tests).
    pub fn with_path(path: &str) -> Self {
        Self {
            socket_path: path.to_string(),
            listener_handle: None,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn socket_path(&self) -> &str {
        &self.socket_path
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Start listening. Spawns a background accept thread. Returns without
    /// error if the server was already running.
    pub fn start(&mut self, deps: Arc<AppControlDeps>) {
        if self.running.load(Ordering::Relaxed) {
            return;
        }

        // Clean up stale socket file
        let _ = std::fs::remove_file(&self.socket_path);

        let listener = match UnixListener::bind(&self.socket_path) {
            Ok(l) => l,
            Err(e) => {
                log::error!(
                    "AppControlServer: failed to bind {}: {}",
                    self.socket_path,
                    e
                );
                return;
            }
        };

        listener
            .set_nonblocking(true)
            .expect("set_nonblocking failed");

        self.running.store(true, Ordering::Relaxed);
        let running = self.running.clone();
        let socket_path = self.socket_path.clone();

        let handle = std::thread::spawn(move || {
            log::info!("AppControlServer: listening on {}", socket_path);

            while running.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        log::debug!("AppControlServer: client connected");
                        stream.set_nonblocking(false).ok();

                        // Spawn a per-client handler thread so multiple
                        // clients can be served concurrently.
                        let client_deps = deps.clone();
                        let client_running = running.clone();
                        std::thread::spawn(move || {
                            handle_client(stream, &client_deps, &client_running);
                            log::debug!("AppControlServer: client disconnected");
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => {
                        log::error!("AppControlServer: accept error: {}", e);
                        break;
                    }
                }
            }

            let _ = std::fs::remove_file(&socket_path);
            log::info!("AppControlServer: stopped");
        });

        self.listener_handle = Some(handle);
    }

    /// Stop the server and clean up. Safe to call multiple times.
    pub fn stop(&mut self) {
        if !self.running.load(Ordering::Relaxed) {
            return;
        }
        self.running.store(false, Ordering::Relaxed);

        if let Some(handle) = self.listener_handle.take() {
            let _ = handle.join();
        }

        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Drop for AppControlServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Per-client read loop: read newline-delimited JSON, dispatch, write responses.
fn handle_client(
    stream: std::os::unix::net::UnixStream,
    deps: &Arc<AppControlDeps>,
    running: &Arc<AtomicBool>,
) {
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok();

    let reader = BufReader::new(stream.try_clone().expect("stream clone"));
    let mut writer = stream;

    for line_result in reader.lines() {
        if !running.load(Ordering::Relaxed) {
            break;
        }

        let line = match line_result {
            Ok(l) => l,
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        };

        if line.is_empty() {
            continue;
        }

        let response = dispatch_command(&line, deps);
        let response_line = format!("{}\n", response);
        if writer.write_all(response_line.as_bytes()).is_err() {
            break;
        }
        if writer.flush().is_err() {
            break;
        }
    }
}

/// Parse a JSON command line and dispatch to the appropriate handler.
pub fn dispatch_command(json_str: &str, deps: &AppControlDeps) -> String {
    let parsed: serde_json::Value = match serde_json::from_str(json_str) {
        Ok(v) => v,
        Err(_) => return error_response("Invalid JSON command"),
    };

    let cmd = match parsed.get("cmd").and_then(|v| v.as_str()) {
        Some(c) => c,
        None => return error_response("Missing 'cmd' field"),
    };

    match cmd {
        // Read-only commands
        "app_status" => handle_app_status(deps),
        "list_sessions" => handle_list_sessions(deps),
        "active_session" => handle_active_session(deps),
        "list_ports" => handle_list_ports(),
        "list_profiles" => handle_list_profiles(deps),

        // Write commands
        "create_session" => handle_create_session(&parsed, deps),
        "close_session" => handle_close_session(&parsed, deps),
        "select_session" => handle_select_session(&parsed, deps),
        "connect_profile" => handle_connect_profile(&parsed, deps),
        "delete_profile" => handle_delete_profile(&parsed, deps),

        _ => error_response(&format!("Unknown command: {}", cmd)),
    }
}

// ── Command Handlers ──────────────────────────────────────────────────────

fn handle_app_status(deps: &AppControlDeps) -> String {
    let session_count = deps.sessions.lock().unwrap().len();
    let profile_count = deps.profile_store.lock().unwrap().list().len();
    serde_json::json!({
        "ok": true,
        "running": true,
        "version": env!("CARGO_PKG_VERSION"),
        "session_count": session_count,
        "profile_count": profile_count,
    })
    .to_string()
}

fn handle_list_sessions(deps: &AppControlDeps) -> String {
    let sessions = deps.sessions.lock().unwrap();
    let active = deps.active_session_id.lock().unwrap().clone();

    let list: Vec<serde_json::Value> = sessions
        .values()
        .map(|e| {
            let selected = Some(&e.id) == active.as_ref();
            serde_json::json!({
                "id": e.id,
                "type": e.session_type,
                "name": e.name,
                "port": e.name,
                "baud": e.baud,
                "connected": e.is_connected(),
                "selected": selected,
                "socket_path": format!("/tmp/binate-{}.sock", e.id),
            })
        })
        .collect();

    serde_json::json!({
        "ok": true,
        "sessions": list,
    })
    .to_string()
}

fn handle_active_session(deps: &AppControlDeps) -> String {
    let active = deps.active_session_id.lock().unwrap().clone();
    match active {
        Some(ref id) => {
            let sessions = deps.sessions.lock().unwrap();
            if let Some(entry) = sessions.get(id) {
                serde_json::json!({
                    "ok": true,
                    "session_id": id,
                    "session": {
                        "id": entry.id,
                        "type": entry.session_type,
                        "name": entry.name,
                        "port": entry.name,
                        "baud": entry.baud,
                        "connected": entry.is_connected(),
                        "selected": true,
                        "socket_path": format!("/tmp/binate-{}.sock", entry.id),
                    }
                })
                .to_string()
            } else {
                // Active ID points to a removed session — return null.
                serde_json::json!({"ok": true, "session_id": null, "session": null}).to_string()
            }
        }
        None => serde_json::json!({"ok": true, "session_id": null, "session": null}).to_string(),
    }
}

fn handle_list_ports() -> String {
    match available_ports() {
        Ok(ports) => {
            let list: Vec<serde_json::Value> = ports.iter().map(port_to_json).collect();
            serde_json::json!({"ok": true, "ports": list}).to_string()
        }
        Err(e) => error_response(&format!("Port enumeration failed: {}", e)),
    }
}

fn port_to_json(p: &PortInfo) -> serde_json::Value {
    serde_json::json!({
        "path": p.path,
        "description": p.description,
        "manufacturer": p.manufacturer,
        "vendor_id": p.vendor_id,
        "product_id": p.product_id,
        "serial_number": p.serial_number,
        "port_type": p.port_type,
    })
}

fn handle_list_profiles(deps: &AppControlDeps) -> String {
    let store = deps.profile_store.lock().unwrap();
    let list: Vec<serde_json::Value> = store
        .list()
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "name": p.name,
                "type": "Serial",
                "port": p.port,
                "baud_rate": p.baud_rate,
                "data_bits": p.data_bits,
                "stop_bits": p.stop_bits,
                "parity": p.parity,
                "flow_control": p.flow_control,
                "last_used": p.last_used,
            })
        })
        .collect();
    serde_json::json!({"ok": true, "profiles": list}).to_string()
}

// ── Write handlers ────────────────────────────────────────────────────────

/// `close_session` — close a session by id, shut down its subsystems, and
/// update the active-session pointer if it was the one closed.
///
/// JSON: `{"cmd":"close_session","session_id":"<uuid>"}`
fn handle_close_session(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let session_id = match parsed.get("session_id").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => return error_response("Missing 'session_id' field"),
    };

    // Mirror the GUI-side `disconnect()`: remove + release lock before
    // `shutdown()` (which can block joining threads and would deadlock
    // concurrent socket commands that need the sessions map).
    let (removed_entry, next_active) = {
        let mut sessions = deps.sessions.lock().unwrap();
        let entry = sessions.remove(&session_id);
        let next = sessions.keys().next().cloned();
        (entry, next)
    };

    let mut entry = match removed_entry {
        Some(e) => e,
        None => return error_response(&format!("Session not found: {}", session_id)),
    };
    entry.shutdown();

    let mut active = deps.active_session_id.lock().unwrap();
    if active.as_deref() == Some(&session_id) {
        *active = next_active;
    }

    serde_json::json!({"ok": true, "closed": session_id}).to_string()
}

/// `select_session` — change the active-session pointer.
///
/// JSON: `{"cmd":"select_session","session_id":"<uuid>"}`
fn handle_select_session(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let session_id = match parsed.get("session_id").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => return error_response("Missing 'session_id' field"),
    };

    {
        let sessions = deps.sessions.lock().unwrap();
        if !sessions.contains_key(&session_id) {
            return error_response(&format!("Session not found: {}", session_id));
        }
    }
    *deps.active_session_id.lock().unwrap() = Some(session_id.clone());

    serde_json::json!({"ok": true, "active_session_id": session_id}).to_string()
}

/// `delete_profile` — remove a saved ConnectionProfile by id and persist.
///
/// JSON: `{"cmd":"delete_profile","profile_id":"<uuid>"}`
fn handle_delete_profile(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let profile_id = match parsed.get("profile_id").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => return error_response("Missing 'profile_id' field"),
    };

    let mut store = deps.profile_store.lock().unwrap();
    // `remove()` is a no-op if id doesn't exist — check first so the agent
    // gets a clear error instead of a silent success.
    if store.get(&profile_id).is_none() {
        return error_response(&format!("Profile not found: {}", profile_id));
    }
    store.remove(&profile_id);
    if let Err(e) = store.save() {
        return error_response(&format!("Failed to save profiles: {}", e));
    }

    serde_json::json!({"ok": true, "deleted": profile_id}).to_string()
}

/// `create_session` — open a new session. Requires the matching creation
/// callback (`create_serial` or `create_shell`) to be wired in `deps`.
///
/// JSON (serial):
///   `{"cmd":"create_session","type":"serial","port":"/dev/ttyUSB0",`
///   `"baud":115200,"data_bits":8,"stop_bits":1,"parity":"none","flow_control":"none"}`
/// JSON (shell): `{"cmd":"create_session","type":"shell"}`
fn handle_create_session(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let session_type = parsed
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("serial");

    match session_type {
        "serial" => {
            let port = match parsed.get("port").and_then(|v| v.as_str()) {
                Some(p) if !p.is_empty() => p.to_string(),
                _ => return error_response("Missing 'port' field for serial session"),
            };
            let baud = parsed
                .get("baud")
                .and_then(|v| v.as_u64())
                .unwrap_or(115200) as u32;
            let params = CreateSerialParams {
                port,
                baud,
                data_bits: parsed
                    .get("data_bits")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(8) as u8,
                stop_bits: parsed
                    .get("stop_bits")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u8,
                parity: parsed
                    .get("parity")
                    .and_then(|v| v.as_str())
                    .unwrap_or("none")
                    .to_string(),
                flow_control: parsed
                    .get("flow_control")
                    .and_then(|v| v.as_str())
                    .unwrap_or("none")
                    .to_string(),
            };
            match &deps.create_serial {
                Some(creator) => match creator(params) {
                    Ok(id) => serde_json::json!({"ok": true, "session_id": id}).to_string(),
                    Err(e) => error_response(&e),
                },
                None => error_response("serial session creation not wired"),
            }
        }
        "shell" => match &deps.create_shell {
            Some(creator) => match creator() {
                Ok(id) => serde_json::json!({"ok": true, "session_id": id}).to_string(),
                Err(e) => error_response(&e),
            },
            None => error_response("shell session creation not wired"),
        },
        "ssh" => error_response("SSH session creation not yet supported via CLI — use the GUI"),
        other => error_response(&format!("Unknown session type: {:?}", other)),
    }
}

/// `connect_profile` — look up a saved ConnectionProfile by id and open a
/// session from it. Marks the profile `last_used` and persists.
///
/// JSON: `{"cmd":"connect_profile","profile_id":"<uuid>"}`
fn handle_connect_profile(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let profile_id = match parsed.get("profile_id").and_then(|v| v.as_str()) {
        Some(s) => s.to_string(),
        None => return error_response("Missing 'profile_id' field"),
    };

    // Fetch + mark-used under the profile store lock, release before
    // calling the creation callback (which may take the sessions lock).
    let profile: ConnectionProfile = {
        let mut store = deps.profile_store.lock().unwrap();
        if store.get(&profile_id).is_none() {
            return error_response(&format!("Profile not found: {}", profile_id));
        }
        store.mark_used(&profile_id);
        let _ = store.save();
        store.get(&profile_id).cloned().unwrap()
    };

    // ConnectionProfile is serial-only in the current model (no
    // session_type field) — every profile opens a serial session.
    let params = CreateSerialParams {
        port: profile.port.clone(),
        baud: profile.baud_rate,
        data_bits: profile.data_bits,
        stop_bits: profile.stop_bits,
        parity: profile.parity.clone(),
        flow_control: profile.flow_control.clone(),
    };
    match &deps.create_serial {
        Some(creator) => match creator(params) {
            Ok(id) => serde_json::json!({
                "ok": true,
                "session_id": id,
                "profile_id": profile_id,
                "profile_name": profile.name,
            })
            .to_string(),
            Err(e) => error_response(&e),
        },
        None => error_response("serial session creation not wired"),
    }
}

// ── JSON Helpers ──────────────────────────────────────────────────────────

fn error_response(message: &str) -> String {
    serde_json::json!({"ok": false, "error": message}).to_string()
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::ConnectionProfile;
    use crate::serial::SerialSession;
    use crate::session::SessionEntry;
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    fn make_deps() -> AppControlDeps {
        AppControlDeps::read_only(
            Arc::new(Mutex::new(HashMap::new())),
            Arc::new(Mutex::new(None)),
            Arc::new(Mutex::new(ProfileStore::new())),
        )
    }

    /// Build deps with injected creation callbacks that return scripted
    /// session ids without actually opening hardware. Counts invocations
    /// so tests can assert which path was hit.
    #[allow(clippy::type_complexity)] // test helper returning several handles as a tuple
    fn make_deps_with_fake_creators() -> (
        AppControlDeps,
        Arc<Mutex<Vec<CreateSerialParams>>>,
        Arc<Mutex<u32>>,
    ) {
        let serial_calls: Arc<Mutex<Vec<CreateSerialParams>>> = Arc::new(Mutex::new(Vec::new()));
        let shell_calls: Arc<Mutex<u32>> = Arc::new(Mutex::new(0));

        let serial_calls_cb = serial_calls.clone();
        let create_serial: CreateSerialFn = Arc::new(move |params| {
            serial_calls_cb.lock().unwrap().push(params.clone());
            // Return a deterministic id prefixed so tests can recognise it.
            Ok(format!("fake-serial-{:x}", rand_hex_id()))
        });

        let shell_calls_cb = shell_calls.clone();
        let create_shell: CreateShellFn = Arc::new(move || {
            *shell_calls_cb.lock().unwrap() += 1;
            Ok(format!("fake-shell-{:x}", rand_hex_id()))
        });

        let mut deps = AppControlDeps::read_only(
            Arc::new(Mutex::new(HashMap::new())),
            Arc::new(Mutex::new(None)),
            Arc::new(Mutex::new(ProfileStore::new())),
        );
        deps.create_serial = Some(create_serial);
        deps.create_shell = Some(create_shell);
        (deps, serial_calls, shell_calls)
    }

    /// Cheap monotonic-ish id — avoids adding a uuid/random dep for tests.
    fn rand_hex_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0x1000);
        COUNTER.fetch_add(1, Ordering::Relaxed)
    }

    fn make_profile(id: &str, name: &str) -> ConnectionProfile {
        ConnectionProfile {
            id: id.into(),
            name: name.into(),
            port: "/dev/ttyUSB0".into(),
            baud_rate: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
            last_used: None,
        }
    }

    /// Serializes PTY creation across parallel tests. serialport's exclusive
    /// open (TIOCEXCL) on freshly-allocated ptys contends under `cargo test`
    /// parallelism on many-core machines, causing flaky "Unable to acquire
    /// exclusive lock" failures. Holding this lock across openpty + open()
    /// (and the master cleanup) eliminates the race.
    static PTY_OPEN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Build a SessionEntry without opening a real serial port — tests only
    /// read the metadata fields.
    fn make_fake_session_entry(id: &str, name: &str, baud: u32) -> SessionEntry {
        let _pty_guard = PTY_OPEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Open an in-process PTY pair to satisfy SerialSession's open() which
        // the SessionEntry constructor requires.
        let (master_fd, slave_fd) = unsafe {
            let mut master: libc::c_int = 0;
            let mut slave: libc::c_int = 0;
            let r = libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            assert_eq!(r, 0, "openpty failed");
            (master, slave)
        };

        let slave_name = unsafe {
            let p = libc::ttyname(slave_fd);
            assert!(!p.is_null());
            std::ffi::CStr::from_ptr(p).to_string_lossy().to_string()
        };

        let cfg = crate::serial::SerialConfig {
            baud_rate: baud,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
        };
        // Close our slave fd *before* opening the port: SerialSession::open
        // re-opens the slave path and acquires an exclusive lock (TIOCEXCL),
        // which races/fails when another fd to the same tty is still open —
        // the cause of the flaky "Unable to acquire exclusive lock" failures
        // under parallel `cargo test`. Keep the master open so the pty pair
        // stays alive for the session's lifetime (reclaimed at process exit).
        unsafe {
            libc::close(slave_fd);
        }
        let _ = master_fd; // intentionally left open to hold the pty pair alive

        let serial = SerialSession::open(&slave_name, &cfg)
            .unwrap_or_else(|e| panic!("open pty failed: {}", e));

        let mut entry = SessionEntry::new(id.to_string(), name.to_string(), baud, serial);
        // Override session_type since SessionEntry::new defaults it; we want
        // a predictable value.
        entry.session_type = "serial".to_string();
        entry
    }

    // ── Dispatch tests ────────────────────────────────────────────────────

    #[test]
    fn test_dispatch_invalid_json() {
        let deps = make_deps();
        let resp = dispatch_command("not json", &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Invalid JSON"));
    }

    #[test]
    fn test_dispatch_missing_cmd() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"data": "x"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("cmd"));
    }

    #[test]
    fn test_dispatch_unknown_cmd() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "nope"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Unknown command"));
    }

    // ── app_status ────────────────────────────────────────────────────────

    #[test]
    fn test_app_status() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "app_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["running"], true);
        // Version string must be non-empty
        assert!(!v["version"].as_str().unwrap().is_empty());
        assert_eq!(v["session_count"], 0);
        assert_eq!(v["profile_count"], 0);
    }

    #[test]
    fn test_app_status_with_profiles() {
        let deps = make_deps();
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p1", "Device 1"));
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p2", "Device 2"));

        let resp = dispatch_command(r#"{"cmd": "app_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["profile_count"], 2);
    }

    // ── list_sessions ─────────────────────────────────────────────────────

    #[test]
    fn test_list_sessions_empty() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "list_sessions"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["sessions"].as_array().unwrap().is_empty());
    }

    #[test]
    fn test_list_sessions_with_entries() {
        let deps = make_deps();

        let entry = make_fake_session_entry("sess-1", "Port A", 9600);
        deps.sessions
            .lock()
            .unwrap()
            .insert(entry.id.clone(), entry);
        *deps.active_session_id.lock().unwrap() = Some("sess-1".to_string());

        let resp = dispatch_command(r#"{"cmd": "list_sessions"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        let arr = v["sessions"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        let s = &arr[0];
        assert_eq!(s["id"], "sess-1");
        assert_eq!(s["type"], "serial");
        assert_eq!(s["name"], "Port A");
        assert_eq!(s["baud"], 9600);
        assert_eq!(s["selected"], true);
        assert_eq!(s["socket_path"], "/tmp/binate-sess-1.sock");
    }

    // ── active_session ────────────────────────────────────────────────────

    #[test]
    fn test_active_session_none() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "active_session"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["session_id"].is_null());
        assert!(v["session"].is_null());
    }

    #[test]
    fn test_active_session_set() {
        let deps = make_deps();
        let entry = make_fake_session_entry("a1", "Active", 115200);
        deps.sessions
            .lock()
            .unwrap()
            .insert(entry.id.clone(), entry);
        *deps.active_session_id.lock().unwrap() = Some("a1".to_string());

        let resp = dispatch_command(r#"{"cmd": "active_session"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["session_id"], "a1");
        assert_eq!(v["session"]["name"], "Active");
        assert_eq!(v["session"]["baud"], 115200);
    }

    #[test]
    fn test_active_session_dangling_id() {
        // If active_session_id points to an ID that no longer exists in the
        // sessions map, we return null rather than an error.
        let deps = make_deps();
        *deps.active_session_id.lock().unwrap() = Some("ghost".to_string());

        let resp = dispatch_command(r#"{"cmd": "active_session"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["session_id"].is_null());
    }

    // ── list_ports ────────────────────────────────────────────────────────

    #[test]
    fn test_list_ports_ok() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "list_ports"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["ports"].is_array());
    }

    // ── list_profiles ─────────────────────────────────────────────────────

    #[test]
    fn test_list_profiles_empty() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "list_profiles"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["profiles"].as_array().unwrap().is_empty());
    }

    #[test]
    fn test_list_profiles_with_entries() {
        let deps = make_deps();
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p1", "Arduino"));
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p2", "ESP32"));

        let resp = dispatch_command(r#"{"cmd": "list_profiles"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        let arr = v["profiles"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        // The profiles field 'type' is always "Serial" in this Rust port.
        assert_eq!(arr[0]["type"], "Serial");
        assert!(arr[0]["name"].is_string());
    }

    // ── Write-command handlers ────────────────────────────────────────────

    #[test]
    fn test_create_session_serial_invokes_callback_with_params() {
        let (deps, serial_calls, shell_calls) = make_deps_with_fake_creators();
        let resp = dispatch_command(
            r#"{"cmd": "create_session", "type": "serial", "port": "/dev/ttyUSB7",
                "baud": 9600, "data_bits": 7, "stop_bits": 2, "parity": "even",
                "flow_control": "none"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true, "resp = {}", resp);
        assert!(v["session_id"]
            .as_str()
            .unwrap()
            .starts_with("fake-serial-"));
        assert_eq!(*shell_calls.lock().unwrap(), 0);

        let calls = serial_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].port, "/dev/ttyUSB7");
        assert_eq!(calls[0].baud, 9600);
        assert_eq!(calls[0].data_bits, 7);
        assert_eq!(calls[0].stop_bits, 2);
        assert_eq!(calls[0].parity, "even");
        assert_eq!(calls[0].flow_control, "none");
    }

    #[test]
    fn test_create_session_serial_uses_defaults_for_optional_fields() {
        let (deps, serial_calls, _shell_calls) = make_deps_with_fake_creators();
        let resp = dispatch_command(
            r#"{"cmd": "create_session", "type": "serial", "port": "/dev/ttyS0"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        let call = &serial_calls.lock().unwrap()[0];
        assert_eq!(call.baud, 115200);
        assert_eq!(call.data_bits, 8);
        assert_eq!(call.stop_bits, 1);
        assert_eq!(call.parity, "none");
        assert_eq!(call.flow_control, "none");
    }

    #[test]
    fn test_create_session_shell_invokes_shell_callback() {
        let (deps, serial_calls, shell_calls) = make_deps_with_fake_creators();
        let resp = dispatch_command(r#"{"cmd": "create_session", "type": "shell"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["session_id"].as_str().unwrap().starts_with("fake-shell-"));
        assert_eq!(*shell_calls.lock().unwrap(), 1);
        assert!(serial_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn test_create_session_serial_without_port_errors() {
        let (deps, _, _) = make_deps_with_fake_creators();
        let resp = dispatch_command(r#"{"cmd": "create_session", "type": "serial"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("port"));
    }

    #[test]
    fn test_create_session_unknown_type_errors() {
        let (deps, _, _) = make_deps_with_fake_creators();
        let resp = dispatch_command(r#"{"cmd": "create_session", "type": "nope"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Unknown"));
    }

    #[test]
    fn test_create_session_without_wiring_reports_clear_error() {
        // Read-only deps — no create_serial callback. The agent should
        // see a specific error, not a silent no-op.
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "create_session", "type": "serial", "port": "/dev/x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("not wired"));
    }

    #[test]
    fn test_create_session_ssh_currently_not_supported() {
        let (deps, _, _) = make_deps_with_fake_creators();
        let resp = dispatch_command(r#"{"cmd": "create_session", "type": "ssh"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("SSH"));
    }

    #[test]
    fn test_close_session_removes_from_map_and_clears_active() {
        let deps = make_deps();
        // Pre-populate with a PTY-backed fake session entry.
        let entry = make_fake_session_entry("sid-A", "/tmp/fake-A", 115200);
        deps.sessions.lock().unwrap().insert("sid-A".into(), entry);
        *deps.active_session_id.lock().unwrap() = Some("sid-A".into());

        let resp = dispatch_command(r#"{"cmd": "close_session", "session_id": "sid-A"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["closed"], "sid-A");
        assert!(deps.sessions.lock().unwrap().is_empty());
        assert!(deps.active_session_id.lock().unwrap().is_none());
    }

    #[test]
    fn test_close_session_missing_session_errors() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "close_session", "session_id": "ghost"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Session not found"));
    }

    #[test]
    fn test_close_session_non_active_leaves_active_alone() {
        let deps = make_deps();
        deps.sessions.lock().unwrap().insert(
            "sid-A".into(),
            make_fake_session_entry("sid-A", "/tmp/fake-A", 115200),
        );
        deps.sessions.lock().unwrap().insert(
            "sid-B".into(),
            make_fake_session_entry("sid-B", "/tmp/fake-B", 115200),
        );
        *deps.active_session_id.lock().unwrap() = Some("sid-A".into());

        let _ = dispatch_command(r#"{"cmd": "close_session", "session_id": "sid-B"}"#, &deps);
        assert_eq!(
            *deps.active_session_id.lock().unwrap(),
            Some("sid-A".into())
        );
        assert_eq!(deps.sessions.lock().unwrap().len(), 1);
    }

    #[test]
    fn test_select_session_sets_active() {
        let deps = make_deps();
        deps.sessions.lock().unwrap().insert(
            "sid-A".into(),
            make_fake_session_entry("sid-A", "/tmp/fake-A", 115200),
        );
        deps.sessions.lock().unwrap().insert(
            "sid-B".into(),
            make_fake_session_entry("sid-B", "/tmp/fake-B", 115200),
        );

        let resp = dispatch_command(r#"{"cmd": "select_session", "session_id": "sid-B"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["active_session_id"], "sid-B");
        assert_eq!(
            *deps.active_session_id.lock().unwrap(),
            Some("sid-B".into())
        );
    }

    #[test]
    fn test_select_session_missing_session_errors() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "select_session", "session_id": "ghost"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Session not found"));
    }

    #[test]
    fn test_delete_profile_removes_profile() {
        let deps = make_deps();
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p-1", "Lab board"));

        let resp = dispatch_command(r#"{"cmd": "delete_profile", "profile_id": "p-1"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["deleted"], "p-1");
        assert!(deps.profile_store.lock().unwrap().get("p-1").is_none());
    }

    #[test]
    fn test_delete_profile_missing_errors() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "delete_profile", "profile_id": "ghost"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Profile not found"));
    }

    #[test]
    fn test_connect_profile_loads_params_and_invokes_serial_callback() {
        let (deps, serial_calls, _) = make_deps_with_fake_creators();
        deps.profile_store.lock().unwrap().add(ConnectionProfile {
            id: "p-42".into(),
            name: "ESP32 dev board".into(),
            port: "/dev/ttyUSB3".into(),
            baud_rate: 230400,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
            last_used: None,
        });

        let resp = dispatch_command(r#"{"cmd": "connect_profile", "profile_id": "p-42"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true, "resp = {}", resp);
        assert_eq!(v["profile_id"], "p-42");
        assert_eq!(v["profile_name"], "ESP32 dev board");
        let call = &serial_calls.lock().unwrap()[0];
        assert_eq!(call.port, "/dev/ttyUSB3");
        assert_eq!(call.baud, 230400);

        // last_used should have been updated.
        let last = deps
            .profile_store
            .lock()
            .unwrap()
            .get("p-42")
            .unwrap()
            .last_used
            .clone();
        assert!(last.is_some());
    }

    #[test]
    fn test_connect_profile_missing_errors() {
        let (deps, _, _) = make_deps_with_fake_creators();
        let resp = dispatch_command(
            r#"{"cmd": "connect_profile", "profile_id": "ghost"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Profile not found"));
    }

    #[test]
    fn test_write_ops_each_require_expected_field() {
        let deps = make_deps();
        for cmd in &[
            r#"{"cmd": "close_session"}"#,
            r#"{"cmd": "select_session"}"#,
            r#"{"cmd": "delete_profile"}"#,
            r#"{"cmd": "connect_profile"}"#,
        ] {
            let resp = dispatch_command(cmd, &deps);
            let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert_eq!(v["ok"], false, "{} expected to fail", cmd);
            assert!(
                v["error"].as_str().unwrap().contains("Missing"),
                "{} -> {}",
                cmd,
                resp
            );
        }
    }

    // ── Server lifecycle + socket roundtrip ───────────────────────────────

    #[test]
    fn test_server_lifecycle_and_socket_roundtrip() {
        let socket_path = format!("/tmp/binate-test-app-ctrl-{}.sock", std::process::id());
        let mut server = AppControlServer::with_path(&socket_path);
        assert!(!server.is_running());

        let deps = Arc::new(make_deps());
        deps.profile_store
            .lock()
            .unwrap()
            .add(make_profile("p-rt", "RoundTrip"));

        server.start(deps);
        assert!(server.is_running());

        // Give the listener a beat to bind.
        std::thread::sleep(Duration::from_millis(200));
        assert!(std::path::Path::new(&socket_path).exists());

        // Connect and speak the protocol.
        let mut stream = UnixStream::connect(&socket_path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.write_all(b"{\"cmd\": \"app_status\"}\n").unwrap();

        let mut response = String::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            response.push_str(&String::from_utf8_lossy(&buf[..n]));
            if response.contains('\n') {
                break;
            }
        }
        let line = response.lines().next().unwrap();
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["running"], true);
        assert_eq!(v["profile_count"], 1);

        server.stop();
        assert!(!server.is_running());

        std::thread::sleep(Duration::from_millis(200));
        assert!(!std::path::Path::new(&socket_path).exists());
    }
}
