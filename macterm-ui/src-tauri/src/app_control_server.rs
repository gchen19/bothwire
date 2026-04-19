//! App-level Unix domain socket server for CLI control.
//!
//! Listens on `/tmp/macterm-app.sock`, accepts multiple concurrent clients,
//! reads newline-delimited JSON commands, and dispatches them to manage
//! sessions, ports, and profiles. Per-session data I/O uses the existing
//! `ScriptServer` sockets at `/tmp/macterm-{UUID}.sock`.
//!
//! Port of Swift `AppControlServer.swift`. This Rust implementation is
//! currently read-only — session create/close/select and profile
//! connect/delete are not yet plumbed through the Tauri command dispatch
//! layer and return a "not yet supported in Rust backend" error. The
//! read-only commands (`list_sessions`, `list_ports`, `list_profiles`,
//! `active_session`, `app_status`) are fully functional.

use crate::profiles::ProfileStore;
use crate::serial::{available_ports, PortInfo};
use crate::session::SessionEntry;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Default socket path for the app control server.
pub const DEFAULT_APP_SOCKET_PATH: &str = "/tmp/macterm-app.sock";

/// Dependencies the app control server needs to access — mirrors the fields
/// in `AppState` that are relevant to read-only control commands.
///
/// The server holds these as `Arc` clones so it can run in a background
/// thread without needing an `AppHandle` or `State<AppState>` reference.
pub struct AppControlDeps {
    pub sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    pub active_session_id: Arc<Mutex<Option<String>>>,
    pub profile_store: Arc<Mutex<ProfileStore>>,
}

/// The app-level control server. Spawns a background accept loop that
/// handles multiple concurrent clients, each in its own thread.
pub struct AppControlServer {
    socket_path: String,
    listener_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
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
        // Read-only commands — implemented
        "app_status" => handle_app_status(deps),
        "list_sessions" => handle_list_sessions(deps),
        "active_session" => handle_active_session(deps),
        "list_ports" => handle_list_ports(),
        "list_profiles" => handle_list_profiles(deps),

        // Write commands — not yet plumbed through Tauri dispatch.
        //
        // These need GUI-side side effects (open a serial port, spawn
        // readers, attach to the sessions map under the Tauri app handle)
        // that aren't available from a background thread without additional
        // channel wiring. Deferred to a follow-up change.
        "create_session" | "close_session" | "select_session" | "connect_profile"
        | "delete_profile" => error_response("not yet supported in Rust backend"),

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
                "socket_path": format!("/tmp/macterm-{}.sock", e.id),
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
                        "socket_path": format!("/tmp/macterm-{}.sock", entry.id),
                    }
                })
                .to_string()
            } else {
                // Active ID points to a removed session — return null.
                serde_json::json!({"ok": true, "session_id": null, "session": null})
                    .to_string()
            }
        }
        None => serde_json::json!({"ok": true, "session_id": null, "session": null})
            .to_string(),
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
        AppControlDeps {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            active_session_id: Arc::new(Mutex::new(None)),
            profile_store: Arc::new(Mutex::new(ProfileStore::new())),
        }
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
    /// read the metadata fields.
    fn make_fake_session_entry(id: &str, name: &str, baud: u32) -> SessionEntry {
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
        let serial = SerialSession::open(&slave_name, &cfg)
            .unwrap_or_else(|e| panic!("open pty failed: {}", e));

        // Clean up the master fd — we don't use it.
        unsafe {
            libc::close(master_fd);
        }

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
        assert!(v["version"].as_str().unwrap().len() > 0);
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
        deps.sessions.lock().unwrap().insert(entry.id.clone(), entry);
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
        assert_eq!(s["socket_path"], "/tmp/macterm-sess-1.sock");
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
        deps.sessions.lock().unwrap().insert(entry.id.clone(), entry);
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

    // ── Write-command stubs ───────────────────────────────────────────────

    #[test]
    fn test_create_session_stub() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "create_session", "type": "Serial"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("not yet supported"));
    }

    #[test]
    fn test_close_session_stub() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "close_session", "session_id": "x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_select_session_stub() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "select_session", "session_id": "x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_connect_profile_stub() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "connect_profile", "name": "x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_delete_profile_stub() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "delete_profile", "id": "x"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    // ── Server lifecycle + socket roundtrip ───────────────────────────────

    #[test]
    fn test_server_lifecycle_and_socket_roundtrip() {
        let socket_path = format!(
            "/tmp/macterm-test-app-ctrl-{}.sock",
            std::process::id()
        );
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
        stream
            .write_all(b"{\"cmd\": \"app_status\"}\n")
            .unwrap();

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
