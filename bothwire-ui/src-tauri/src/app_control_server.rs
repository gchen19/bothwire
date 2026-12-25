//! App-level Unix domain socket server for CLI control.
//!
//! Listens on `/tmp/bothwire-app.sock`, accepts multiple concurrent clients,
//! reads newline-delimited JSON commands, and dispatches them to manage
//! sessions, ports, and profiles. Per-session data I/O uses the existing
//! `ScriptServer` sockets at `/tmp/bothwire-{UUID}.sock`.
//!
//! Port of Swift `AppControlServer.swift`. Both read-only commands and
//! write commands (create/close/select_session, connect/delete_profile)
//! are implemented — writes mutate the live `AppState` and emit the same
//! Tauri events (`sessions-changed`) the GUI listens for, so an agent
//! driving the CLI produces observable UI updates.

use crate::decoders::json_plugin::JSONDecoderDefinition;
use crate::decoders::protocol_dictionary::ProtocolDictionaryDefinition;
use crate::profiles::{ConnectionProfile, ProfileStore};
use crate::router::{RouterConfig, RouterEngine, TrafficEntry};
use crate::serial::{available_ports, PortInfo, SerialConfig};
use crate::session::SessionEntry;

use crate::ipc::{self, LocalListener, LocalStream};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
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

/// A Modbus client or server connection, flattened into the same shape
/// `list_sessions` reports for regular sessions (gh #191).
///
/// Modbus connections live in their own registries in `AppState`, so this
/// module reaches them through an injected closure rather than a map handle —
/// which also keeps `app_control_server` free of the Modbus client types and
/// lets tests feed canned summaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModbusSessionSummary {
    pub id: String,
    /// `"modbus"` for a client session, `"modbus-server"` for a simulator.
    pub session_type: String,
    /// Display name, e.g. `Modbus 1 @ /dev/cu.usbserial-X`.
    pub name: String,
    /// Serial port path, or `host:port` for TCP transports.
    pub endpoint: String,
    /// Short transport label — `RTU`, `ASCII`, `TCP`, `TCP Tunnel`, `TCP Server`.
    pub transport: String,
    /// Baud rate for serial transports, 0 for TCP.
    pub baud: u32,
    /// Modbus unit/slave id for client sessions; `None` for servers.
    pub unit_id: Option<u8>,
    pub connected: bool,
}

impl ModbusSessionSummary {
    /// JSON shape matching the regular-session entries in `list_sessions`.
    /// `socket_path` is null: Modbus connections have no per-session
    /// `ScriptServer` socket, and emitting a path would make MCP/CLI probes
    /// chase a socket that never exists.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "type": self.session_type,
            "name": self.name,
            "port": self.endpoint,
            "transport": self.transport,
            "unit_id": self.unit_id,
            "baud": self.baud,
            "connected": self.connected,
            "selected": false,
            "socket_path": serde_json::Value::Null,
        })
    }
}

/// Supplies the live Modbus client/server connections for `list_sessions`.
pub type ModbusSessionsFn = Arc<dyn Fn() -> Vec<ModbusSessionSummary> + Send + Sync>;

/// Callback the server invokes after it mutates the session registry itself,
/// so `lib.rs` can push the new list to the webview(s). Creation goes through
/// `CreateSerialFn`/`CreateShellFn`, which already emit on the `lib.rs` side —
/// this covers the paths this module handles directly, i.e. `close_session`
/// (gh #178).
pub type NotifySessionsChangedFn = Arc<dyn Fn() + Send + Sync>;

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

/// Default socket address for the app control server (Unix domain socket on
/// Unix, named pipe on Windows). See [`crate::ipc`].
pub fn default_app_socket_path() -> String {
    ipc::app_socket_path()
}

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

    /// Optional: the app's shared router/sniffer engine, so agents can
    /// drive it over the socket (`router_start`, `router_status`, ...).
    /// `None` (e.g. read-only test deps) makes every `router_*` command
    /// return a clear "Router engine not available" error.
    pub router_engine: Option<Arc<Mutex<RouterEngine>>>,

    /// Optional: reads the live Modbus client/server connections so
    /// `list_sessions` (and therefore `bothwire sessions list` and the MCP's
    /// `sessions_list`) reports them alongside regular sessions. `None`
    /// simply omits them (gh #191).
    pub modbus_sessions: Option<ModbusSessionsFn>,
    /// Optional: called after this module removes a session, so the GUI can
    /// refresh its list. `None` in tests and in headless use.
    pub notify_sessions_changed: Option<NotifySessionsChangedFn>,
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
            router_engine: None,
            modbus_sessions: None,
            notify_sessions_changed: None,
        }
    }

    /// The live Modbus connections, or an empty list when none are wired.
    fn modbus_summaries(&self) -> Vec<ModbusSessionSummary> {
        match &self.modbus_sessions {
            Some(f) => f(),
            None => Vec::new(),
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
        Self::with_path(&default_app_socket_path())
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

        let listener = match LocalListener::bind(&self.socket_path) {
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
                    Ok(stream) => {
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
fn handle_client(stream: LocalStream, deps: &Arc<AppControlDeps>, running: &Arc<AtomicBool>) {
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok();

    // Split into independent reader/writer halves (try_clone on Unix, a
    // named-pipe half-split on Windows). The read timeout set above is a
    // socket option shared across the split on Unix.
    let (reader_half, mut writer) = stream.into_split().expect("stream split");
    let reader = BufReader::new(reader_half);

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

        // Router / sniffer commands (thin marshalling over RouterEngine —
        // same semantics as the Tauri IPC commands in lib.rs)
        "router_start" => handle_router_start(&parsed, deps),
        "router_stop" => with_router(deps, |e| {
            e.stop();
            ok_response()
        }),
        "router_pause" => with_router(deps, |e| result_response(e.pause())),
        "router_resume" => with_router(deps, |e| result_response(e.resume())),
        "router_emergency_stop" => with_router(deps, |e| {
            e.emergency_stop();
            ok_response()
        }),
        "router_status" => handle_router_status(deps),
        "router_traffic" => handle_router_traffic(&parsed, deps),
        "router_clear" => with_router(deps, |e| {
            e.clear_traffic();
            ok_response()
        }),

        _ => error_response(&format!("Unknown command: {}", cmd)),
    }
}

// ── Command Handlers ──────────────────────────────────────────────────────

fn handle_app_status(deps: &AppControlDeps) -> String {
    let session_count = deps.sessions.lock().unwrap().len();
    let profile_count = deps.profile_store.lock().unwrap().list().len();
    // Reported separately from `session_count` so existing consumers keep
    // reading "terminal sessions" from that field (gh #191).
    let modbus_session_count = deps.modbus_summaries().len();
    serde_json::json!({
        "ok": true,
        "running": true,
        "version": env!("CARGO_PKG_VERSION"),
        "session_count": session_count,
        "modbus_session_count": modbus_session_count,
        "profile_count": profile_count,
    })
    .to_string()
}

fn handle_list_sessions(deps: &AppControlDeps) -> String {
    let mut list: Vec<serde_json::Value> = {
        let sessions = deps.sessions.lock().unwrap();
        let active = default_session_id(deps, &sessions);
        sessions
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
                    "socket_path": ipc::session_socket_path(&e.id),
                })
            })
            .collect()
    };

    // Modbus client/server connections hold real ports too — surface them so an
    // agent asking "why can't I open this port" sees Bothwire is the holder.
    list.extend(deps.modbus_summaries().iter().map(|s| s.to_json()));

    serde_json::json!({
        "ok": true,
        "sessions": list,
    })
    .to_string()
}

/// The session for clients that name none: the one last selected, in the
/// window or with `select_session`, as long as it is open; else the only open
/// one. `None` rather than a guess between several (gh #357).
fn default_session_id(
    deps: &AppControlDeps,
    sessions: &HashMap<String, SessionEntry>,
) -> Option<String> {
    let selected = deps.active_session_id.lock().unwrap().clone();
    match selected {
        Some(id) if sessions.contains_key(&id) => Some(id),
        _ if sessions.len() == 1 => sessions.keys().next().cloned(),
        _ => None,
    }
}

/// Drop the default pointer if it points at `closed`, leaving no selection:
/// the window picks its own next session and reports it.
pub(crate) fn clear_active_if(active: &Mutex<Option<String>>, closed: &str) {
    let mut active = active.lock().unwrap();
    if active.as_deref() == Some(closed) {
        *active = None;
    }
}

fn handle_active_session(deps: &AppControlDeps) -> String {
    let sessions = deps.sessions.lock().unwrap();
    let id = default_session_id(deps, &sessions);
    let session = id.as_ref().and_then(|id| sessions.get(id)).map(|entry| {
        serde_json::json!({
            "id": entry.id,
            "type": entry.session_type,
            "name": entry.name,
            "port": entry.name,
            "baud": entry.baud,
            "connected": entry.is_connected(),
            "selected": true,
            "socket_path": ipc::session_socket_path(&entry.id),
        })
    });
    serde_json::json!({"ok": true, "session_id": id, "session": session}).to_string()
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
    let removed_entry = deps.sessions.lock().unwrap().remove(&session_id);

    let mut entry = match removed_entry {
        Some(e) => e,
        None => return error_response(&format!("Session not found: {}", session_id)),
    };
    entry.shutdown();

    clear_active_if(&deps.active_session_id, &session_id);

    // Tell the GUI the registry shrank — an agent closing a session should not
    // leave a dead row in the sidebar (gh #178).
    if let Some(ref notify) = deps.notify_sessions_changed {
        notify();
    }

    serde_json::json!({"ok": true, "closed": session_id}).to_string()
}

/// `select_session` — change the default session for clients that name none.
/// The window keeps showing what it shows (gh #357).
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

// ── Router handlers ───────────────────────────────────────────────────────

/// Run `f` against the shared router engine, or return a clear error if no
/// engine was wired into the deps (read-only/test contexts).
fn with_router<F>(deps: &AppControlDeps, f: F) -> String
where
    F: FnOnce(&RouterEngine) -> String,
{
    match &deps.router_engine {
        Some(engine) => {
            let engine = engine.lock().unwrap();
            f(&engine)
        }
        None => error_response("Router engine not available"),
    }
}

/// Parse an optional partial `SerialConfig` JSON object, filling unset
/// fields from `SerialConfig::default()` (115200 8N1, no flow control).
fn parse_serial_config(v: Option<&serde_json::Value>) -> SerialConfig {
    let mut cfg = SerialConfig::default();
    if let Some(v) = v {
        if let Some(x) = v.get("baud_rate").and_then(|x| x.as_u64()) {
            cfg.baud_rate = x as u32;
        }
        if let Some(x) = v.get("data_bits").and_then(|x| x.as_u64()) {
            cfg.data_bits = x as u8;
        }
        if let Some(x) = v.get("stop_bits").and_then(|x| x.as_u64()) {
            cfg.stop_bits = x as u8;
        }
        if let Some(x) = v.get("parity").and_then(|x| x.as_str()) {
            cfg.parity = x.to_string();
        }
        if let Some(x) = v.get("flow_control").and_then(|x| x.as_str()) {
            cfg.flow_control = x.to_string();
        }
    }
    cfg
}

/// `router_start` — open both ports and begin bidirectional forwarding.
///
/// JSON: `{"cmd":"router_start","config":{"port_a":"/dev/ttyUSB0",`
/// `"port_b":"/dev/ttyUSB1","config_a":{"baud_rate":9600},...}}`
/// The `config_a`/`config_b` objects are optional and partial (defaults:
/// 115200 8N1). Fields may also be given flat on the command itself.
fn handle_router_start(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    // Accept both `{"cmd":..., "config": {...}}` and flat fields.
    let c = parsed.get("config").unwrap_or(parsed);

    let port_a = match c.get("port_a").and_then(|v| v.as_str()) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => return error_response("Missing 'port_a' field"),
    };
    let port_b = match c.get("port_b").and_then(|v| v.as_str()) {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => return error_response("Missing 'port_b' field"),
    };

    let config = RouterConfig {
        port_a,
        port_b,
        config_a: parse_serial_config(c.get("config_a")),
        config_b: parse_serial_config(c.get("config_b")),
        auto_start: c
            .get("auto_start")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };

    with_router(deps, move |e| result_response(e.start(config)))
}

/// `router_status` — engine state, per-direction byte counters, port
/// names/configs, modem signals, connection flags.
///
/// JSON: `{"cmd":"router_status"}` → `{"ok":true,"status":{...}}`
fn handle_router_status(deps: &AppControlDeps) -> String {
    with_router(deps, |e| match serde_json::to_value(e.status()) {
        Ok(status) => serde_json::json!({"ok": true, "status": status}).to_string(),
        Err(err) => error_response(&format!("Failed to serialize status: {}", err)),
    })
}

/// `router_traffic` — recent traffic-log entries (hex + ASCII + direction).
///
/// JSON: `{"cmd":"router_traffic","since":<u64>,"limit":<usize>}` — both
/// optional. `since` returns only entries with `index >= since` (mirrors the
/// Tauri `router_traffic` command); `limit` caps the result to the *first*
/// `limit` entries so cursor-based polling stays contiguous. The response's
/// `next_index` is the cursor to pass as `since` on the next poll.
fn handle_router_traffic(parsed: &serde_json::Value, deps: &AppControlDeps) -> String {
    let since = parsed.get("since").and_then(|v| v.as_u64());
    let limit = parsed
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize);

    with_router(deps, |e| {
        let entries = match since {
            Some(idx) => e.traffic_since(idx),
            None => e.traffic(),
        };
        traffic_response(entries, e.traffic_next_index(), since, limit)
    })
}

/// Build the `router_traffic` JSON response. Pure so it can be unit tested
/// with hand-built entries.
///
/// `next_index` semantics: if the result was truncated by `limit`, it points
/// just past the last *returned* entry (so a poller doesn't skip entries);
/// otherwise it is the store's next append index.
fn traffic_response(
    entries: Vec<TrafficEntry>,
    store_next_index: u64,
    since: Option<u64>,
    limit: Option<usize>,
) -> String {
    let truncated = limit.is_some_and(|l| entries.len() > l);
    let kept: Vec<TrafficEntry> = match limit {
        Some(l) => entries.into_iter().take(l).collect(),
        None => entries,
    };
    let next_index = if truncated {
        kept.last()
            .map(|e| e.index + 1)
            .unwrap_or_else(|| since.unwrap_or(0))
    } else {
        store_next_index
    };
    let list: Vec<serde_json::Value> = kept
        .iter()
        .map(|e| {
            serde_json::json!({
                "direction": e.direction,
                "hex": e.hex_string(),
                "ascii": e.ascii_string(),
                "length": e.data.len(),
                "timestamp": e.timestamp,
                "index": e.index,
            })
        })
        .collect();
    serde_json::json!({
        "ok": true,
        "entries": list,
        "count": list.len(),
        "next_index": next_index,
        "truncated": truncated,
    })
    .to_string()
}

// ── JSON Helpers ──────────────────────────────────────────────────────────

fn ok_response() -> String {
    serde_json::json!({"ok": true}).to_string()
}

fn result_response(result: Result<(), String>) -> String {
    match result {
        Ok(()) => ok_response(),
        Err(err) => error_response(&err),
    }
}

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

    /// Build a SessionEntry without opening a real serial port — tests only
    /// read the metadata fields. Uses a disconnected `SerialSession` so this
    /// works cross-platform (no PTY, which Windows lacks).
    fn make_fake_session_entry(id: &str, name: &str, baud: u32) -> SessionEntry {
        let cfg = crate::serial::SerialConfig {
            baud_rate: baud,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
        };
        let serial = SerialSession::disconnected_for_test(name, &cfg);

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
        assert_eq!(s["socket_path"], ipc::session_socket_path("sess-1"));
    }

    // ── Modbus connections in list_sessions (gh #191) ─────────────────────

    fn modbus_summaries_fixture() -> Vec<ModbusSessionSummary> {
        vec![
            ModbusSessionSummary {
                id: "mb-1".into(),
                session_type: "modbus".into(),
                name: "PLC #7".into(),
                endpoint: "/dev/ttyUSB0".into(),
                transport: "RTU".into(),
                baud: 19200,
                unit_id: Some(7),
                connected: true,
            },
            ModbusSessionSummary {
                id: "mb-srv".into(),
                session_type: "modbus-server".into(),
                name: "Simulator".into(),
                endpoint: "127.0.0.1:5020".into(),
                transport: "TCP Server".into(),
                baud: 0,
                unit_id: None,
                connected: true,
            },
        ]
    }

    fn make_deps_with_modbus() -> AppControlDeps {
        let mut deps = make_deps();
        deps.modbus_sessions = Some(Arc::new(modbus_summaries_fixture));
        deps
    }

    #[test]
    fn test_list_sessions_includes_modbus_connections() {
        let deps = make_deps_with_modbus();
        let entry = make_fake_session_entry("sess-1", "Port A", 9600);
        deps.sessions
            .lock()
            .unwrap()
            .insert(entry.id.clone(), entry);

        let resp = dispatch_command(r#"{"cmd": "list_sessions"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        let arr = v["sessions"].as_array().unwrap();
        assert_eq!(arr.len(), 3);

        let client = arr.iter().find(|s| s["id"] == "mb-1").expect("mb-1");
        assert_eq!(client["type"], "modbus");
        assert_eq!(client["name"], "PLC #7");
        assert_eq!(client["port"], "/dev/ttyUSB0");
        assert_eq!(client["transport"], "RTU");
        assert_eq!(client["baud"], 19200);
        assert_eq!(client["unit_id"], 7);
        assert_eq!(client["connected"], true);
        assert_eq!(client["selected"], false);
        // No per-session ScriptServer socket exists for a Modbus connection.
        assert!(client["socket_path"].is_null());

        let server = arr.iter().find(|s| s["id"] == "mb-srv").expect("mb-srv");
        assert_eq!(server["type"], "modbus-server");
        assert_eq!(server["port"], "127.0.0.1:5020");
        assert_eq!(server["transport"], "TCP Server");
        assert!(server["unit_id"].is_null());
    }

    #[test]
    fn test_list_sessions_without_modbus_hook_is_unchanged() {
        let deps = make_deps(); // read_only → modbus_sessions: None
        let resp = dispatch_command(r#"{"cmd": "list_sessions"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert!(v["sessions"].as_array().unwrap().is_empty());
    }

    #[test]
    fn test_app_status_reports_modbus_session_count() {
        let deps = make_deps_with_modbus();
        let resp = dispatch_command(r#"{"cmd": "app_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        // `session_count` keeps its "terminal sessions" meaning.
        assert_eq!(v["session_count"], 0);
        assert_eq!(v["modbus_session_count"], 2);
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

    /// Clients ask the app which session to use when none is named, so with
    /// one session open the answer is that one even before anything selected
    /// it, and with several and nothing selected there is no answer (gh #357).
    #[test]
    fn test_active_session_without_a_selection() {
        let deps = make_deps();
        let active = |deps: &AppControlDeps| -> serde_json::Value {
            let resp = dispatch_command(r#"{"cmd": "active_session"}"#, deps);
            serde_json::from_str::<serde_json::Value>(&resp).unwrap()["session_id"].clone()
        };
        let add = |id: &str| {
            let entry = make_fake_session_entry(id, id, 115200);
            deps.sessions.lock().unwrap().insert(id.into(), entry);
        };

        add("a1");
        assert_eq!(active(&deps), "a1");
        add("a2");
        assert!(active(&deps).is_null());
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

    /// An agent closing a session over the socket has to tell the GUI, or the
    /// sidebar keeps a row for a session that no longer exists (gh #178).
    #[test]
    fn test_close_session_notifies_sessions_changed() {
        let mut deps = make_deps();
        let notified = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = notified.clone();
        deps.notify_sessions_changed = Some(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));

        deps.sessions.lock().unwrap().insert(
            "sid-A".into(),
            make_fake_session_entry("sid-A", "/tmp/fake-A", 115200),
        );

        let resp = dispatch_command(r#"{"cmd": "close_session", "session_id": "sid-A"}"#, &deps);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&resp).unwrap()["ok"],
            true
        );
        assert_eq!(notified.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// ...but a failed close must not, or the GUI churns its list for nothing.
    #[test]
    fn test_failed_close_does_not_notify() {
        let mut deps = make_deps();
        let notified = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = notified.clone();
        deps.notify_sessions_changed = Some(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));

        let resp = dispatch_command(r#"{"cmd": "close_session", "session_id": "ghost"}"#, &deps);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&resp).unwrap()["ok"],
            false
        );
        assert_eq!(notified.load(std::sync::atomic::Ordering::SeqCst), 0);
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

    /// Closing the active one of three must not hand the pointer to whichever
    /// session the map happens to list first: the window may show the other
    /// one, and a client's next default send would reach the wrong device
    /// (gh #357).
    #[test]
    fn test_close_active_session_does_not_guess_the_next_one() {
        let deps = make_deps();
        for id in ["sid-A", "sid-B", "sid-C"] {
            let entry = make_fake_session_entry(id, id, 115200);
            deps.sessions.lock().unwrap().insert(id.into(), entry);
        }
        *deps.active_session_id.lock().unwrap() = Some("sid-A".into());

        let _ = dispatch_command(r#"{"cmd": "close_session", "session_id": "sid-A"}"#, &deps);
        assert_eq!(*deps.active_session_id.lock().unwrap(), None);
        assert_eq!(deps.sessions.lock().unwrap().len(), 2);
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

    // ── Router commands ───────────────────────────────────────────────────

    fn make_deps_with_router() -> AppControlDeps {
        let mut deps = make_deps();
        deps.router_engine = Some(Arc::new(Mutex::new(RouterEngine::new())));
        deps
    }

    #[test]
    fn test_router_commands_without_engine_report_clear_error() {
        let deps = make_deps(); // read_only → no router engine
        for cmd in &[
            r#"{"cmd": "router_start", "config": {"port_a": "/dev/a", "port_b": "/dev/b"}}"#,
            r#"{"cmd": "router_stop"}"#,
            r#"{"cmd": "router_pause"}"#,
            r#"{"cmd": "router_resume"}"#,
            r#"{"cmd": "router_emergency_stop"}"#,
            r#"{"cmd": "router_status"}"#,
            r#"{"cmd": "router_traffic"}"#,
            r#"{"cmd": "router_clear"}"#,
        ] {
            let resp = dispatch_command(cmd, &deps);
            let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert_eq!(v["ok"], false, "{} expected to fail", cmd);
            assert!(
                v["error"]
                    .as_str()
                    .unwrap()
                    .contains("Router engine not available"),
                "{} -> {}",
                cmd,
                resp
            );
        }
    }

    #[test]
    fn test_router_status_idle() {
        let deps = make_deps_with_router();
        let resp = dispatch_command(r#"{"cmd": "router_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true, "resp = {}", resp);
        assert_eq!(v["status"]["state"]["state"], "Idle");
        assert_eq!(v["status"]["entry_count"], 0);
        assert_eq!(v["status"]["bytes_a_to_b"], 0);
        assert_eq!(v["status"]["connected_a"], false);
        assert_eq!(v["status"]["connected_b"], false);
    }

    #[test]
    fn test_router_traffic_empty() {
        let deps = make_deps_with_router();
        let resp = dispatch_command(r#"{"cmd": "router_traffic"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["entries"].as_array().unwrap().is_empty());
        assert_eq!(v["count"], 0);
        assert_eq!(v["next_index"], 0);
        assert_eq!(v["truncated"], false);
    }

    #[test]
    fn test_router_traffic_since_probe_reports_cursor() {
        // `since: u64::MAX` is the cursor probe used by follow_traffic —
        // matches nothing but must still report next_index.
        let deps = make_deps_with_router();
        let cmd = format!(r#"{{"cmd": "router_traffic", "since": {}}}"#, u64::MAX);
        let resp = dispatch_command(&cmd, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["count"], 0);
        assert_eq!(v["next_index"], 0);
    }

    #[test]
    fn test_router_start_missing_ports_errors() {
        let deps = make_deps_with_router();
        let resp = dispatch_command(r#"{"cmd": "router_start", "config": {}}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("port_a"));

        let resp = dispatch_command(
            r#"{"cmd": "router_start", "config": {"port_a": "/dev/a"}}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("port_b"));
    }

    #[test]
    fn test_router_start_same_port_rejected_by_engine() {
        // Engine-level validation errors must propagate over the socket.
        let deps = make_deps_with_router();
        let resp = dispatch_command(
            r#"{"cmd": "router_start", "config": {"port_a": "/dev/x", "port_b": "/dev/x"}}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(
            v["error"].as_str().unwrap().contains("must be different"),
            "resp = {}",
            resp
        );
    }

    #[test]
    fn test_router_start_accepts_flat_fields() {
        // Fields may be given flat on the command (no nested "config").
        // Same-port validation firing proves both flat fields were parsed.
        let deps = make_deps_with_router();
        let resp = dispatch_command(
            r#"{"cmd": "router_start", "port_a": "/dev/x", "port_b": "/dev/x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("must be different"));
    }

    #[test]
    fn test_router_lifecycle_commands_ok_when_idle() {
        // stop/emergency_stop/clear are all safe no-ops on an idle engine —
        // they must return ok rather than erroring.
        let deps = make_deps_with_router();
        for cmd in &[
            r#"{"cmd": "router_stop"}"#,
            r#"{"cmd": "router_emergency_stop"}"#,
            r#"{"cmd": "router_clear"}"#,
        ] {
            let resp = dispatch_command(cmd, &deps);
            let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert_eq!(v["ok"], true, "{} -> {}", cmd, resp);
        }
    }

    #[test]
    fn test_router_pause_and_resume_need_a_running_router() {
        let deps = make_deps_with_router();
        for cmd in &[r#"{"cmd": "router_pause"}"#, r#"{"cmd": "router_resume"}"#] {
            let resp = dispatch_command(cmd, &deps);
            let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
            assert_eq!(v["error"], "No router is running", "{} -> {}", cmd, resp);
        }
        // Not "Running", which would make router_start refuse.
        let resp = dispatch_command(r#"{"cmd": "router_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["status"]["state"]["state"], "Idle");
    }

    #[test]
    fn test_parse_serial_config_defaults_and_overrides() {
        // Missing object → full defaults.
        let cfg = parse_serial_config(None);
        assert_eq!(cfg.baud_rate, 115200);
        assert_eq!(cfg.data_bits, 8);
        assert_eq!(cfg.stop_bits, 1);
        assert_eq!(cfg.parity, "none");
        assert_eq!(cfg.flow_control, "none");

        // Partial object → only given fields override.
        let v = serde_json::json!({"baud_rate": 9600, "parity": "even"});
        let cfg = parse_serial_config(Some(&v));
        assert_eq!(cfg.baud_rate, 9600);
        assert_eq!(cfg.parity, "even");
        assert_eq!(cfg.data_bits, 8);
        assert_eq!(cfg.stop_bits, 1);
    }

    fn make_traffic_entry(index: u64, direction: &str, data: &[u8]) -> TrafficEntry {
        TrafficEntry {
            direction: direction.to_string(),
            data: data.to_vec(),
            timestamp: 1000.0 + index as f64,
            index,
        }
    }

    #[test]
    fn test_traffic_response_formats_entries() {
        let entries = vec![
            make_traffic_entry(0, "A\u{2192}B", b"AB\x01"),
            make_traffic_entry(1, "B\u{2192}A", b"C"),
        ];
        let resp = traffic_response(entries, 2, None, None);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["count"], 2);
        assert_eq!(v["next_index"], 2);
        assert_eq!(v["truncated"], false);
        let e0 = &v["entries"][0];
        assert_eq!(e0["direction"], "A\u{2192}B");
        assert_eq!(e0["hex"], "41 42 01");
        assert_eq!(e0["ascii"], "AB.");
        assert_eq!(e0["length"], 3);
        assert_eq!(e0["index"], 0);
        assert_eq!(v["entries"][1]["hex"], "43");
    }

    #[test]
    fn test_traffic_response_limit_keeps_earliest_and_advances_cursor() {
        let entries = vec![
            make_traffic_entry(10, "A\u{2192}B", b"a"),
            make_traffic_entry(11, "A\u{2192}B", b"b"),
            make_traffic_entry(12, "A\u{2192}B", b"c"),
        ];
        let resp = traffic_response(entries, 13, Some(10), Some(2));
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["count"], 2);
        assert_eq!(v["truncated"], true);
        // Keeps the *earliest* two so a since-cursor poller stays contiguous,
        // and next_index points just past the last returned entry.
        assert_eq!(v["entries"][0]["index"], 10);
        assert_eq!(v["entries"][1]["index"], 11);
        assert_eq!(v["next_index"], 12);
    }

    #[test]
    fn test_traffic_response_limit_zero_probe() {
        // limit 0 with pending entries: nothing returned, cursor unmoved.
        let entries = vec![make_traffic_entry(5, "A\u{2192}B", b"x")];
        let resp = traffic_response(entries, 6, Some(5), Some(0));
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["count"], 0);
        assert_eq!(v["truncated"], true);
        assert_eq!(v["next_index"], 5);
    }

    // ── Server lifecycle + socket roundtrip ───────────────────────────────

    #[test]
    fn test_server_lifecycle_and_socket_roundtrip() {
        let socket_path = ipc::socket_path(&format!("test-app-ctrl-{}", std::process::id()));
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
        assert!(ipc::socket_available(&socket_path));

        // Connect and speak the protocol.
        let mut stream = LocalStream::connect(&socket_path).expect("connect");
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

        // Disconnect the client so the per-client handler releases its pipe
        // instance — otherwise the named pipe stays "available" after stop().
        drop(stream);

        server.stop();
        assert!(!server.is_running());

        std::thread::sleep(Duration::from_millis(200));
        assert!(!ipc::socket_available(&socket_path));
    }
}
