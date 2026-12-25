pub mod activity;
pub mod app_control_server;
pub mod bus;
mod client_queue;
pub mod config_dir;
pub mod config_file;
pub mod decoders;
pub mod discovery;
pub mod escapes;
pub mod external_control;
pub mod external_follow;
pub mod hex_store;
pub mod ipc;
pub mod logger;
pub mod macros;
pub mod modbus;
pub mod profiles;
pub mod pty_session;
pub mod receive_buffer;
pub mod reconnect;
pub mod router;
pub mod rx_coalescer;
#[cfg(test)]
mod rx_pipeline_stress;
pub mod script_server;
pub mod scripts;
pub mod serial;
pub mod session;
pub mod settings;
pub mod shell_folder;
pub mod stream;
#[cfg(test)]
mod test_port;
#[cfg(test)]
mod test_rng;
pub mod transfer;
pub mod upgrade;

use app_control_server::{AppControlDeps, AppControlServer};
use config_file::Problem;
use decoders::{
    json_plugin::JSONDecoderDefinition, protocol_dictionary::ProtocolDictionaryDefinition,
    DecoderInfo, Direction, NumberedMessage,
};
use hex_store::{HexDumpResponse, HexEntryJson};
use logger::LogFormat;
use macros::MacroStore;
use modbus::{
    ascii_transport::SerialASCIITransport,
    client::{ModbusClient, ModbusClientError, ModbusFrameLogEntry, RegisterValue, TransportKind},
    config::{ModbusClientConfig, ModbusDeviceProfile, ModbusProfileStore, ModbusTransportType},
    ipc::{
        ModbusRegisterKind, ModbusServerConfig, ModbusServerEntry, ModbusServerInfo,
        ModbusSessionEntry, ModbusSessionInfo, PollTarget,
    },
    server::{mbap_frame_to_log_entry, DataTable, FrameObserver, ModbusTcpServer},
    tcp_transport::ModbusTCPTransport,
    tcp_tunnel_transport::ModbusTCPTunnelTransport,
    transport::SerialRTUTransport,
};
use profiles::{ConnectionProfile, ProfileStore};
use pty_session::PtySession;
use router::{RouterConfig, RouterEngine, RouterStatus, TrafficEntry};
use rx_coalescer::{RxCoalescer, DEFAULT_FLUSH_INTERVAL};
use script_server::{
    BreakpointGate, ReceiveBuffer, RxObservers, ScriptDeps, ScriptServer, StepGate,
};
use serial::{available_ports, PortInfo, SerialConfig, SerialSession};
use session::{SessionBackend, SessionEntry};
use settings::SettingsStore;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use transfer::{line::Line, TransferDirection, TransferProgress, TransferProtocol, TransferState};

/// Line ending translation mode for RX data display
#[derive(Debug, Clone, Copy, PartialEq)]
enum LineEnding {
    Raw,      // No translation — pass through as-is
    CrToLf,   // CR → LF
    CrToLfCr, // CR → CRLF
    LfToCrLf, // LF → CRLF
}

/// Session info returned by list_sessions
#[derive(Debug, Clone, serde::Serialize)]
struct SessionInfoResponse {
    id: String,
    #[serde(rename = "sessionType")]
    session_type: String,
    name: String,
    port: String,
    baud: u32,
    connected: bool,
    /// Transport label for Modbus entries ("RTU", "ASCII", "TCP", …). `None`
    /// (and omitted from the JSON) for regular serial/PTY sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    transport: Option<String>,
    /// Socket clients currently attached to this session — a script, the CLI,
    /// or an MCP tool call (gh #182). Lets a freshly-opened window show the
    /// "driven from outside" state without waiting for the next transition.
    #[serde(rename = "clientCount")]
    client_count: usize,
    /// Where a shell or SSH session is, if known (gh #445).
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<shell_folder::Folder>,
}

/// Snapshot the session registry in the shape `list_sessions` returns.
fn session_list_snapshot(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
) -> Vec<SessionInfoResponse> {
    sessions
        .lock()
        .unwrap()
        .values()
        .map(|e| SessionInfoResponse {
            id: e.id.clone(),
            session_type: e.session_type.clone(),
            name: e.name.clone(),
            port: e.name.clone(),
            baud: e.baud,
            connected: e.is_connected(),
            transport: None,
            client_count: e
                .script_deps
                .as_ref()
                .map(|d| d.attached_clients.load(Ordering::SeqCst))
                .unwrap_or(0),
            folder: e.folder.get().cloned(),
        })
        .collect()
}

/// Broadcast the current session list to every window.
///
/// The frontend keeps its own session list, so without this a session created
/// or closed outside that window — by the CLI, the MCP server, or a sibling
/// window — stays invisible until a reload (gh #178). Emitting the whole list
/// rather than a delta keeps the frontend a pure mirror and avoids ordering
/// races between concurrent create/close paths.
fn emit_sessions_changed(app: &AppHandle, sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>) {
    let mut list = session_list_snapshot(sessions);
    // Modbus sessions live in their own registries (gh #191) but ride the same
    // event. The frontend replaces its whole list from this payload, so leaving
    // them out would make every Modbus entry vanish from the sidebar whenever a
    // serial session is created or closed. Pulled off the AppHandle rather than
    // threaded through every caller — the helpers below only carry `sessions`.
    if let Some(state) = app.try_state::<AppState>() {
        list.extend(modbus_session_rows(
            &state.modbus_clients,
            &state.modbus_servers,
        ));
    }
    let _ = app.emit("sessions-changed", list);
}

/// Global application state — sessions map + global settings
struct AppState {
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    /// Default session for clients that name none (the CLI and other users of
    /// the control socket). Never decides where a GUI command goes: see
    /// `resolve_session_id` (gh #357).
    active_session_id: Arc<Mutex<Option<String>>>,
    /// The terminal session the window shows, or `None` when it shows
    /// something without one (home screen, Modbus, router). Only the window
    /// sets it, through `select_session`.
    window_session_id: Arc<Mutex<Option<String>>>,
    // Global settings (not per-session)
    line_ending: Arc<Mutex<LineEnding>>,
    local_echo: Arc<AtomicBool>,
    font_size: Arc<AtomicU32>,
    scrollback: Arc<AtomicU32>,
    macro_store: Arc<Mutex<MacroStore>>,
    profile_store: Arc<Mutex<ProfileStore>>,
    /// The saved settings.
    settings_store: Arc<Mutex<SettingsStore>>,
    /// The settings the app runs with. They differ from the saved ones only
    /// after a save failed: the change still holds until the app closes, as the
    /// error says (gh #356), while the store stays what the file is (gh #384).
    settings: Arc<Mutex<settings::AppSettings>>,
    /// Config files that could not be read, or not all of them, at startup.
    config_problems: Vec<Problem>,
    /// JSON plugin decoder definitions loaded from disk at startup. Copied
    /// into each new session's DecoderEngine via `SessionEntry::apply_json_plugins`.
    json_plugin_defs: Arc<Mutex<Vec<JSONDecoderDefinition>>>,
    /// Protocol Dictionary definitions (incl. migrated legacy AT dictionaries).
    protocol_dict_defs: Arc<Mutex<Vec<ProtocolDictionaryDefinition>>>,
    /// Latest progress snapshot of the active file transfer (queried by
    /// `transfer_status`; also emitted live via the `transfer-progress` event).
    transfer_progress: Arc<Mutex<TransferProgress>>,
    /// Set by `transfer_cancel` to abort an in-flight transfer. The per-session
    /// diversion buffer + active flag live on the `SessionEntry`.
    transfer_cancel: Arc<AtomicBool>,
    router_engine: Arc<Mutex<RouterEngine>>,
    /// Live Modbus client sessions keyed by session id.
    modbus_clients: Arc<Mutex<HashMap<String, ModbusSessionEntry>>>,
    /// Live Modbus server (simulator) sessions keyed by server id.
    modbus_servers: Arc<Mutex<HashMap<String, ModbusServerEntry>>>,
    /// Persisted Modbus device profiles.
    modbus_profile_store: Arc<Mutex<ModbusProfileStore>>,
    /// In-flight Python script runs, keyed by run_id. Entries are removed when
    /// the run finishes. `script_stop` signals the cancel flag and (for single
    /// runs) sends SIGTERM/SIGKILL to the python process via `pid`.
    active_scripts: Arc<Mutex<HashMap<String, ActiveScriptRun>>>,
    /// Sessions in *other* processes we are currently streaming from (gh #226).
    /// Unlike a discovery `ping`, a subscriber counts as a driving client on
    /// the far side, so this is scoped to what the user is actually looking at.
    external_follows: Arc<external_follow::FollowRegistry>,
}

impl AppState {
    /// [`Self::load`] from the files that belong to this app.
    fn load_from_config_dir() -> Self {
        // The e2e suite sets this, so that each spec starts from defaults and
        // no run touches the settings of the person running it.
        let settings_path = config_dir::env_path("BOTHWIRE_SETTINGS_FILE")
            .unwrap_or_else(|| config_dir::config_path("settings.json"));
        Self::load(config_dir::config_path, settings_path)
    }

    /// The state at startup: nothing open yet, and what is in the config files.
    /// `path` gives the place of each by its name.
    fn load(path: impl Fn(&str) -> std::path::PathBuf, settings_path: std::path::PathBuf) -> Self {
        let settings_store = SettingsStore::load(settings_path);
        let profile_store = ProfileStore::load(path("profiles.json"));
        let macro_store = MacroStore::load(path("macros.json"));
        let modbus_profile_store = ModbusProfileStore::load(path("modbus-clients.json"));
        let config_problems = [
            settings_store.problem(),
            profile_store.problem(),
            macro_store.problem(),
            modbus_profile_store.problem(),
        ];
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            active_session_id: Arc::new(Mutex::new(None)),
            window_session_id: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            config_problems: config_problems.into_iter().flatten().cloned().collect(),
            macro_store: Arc::new(Mutex::new(macro_store)),
            profile_store: Arc::new(Mutex::new(profile_store)),
            settings: Arc::new(Mutex::new(settings_store.get())),
            settings_store: Arc::new(Mutex::new(settings_store)),
            json_plugin_defs: Arc::new(Mutex::new(Vec::new())),
            protocol_dict_defs: Arc::new(Mutex::new(Vec::new())),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            router_engine: Arc::new(Mutex::new(RouterEngine::new())),
            modbus_clients: Arc::new(Mutex::new(HashMap::new())),
            modbus_servers: Arc::new(Mutex::new(HashMap::new())),
            modbus_profile_store: Arc::new(Mutex::new(modbus_profile_store)),
            active_scripts: Arc::new(Mutex::new(HashMap::new())),
            external_follows: Arc::new(external_follow::FollowRegistry::new()),
        }
    }
}

/// Tracks one active Python script or batch so `script_stop` can reach it.
/// `pid` is 0 when no python child is currently live (between scripts in a
/// batch, or after the run finished). `cancel` is set by `script_stop` to
/// prevent a batch from advancing to the next script.
struct ActiveScriptRun {
    pid: Arc<std::sync::atomic::AtomicI32>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

/// Resolve the session a command is for. Without an id there has to be exactly
/// one session: guessing between several is how input typed into one terminal
/// reached another device (gh #357).
fn resolve_session_id(state: &AppState, session_id: Option<String>) -> Result<String, String> {
    if let Some(id) = session_id {
        return Ok(id);
    }
    let sessions = state.sessions.lock().unwrap();
    match sessions.len() {
        0 => Err("No active session".to_string()),
        1 => Ok(sessions.keys().next().unwrap().clone()),
        n => {
            let mut open: Vec<String> = sessions
                .values()
                .map(|e| format!("{} ({})", e.id, e.name))
                .collect();
            open.sort();
            Err(format!(
                "{} sessions are open and the command names none of them: {}",
                n,
                open.join(", ")
            ))
        }
    }
}

// ===========================================================================
// Serial-port ownership across the two session registries (gh #191)
//
// Regular sessions live in `AppState.sessions`; Modbus client sessions live in
// the parallel `AppState.modbus_clients`. Both can hold a serial port open, so
// without a cross-registry check the second opener only ever saw a raw OS
// "Resource busy" — with no hint that Bothwire itself is the holder. These
// helpers collect the live holders of a port from both maps so `connect` and
// `modbus_connect` can refuse with an error that names the existing session.
// ===========================================================================

/// Shape of the map that holds regular (serial/PTY) sessions.
type SessionsMap = Arc<Mutex<HashMap<String, SessionEntry>>>;

/// A live holder of a serial port.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PortHolder {
    /// Human-readable registry label used in the error message.
    kind: &'static str,
    id: String,
    name: String,
    port: String,
}

/// Serial ports currently held by regular sessions. PTY (shell/SSH) sessions
/// hold no serial port and are skipped, and so does a session whose port has
/// dropped: its handle is closed (gh #302), so it must not keep the user from
/// opening the port again (gh #360).
fn session_port_holders(sessions: &SessionsMap) -> Vec<PortHolder> {
    sessions
        .lock()
        .unwrap()
        .values()
        .filter(|e| matches!(e.backend, SessionBackend::Serial(_)) && e.is_connected())
        .map(|e| PortHolder {
            kind: "session",
            id: e.id.clone(),
            name: e.name.clone(),
            port: e.name.clone(),
        })
        .collect()
}

/// Serial ports currently held by Modbus client sessions. TCP transports hold
/// no serial port and are skipped.
fn modbus_port_holders(clients: &ModbusSessionsMap) -> Vec<PortHolder> {
    clients
        .lock()
        .unwrap()
        .values()
        .filter(|e| {
            matches!(
                e.config.transport_type,
                ModbusTransportType::SerialRtu | ModbusTransportType::SerialAscii
            ) && !e.config.serial_port.is_empty()
        })
        .map(|e| PortHolder {
            kind: "Modbus session",
            id: e.id.clone(),
            name: e.name.clone(),
            port: e.config.serial_port.clone(),
        })
        .collect()
}

/// Find the holder of `port`, if any.
fn find_port_holder<'a>(port: &str, holders: &'a [PortHolder]) -> Option<&'a PortHolder> {
    holders.iter().find(|h| h.port == port)
}

/// Build the user-facing "this port is already open in Bothwire" error, naming
/// the session that holds it. Returns `None` when the port is free.
fn port_conflict_error(port: &str, holders: &[PortHolder]) -> Option<String> {
    find_port_holder(port, holders).map(|h| {
        format!(
            "Port {} is already open in Bothwire — held by {} \"{}\" ({}). \
             Close that session first, or pick another port.",
            port, h.kind, h.name, h.id
        )
    })
}

/// Refuse to open `port` when either registry already holds it.
fn ensure_port_available(
    port: &str,
    sessions: &SessionsMap,
    modbus_clients: &ModbusSessionsMap,
) -> Result<(), String> {
    release_dead_ports_at(port, sessions);
    let mut holders = session_port_holders(sessions);
    holders.extend(modbus_port_holders(modbus_clients));
    match port_conflict_error(port, &holders) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Apply line ending translation to raw data for display
fn translate_line_ending(data: &[u8], mode: LineEnding) -> Vec<u8> {
    match mode {
        LineEnding::Raw => data.to_vec(),
        LineEnding::CrToLfCr => {
            let mut out = Vec::with_capacity(data.len() * 2);
            for &b in data {
                if b == b'\r' {
                    out.push(b'\r');
                    out.push(b'\n');
                } else if b == b'\n' {
                    if out.last() != Some(&b'\n') {
                        out.push(b'\n');
                    }
                } else {
                    out.push(b);
                }
            }
            out
        }
        LineEnding::CrToLf => data
            .iter()
            .map(|&b| if b == b'\r' { b'\n' } else { b })
            .collect(),
        LineEnding::LfToCrLf => {
            let mut out = Vec::with_capacity(data.len() * 2);
            for &b in data {
                if b == b'\n' {
                    out.push(b'\r');
                    out.push(b'\n');
                } else {
                    out.push(b);
                }
            }
            out
        }
    }
}

/// Create a new serial session from plain `Arc` handles (no `State<AppState>`
/// requirement). Shared by the `connect` Tauri command and the
/// `AppControlServer` `create_session` handler so agent-driven creation
/// produces the same side effects (reader thread, ScriptServer, status
/// poller, `serial-rx` / `session-status` events) the GUI creation does.
#[allow(clippy::too_many_arguments)] // shared by the GUI command and the socket callback
fn create_serial_session_impl(
    params: app_control_server::CreateSerialParams,
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    line_ending: &Arc<Mutex<LineEnding>>,
    json_plugin_defs: &Arc<Mutex<Vec<JSONDecoderDefinition>>>,
    protocol_dict_defs: &Arc<Mutex<Vec<ProtocolDictionaryDefinition>>>,
    modbus_clients: &ModbusSessionsMap,
    app: &AppHandle,
    auto_reconnect_default: bool,
) -> Result<String, String> {
    let config = SerialConfig {
        baud_rate: params.baud,
        data_bits: params.data_bits,
        stop_bits: params.stop_bits,
        parity: params.parity,
        flow_control: params.flow_control,
    };

    // Refuse before touching the device when another session (regular or
    // Modbus) already holds this port — gh #191.
    ensure_port_available(&params.port, sessions, modbus_clients)?;

    let serial = SerialSession::open(&params.port, &config).map_err(|e| {
        // "Device or resource busy" doesn't say *who* — ask around and name the
        // holder, including a pid to go stop it (gh #219).
        let owned: std::collections::HashSet<String> =
            sessions.lock().unwrap().keys().cloned().collect();
        discovery::explain_open_failure(&params.port, &e, &owned)
    })?;
    let session_id = uuid::Uuid::new_v4().to_string();

    let mut entry = SessionEntry::new(session_id.clone(), params.port.clone(), params.baud, serial);
    entry.apply_json_plugins(&json_plugin_defs.lock().unwrap());
    entry.apply_protocol_dictionaries(&protocol_dict_defs.lock().unwrap());

    let receive_buffer = Arc::new(ReceiveBuffer::new());
    entry.receive_buffer = Some(receive_buffer.clone());

    let (coalescer, reader) = session_reader(
        sessions.clone(),
        &session_id,
        line_ending.clone(),
        app,
        receive_buffer.clone(),
    );
    entry.rx_coalescer = Some(coalescer);
    // Seed from the persisted default so a user who always wants reconnect
    // doesn't have to toggle it per session (gh #183).
    entry
        .auto_reconnect
        .store(auto_reconnect_default, Ordering::Relaxed);

    {
        let mut script_server = ScriptServer::new(&session_id);
        let app_for_sink = app.clone();
        let event_sink: Arc<script_server::EventSink> = Arc::new(move |name, payload| {
            let _ = app_for_sink.emit(name, payload);
        });
        // Let a client end this session gracefully (gh #220). Mirrors the
        // socket `close_session` path: take the entry out of the map, drop the
        // lock, *then* shut it down — `shutdown()` joins threads and would
        // deadlock any concurrent socket command still waiting on the map.
        let shutdown_sessions = sessions.clone();
        let shutdown_id = session_id.clone();
        let shutdown_app = app.clone();
        let shutdown: Arc<script_server::ShutdownHook> = Arc::new(move || {
            close_session_in_registry(&shutdown_sessions, &shutdown_id)?;
            emit_sessions_changed(&shutdown_app, &shutdown_sessions);
            Ok(())
        });
        let deps = build_script_deps(&entry, receive_buffer, event_sink, shutdown);
        entry.script_deps = Some(deps.clone());
        script_server.start(deps);
        log::info!("ScriptServer started at {}", script_server.socket_path());
        entry.script_server = Some(script_server);
    }

    register_and_start_reader(sessions, entry, reader);

    log::info!(
        "Connected to {} at {} baud (session {})",
        params.port,
        params.baud,
        session_id
    );

    start_status_poller(
        app.clone(),
        sessions.clone(),
        session_id.clone(),
        line_ending.clone(),
    );
    // Both the GUI `connect` command and the socket `create_session` handler
    // land here, so one emit covers agent-driven creation too (gh #178).
    emit_sessions_changed(app, sessions);

    Ok(session_id)
}

/// Take `session_id` out of the registry and shut it down.
///
/// Split out of the `shutdown` hook so it can be tested without a Tauri
/// `AppHandle`, and shaped like the socket `close_session` path for the same
/// reason it is: remove under the lock, **drop the lock**, then `shutdown()` —
/// which joins threads and would deadlock any concurrent socket command still
/// waiting on the map.
fn close_session_in_registry(sessions: &SessionsMap, session_id: &str) -> Result<(), String> {
    let removed = sessions.lock().unwrap().remove(session_id);
    match removed {
        Some(mut entry) => {
            entry.shutdown();
            Ok(())
        }
        None => Err(format!("Session {} is already closed", session_id)),
    }
}

/// Build the `ScriptDeps` a session's `ScriptServer` runs on.
///
/// Every handle here is the session's **own** — the same port the GUI writes
/// through, the same hex store the hex pane renders, the same decoder engine
/// and logger. Until gh #222 these were freshly-allocated placeholders, so the
/// per-session socket answered about nothing: `send` returned "No serial
/// connection", `session_info` reported `connected: false`, `hex_dump` was
/// always empty, and a `subscribe` never fired. Which is to say `bothwire send`,
/// `bothwire hex dump`, `bothwire follow` and every equivalent MCP tool silently
/// did nothing against a GUI-owned session.
///
/// Panics if `entry` is not serial-backed; only serial sessions get a
/// `ScriptServer` (the scripting protocol is serial-shaped — modem signals,
/// baud config, break).
fn build_script_deps(
    entry: &SessionEntry,
    receive_buffer: Arc<ReceiveBuffer>,
    event_sink: Arc<script_server::EventSink>,
    shutdown: Arc<script_server::ShutdownHook>,
) -> Arc<ScriptDeps> {
    Arc::new(ScriptDeps {
        session: entry
            .serial_handle()
            .expect("ScriptServer requires a serial-backed session"),
        hex_store: entry.hex_store.clone(),
        decoder_engine: entry.decoder_engine.clone(),
        receive_buffer,
        logger: entry.logger.clone(),
        // The reader reaches this back through `entry.script_deps` on every
        // chunk (see `make_reader_callback`), so a `subscribe` on the `rx`
        // channel streams the session's real traffic.
        rx_observers: Arc::new(RxObservers::new()),
        script_log_observers: Arc::new(RxObservers::new()),
        event_sink,
        breakpoint_gate: Arc::new(BreakpointGate::new()),
        step_gate: Arc::new(StepGate::new()),
        current_run_id: Arc::new(Mutex::new(None)),
        shutdown,
        // GUI-hosted: never expose a killable pid to `serial_close`.
        host_pid: None,
        activity: Arc::new(crate::activity::ActivityLog::new()),
        attached_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    })
}

/// Create a new shell (local PTY) session from plain `Arc` handles. Same
/// sharing rationale as `create_serial_session_impl`.
fn create_shell_session_impl(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    line_ending: &Arc<Mutex<LineEnding>>,
    json_plugin_defs: &Arc<Mutex<Vec<JSONDecoderDefinition>>>,
    protocol_dict_defs: &Arc<Mutex<Vec<ProtocolDictionaryDefinition>>>,
    app: &AppHandle,
) -> Result<String, String> {
    let pty = PtySession::open_shell()?;
    let session_id = uuid::Uuid::new_v4().to_string();

    let mut entry = SessionEntry::new_pty(
        session_id.clone(),
        "shell".to_string(),
        "Local Shell".to_string(),
        pty,
    );
    entry.apply_json_plugins(&json_plugin_defs.lock().unwrap());
    entry.apply_protocol_dictionaries(&protocol_dict_defs.lock().unwrap());

    let receive_buffer = Arc::new(ReceiveBuffer::new());
    entry.receive_buffer = Some(receive_buffer.clone());

    let (coalescer, reader) = session_reader(
        sessions.clone(),
        &session_id,
        line_ending.clone(),
        app,
        receive_buffer,
    );
    entry.rx_coalescer = Some(coalescer);

    // Elsewhere a process cannot be asked for its folder.
    let look = cfg!(any(target_os = "macos", target_os = "linux")).then(|| {
        let (app, changed) = (app.clone(), sessions.clone());
        follow_shell_folder(
            sessions.clone(),
            session_id.clone(),
            Arc::new(move || emit_sessions_changed(&app, &changed)),
        )
    });
    register_and_start_reader(sessions, entry, move |data: &[u8]| {
        reader(data);
        if let Some(look) = &look {
            look();
        }
    });

    log::info!("Opened local shell (session {})", session_id);
    start_status_poller(
        app.clone(),
        sessions.clone(),
        session_id.clone(),
        line_ending.clone(),
    );
    emit_sessions_changed(app, sessions);

    Ok(session_id)
}

/// Keep up with the folder a local shell is in (gh #445). The returned function
/// says that the shell printed something. `changed` is called when the folder is
/// another one, without the lock on the sessions.
fn follow_shell_folder(
    sessions: SessionsMap,
    session_id: String,
    changed: app_control_server::NotifySessionsChangedFn,
) -> impl Fn() + Send + 'static {
    shell_folder::after_output(move || {
        let moved = sessions
            .lock()
            .unwrap()
            .get_mut(&session_id)
            .is_some_and(SessionEntry::look_at_folder);
        if moved {
            changed();
        }
    })
}

/// Build what a session's background reader needs: the RX callback, for
/// [`register_and_start_reader`], and the coalescer it feeds.
///
/// The [`RxCoalescer`] batches terminal RX text into one `serial-rx`
/// event per display frame (~60 FPS) instead of one event per read chunk. At
/// high baud the read thread delivers many chunks per second; emitting an event
/// per chunk floods the backend→frontend IPC channel and is the dominant
/// terminal display-latency cost. The returned coalescer must be stored on the
/// `SessionEntry` so its flush thread lives for the session's lifetime and is
/// stopped (with a final drain flush) on shutdown.
///
/// The hex store, decoder engine, logger, and scripting receive buffer are still
/// fed synchronously per chunk — they have their own batching/polling — so no
/// recorded data is delayed or dropped.
fn session_reader(
    sessions_arc: Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    line_ending: Arc<Mutex<LineEnding>>,
    app: &AppHandle,
    recv_buf: Arc<ReceiveBuffer>,
) -> (RxCoalescer, impl Fn(&[u8]) + Send + 'static) {
    // Coalescer: accumulate translated terminal text and emit it batched.
    let app_rx = app.clone();
    let session_id_for_emit = session_id.to_string();
    let coalescer = RxCoalescer::start(DEFAULT_FLUSH_INTERVAL, move |batch| {
        let _ = app_rx.emit(
            "serial-rx",
            serde_json::json!({
                "sessionId": session_id_for_emit,
                "data": batch,
            }),
        );
    });

    let reader = make_reader_callback(
        sessions_arc,
        session_id,
        line_ending,
        recv_buf,
        coalescer.pusher(),
    );

    (coalescer, reader)
}

/// Put a session in the registry, then start reading its port.
///
/// In that order because the reader looks its session up in the registry for
/// every chunk: bytes read before the insert reached the terminal but not the
/// hex view, decoders or log, which for a device that talks as the port opens
/// is the start of its boot log (gh #358).
fn register_and_start_reader(
    sessions: &SessionsMap,
    entry: SessionEntry,
    reader: impl Fn(&[u8]) + Send + 'static,
) {
    let mut sessions = sessions.lock().unwrap();
    let entry = sessions.entry(entry.id.clone()).or_insert(entry);
    match &entry.backend {
        SessionBackend::Serial(_) => {
            entry.with_serial(|s| s.start_reader(reader));
        }
        SessionBackend::Pty(pty) => pty.start_reader(reader),
    }
}

/// Build the RX callback that fans incoming bytes out to the session's
/// subsystems.
///
/// Split out of `session_reader` so auto-reconnect can attach an
/// identically-wired reader to a *reopened* port without rebuilding the
/// coalescer or the rest of the session (gh #183). The callback resolves the
/// session by id on every chunk rather than capturing anything from the
/// backend, which is why swapping the port underneath it is safe.
fn make_reader_callback(
    sessions_arc: Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    line_ending: Arc<Mutex<LineEnding>>,
    recv_buf: Arc<ReceiveBuffer>,
    pusher: rx_coalescer::RxPusher,
) -> impl Fn(&[u8]) + Send + 'static {
    let session_id_for_reader = session_id.to_string();
    // A UTF-8 character can end one read and finish in the next; the terminal
    // must see it whole, not as two U+FFFD (gh #332). Same carry as
    // `ReceiveBuffer::feed`, kept per reader, i.e. per session.
    let utf8_tail: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    move |data: &[u8]| {
        // While a file transfer owns this session, the protocol engine needs the
        // raw byte stream exclusively: divert RX into the transfer buffer and
        // suppress the normal terminal/hex/decoder/script feed so control bytes
        // (ACK/NAK/CRC frames) don't pollute those views or starve the engine.
        let mut diverted = false;
        // Subscribed socket clients (`bothwire follow`, MCP `follow_*`) are fed
        // *outside* the sessions lock, so that they cannot stall every other
        // session's RX path (gh #222).
        let mut observers = None;
        // Feed raw bytes into per-session hex store, decoder engine, logger, and receive buffer
        if let Ok(mut sessions) = sessions_arc.lock() {
            if let Some(entry) = sessions.get_mut(&session_id_for_reader) {
                if entry.transfer_active.load(Ordering::Relaxed) {
                    entry.transfer_rx_buffer.lock().unwrap().extend(data);
                    diverted = true;
                } else {
                    entry.logger.lock().unwrap().log(data);
                    entry.hex_store.lock().unwrap().append_rx(data);
                    entry
                        .decoder_engine
                        .lock()
                        .unwrap()
                        .process(data, Direction::Rx);
                    observers = entry.script_deps.as_ref().map(|d| d.rx_observers.clone());
                }
            }
        }
        if diverted {
            // The transfer owns these bytes; a half character held from
            // before it started belongs to no text that follows.
            utf8_tail.lock().unwrap().clear();
            return;
        }
        if let Some(observers) = observers {
            observers.dispatch(data);
        }
        recv_buf.feed(data);

        let mode = *line_ending.lock().unwrap();
        let output = translate_line_ending(data, mode);
        let text = script_server::decode_utf8_carrying(&mut utf8_tail.lock().unwrap(), &output);
        // Append to the coalescer instead of emitting per chunk.
        if !text.is_empty() {
            pusher.push(&text);
        }
    }
}

/// Close the handle of a serial port that has dropped, keeping the session.
///
/// A dead handle is not harmless. While it is open the kernel cannot reuse the
/// tty's minor number, so a device that re-enumerates comes back under a *new*
/// name — `/dev/ttyACM1` returns as `/dev/ttyACM2` — and the old path never
/// reappears. The reconnect loop then waits forever for a node its own process
/// is keeping away, and with auto-reconnect off the user's next manual connect
/// finds the port has moved (gh #302). So this happens on every drop, whether
/// or not the session will reconnect.
///
/// The `SerialSession` stays in its slot: its config is what a reconnect
/// reopens with, and `is_connected()` is already false.
///
/// Does nothing to a live port. The caller saw the drop a moment ago, and the
/// Reconnect button may have put a fresh port in the slot since; the check and
/// the close happen under the slot's lock, which a swap needs too.
fn release_dead_port(sessions_arc: &Arc<Mutex<HashMap<String, SessionEntry>>>, session_id: &str) {
    // Clone the handle out first: `close()` joins the reader thread, and that
    // is not something to do while holding the lock every session shares.
    let handle = sessions_arc
        .lock()
        .unwrap()
        .get(session_id)
        .and_then(|e| e.serial_handle());
    if let Some(handle) = handle {
        if let Some(serial) = handle.lock().unwrap().as_ref() {
            if !serial.is_connected() {
                serial.close();
            }
        }
    }
}

/// Close any handle a dropped session still has on `port`. The status poller
/// does this too, but it looks once a second, and someone opening the port
/// inside that second would be refused by our own leftover (gh #360).
fn release_dead_ports_at(port: &str, sessions: &SessionsMap) {
    let dead: Vec<String> = sessions
        .lock()
        .unwrap()
        .values()
        .filter(|e| e.serial_handle().is_some() && e.name == port && !e.is_connected())
        .map(|e| e.id.clone())
        .collect();
    for id in dead {
        release_dead_port(sessions, &id);
    }
}

/// Watches one session's port: reports its status, notices when it drops, and
/// puts it back (gh #183, #302, #360).
///
/// Holds plain handles rather than an `AppHandle` so tests can run the whole
/// drop-and-return cycle and look at what it emitted.
#[derive(Clone)]
struct SessionWatch {
    sessions: SessionsMap,
    modbus_clients: ModbusSessionsMap,
    line_ending: Arc<Mutex<LineEnding>>,
    emit: Arc<script_server::EventSink>,
    sessions_changed: app_control_server::NotifySessionsChangedFn,
    list_ports: Arc<dyn Fn() -> Result<Vec<PortInfo>, String> + Send + Sync>,
}

impl SessionWatch {
    fn new(app: &AppHandle, sessions: SessionsMap, line_ending: Arc<Mutex<LineEnding>>) -> Self {
        let modbus_clients = app
            .try_state::<AppState>()
            .map(|s| s.modbus_clients.clone())
            .unwrap_or_default();
        let emit_app = app.clone();
        let list_app = app.clone();
        let list_sessions = sessions.clone();
        Self {
            sessions,
            modbus_clients,
            line_ending,
            emit: Arc::new(move |name, payload| {
                let _ = emit_app.emit(name, payload);
            }),
            sessions_changed: Arc::new(move || emit_sessions_changed(&list_app, &list_sessions)),
            list_ports: Arc::new(available_ports),
        }
    }

    /// Emit `session-status`. Returns whether the session is connected, or
    /// `None` once it has left the registry.
    fn emit_status(&self, session_id: &str) -> Option<bool> {
        let (connected, payload) = {
            let sessions = self.sessions.lock().unwrap();
            let e = sessions.get(session_id)?;
            let connected = e.is_connected();
            let attempt = e.reconnect_attempt.load(Ordering::Relaxed);
            let times = e.port_link.times();
            let payload = serde_json::json!({
                "sessionId": session_id,
                "connected": connected,
                "port": e.name,
                "bytes_sent": e.bytes_sent(),
                "bytes_received": e.bytes_received(),
                // Display-only bytes shed under terminal back-pressure
                // (0 unless the emit path stalled at extreme baud).
                "display_dropped_bytes":
                    e.rx_coalescer.as_ref().map(|c| c.dropped_bytes()).unwrap_or(0),
                "reconnecting": !connected && attempt > 0,
                "reconnect_attempt": attempt,
                "lost_at": times.lost_at,
                "returned_at": times.returned_at,
                // Another client can start or stop the log.
                "logging": e.logger.lock().unwrap().is_active(),
            });
            (connected, payload)
        };
        (self.emit)("session-status", payload);
        Some(connected)
    }

    /// Poll the session once a second until it is closed.
    fn run(&self, session_id: &str) {
        self.remember_identity(session_id);
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let state = self
                .sessions
                .lock()
                .unwrap()
                .get(session_id)
                .map(|e| (e.is_connected(), e.serial_handle().is_some()));
            match state {
                None => return, // Session was removed
                Some((true, _)) => {
                    self.emit_status(session_id);
                }
                // A shell that has exited doesn't come back.
                Some((false, false)) => {
                    self.emit_status(session_id);
                    return;
                }
                Some((false, true)) => {
                    if !self.wait_for_return(session_id) {
                        return;
                    }
                }
            }
        }
    }

    /// Read the device's identity while it is attached: after a drop there is
    /// nothing left to read it from (gh #302).
    fn remember_identity(&self, session_id: &str) {
        let session = self
            .sessions
            .lock()
            .unwrap()
            .get(session_id)
            .filter(|e| e.serial_handle().is_some())
            .map(|e| (e.name.clone(), e.port_link.clone()));
        if let Some((port, link)) = session {
            let ports = (self.list_ports)().unwrap_or_default();
            *link.identity.lock().unwrap() = reconnect::identity_of(&port, &ports);
        }
    }

    /// Let go of a port that has dropped and tell the user, once per drop.
    fn note_drop(&self, session_id: &str) {
        release_dead_port(&self.sessions, session_id);
        let now = activity::now_ms();
        let first = {
            let sessions = self.sessions.lock().unwrap();
            let Some(entry) = sessions.get(session_id) else {
                return;
            };
            if entry.is_connected() {
                return; // Put back by hand since the caller looked.
            }
            let first = entry.port_link.mark_lost(now);
            if first {
                note_in_terminal(entry, &format!("{} disconnected", entry.name), now);
            }
            first
        };
        if first {
            log::info!("Session {} lost its port", session_id);
            self.emit_status(session_id);
        }
    }

    /// Stay with a session whose port has dropped until it is back (true) or
    /// the session is closed (false).
    ///
    /// The thread stays for as long as the session does, retrying only while
    /// auto-reconnect is on. It used to exit when the setting was off at the
    /// moment of the drop, so turning it on afterwards did nothing (gh #360).
    fn wait_for_return(&self, session_id: &str) -> bool {
        let mut attempt: u32 = 0;
        let mut due: Option<std::time::Instant> = None;
        loop {
            let Some((connected, auto, counter)) =
                self.sessions.lock().unwrap().get(session_id).map(|e| {
                    (
                        e.is_connected(),
                        e.auto_reconnect.load(Ordering::Relaxed),
                        e.reconnect_attempt.clone(),
                    )
                })
            else {
                return false;
            };
            if connected {
                return true; // Put back by hand.
            }
            self.note_drop(session_id);

            if !auto {
                if attempt > 0 {
                    attempt = 0;
                    due = None;
                    counter.store(0, Ordering::Relaxed);
                    self.emit_status(session_id);
                }
            } else if let Some(at) = due {
                if std::time::Instant::now() >= at {
                    due = None;
                    match self.reopen(session_id) {
                        Ok(port) => {
                            log::info!("Reconnected to {} after {} attempt(s)", port, attempt);
                            return true;
                        }
                        Err(e) => log::debug!("Reconnect attempt {} failed: {}", attempt, e),
                    }
                }
            } else {
                attempt = attempt.saturating_add(1);
                counter.store(attempt, Ordering::Relaxed);
                due = Some(std::time::Instant::now() + reconnect::backoff_delay(attempt));
                self.emit_status(session_id);
            }
            // Short slices, so the toggle, the Reconnect button and closing the
            // session all take effect promptly rather than after a 10 s nap.
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Try once to reopen a dropped port in place. Returns the port it is on.
    ///
    /// "In place" is the point: the reopened port is swapped into the
    /// *existing* `SessionEntry`, so the session id, hex store, decoder engine,
    /// logger, scrollback and any attached script/MCP clients all survive a USB
    /// re-enumeration.
    fn reopen(&self, session_id: &str) -> Result<String, String> {
        let link = {
            let sessions = self.sessions.lock().unwrap();
            let entry = sessions.get(session_id).ok_or("Session not found")?;
            entry.port_link.clone()
        };
        let _one_at_a_time = link.reopening.lock().unwrap();

        let (port, config, recv_buf, pusher) = {
            let sessions = self.sessions.lock().unwrap();
            let entry = sessions.get(session_id).ok_or("Session not found")?;
            if entry.is_connected() {
                return Ok(entry.name.clone());
            }
            let config = entry
                .with_serial(|s| s.config())
                .ok_or("Only serial sessions can be reconnected")?;
            let pusher = entry.rx_coalescer.as_ref().map(|c| c.pusher());
            (
                entry.name.clone(),
                config,
                entry.receive_buffer.clone().ok_or("Session is closing")?,
                pusher.ok_or("Session is closing")?,
            )
        };
        self.note_drop(session_id);

        let identity = link.identity.lock().unwrap().clone();
        let target = match &identity {
            None => port.clone(),
            Some(_) => {
                reconnect::resolve_reopen_path(&port, identity.as_ref(), &(self.list_ports)()?)
                    .ok_or_else(|| {
                        format!(
                            "The device that was on {port} is not attached. \
                             To use another device, open a new connection."
                        )
                    })?
            }
        };
        // Someone may have opened a new session on it in the meantime.
        ensure_port_available(&target, &self.sessions, &self.modbus_clients)?;
        let mut serial = SerialSession::open(&target, &config).map_err(|e| {
            let owned = self.sessions.lock().unwrap().keys().cloned().collect();
            discovery::explain_open_failure(&target, &e, &owned)
        })?;

        // Attach a reader wired exactly like the original before publishing the
        // port, so no bytes are missed between swap and reader start.
        serial.start_reader(make_reader_callback(
            self.sessions.clone(),
            session_id,
            self.line_ending.clone(),
            recv_buf,
            pusher,
        ));

        {
            let mut sessions = self.sessions.lock().unwrap();
            // Closed while we were reopening: drop the port we just opened.
            let entry = sessions.get_mut(session_id).ok_or("Session not found")?;
            // Swap the reopened port *into the existing shared slot* rather
            // than replacing the backend: the session's ScriptServer holds that
            // same handle, so replacing it would leave every socket client
            // talking to the dead port (gh #222).
            let shared = entry
                .serial_handle()
                .ok_or("Only serial sessions can be reconnected")?;
            serial.in_transfer = entry.transfer_active.clone();
            *shared.lock().unwrap() = Some(serial);
            entry.reconnect_attempt.store(0, Ordering::Relaxed);
            // The session's name *is* its port: the status bar shows it and
            // `ensure_port_available` matches on it. Left at the old path it
            // would name a node this session no longer holds.
            entry.name = target.clone();
            let now = activity::now_ms();
            entry.port_link.mark_returned(now);
            note_in_terminal(entry, &format!("reconnected to {}", target), now);
        }
        self.emit_status(session_id);
        (self.sessions_changed)();
        Ok(target)
    }
}

/// Write a line of our own into the session's terminal. Terminal only: the hex
/// view, the log and scripts see just what the device sent.
fn note_in_terminal(entry: &SessionEntry, text: &str, at_ms: u64) {
    let time = chrono::DateTime::from_timestamp_millis(at_ms as i64)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%H:%M:%S");
    if let Some(coalescer) = &entry.rx_coalescer {
        coalescer.pusher().push(&format!(
            "\r\n\x1b[0;33m--- {text} at {time} ---\x1b[0m\r\n"
        ));
    }
}

/// Start status polling thread for a session.
fn start_status_poller(
    app: AppHandle,
    sessions_arc: Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: String,
    line_ending: Arc<Mutex<LineEnding>>,
) {
    let watch = SessionWatch::new(&app, sessions_arc, line_ending);
    std::thread::spawn(move || watch.run(&session_id));
}

#[tauri::command]
fn list_ports() -> Result<Vec<PortInfo>, String> {
    available_ports()
}

/// Enumerate FTDI MPSSE-capable bus adapters (SPI/I²C), which do not appear as
/// serial ports. Parallels [`list_ports`]; backs the connection sheet's
/// "Bus (SPI/I²C)" tab. Returns an empty list when no adapter is attached.
#[tauri::command]
fn list_bus_devices() -> Result<Vec<bus::BusDeviceInfo>, String> {
    bus::available_bus_devices().map_err(|e| e.to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri command: args mirror the frontend connect form
fn connect(
    port: String,
    baud: u32,
    data_bits: Option<u8>,
    stop_bits: Option<u8>,
    parity: Option<String>,
    flow_control: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<String, String> {
    let params = app_control_server::CreateSerialParams {
        port,
        baud,
        data_bits: data_bits.unwrap_or(8),
        stop_bits: stop_bits.unwrap_or(1),
        parity: parity.unwrap_or_else(|| "none".into()),
        flow_control: flow_control.unwrap_or_else(|| "none".into()),
    };
    let auto_reconnect_default = state.settings.lock().unwrap().auto_reconnect;
    create_serial_session_impl(
        params,
        &state.sessions,
        &state.line_ending,
        &state.json_plugin_defs,
        &state.protocol_dict_defs,
        &state.modbus_clients,
        &app,
        auto_reconnect_default,
    )
}

#[tauri::command]
fn connect_shell(state: State<AppState>, app: AppHandle) -> Result<String, String> {
    create_shell_session_impl(
        &state.sessions,
        &state.line_ending,
        &state.json_plugin_defs,
        &state.protocol_dict_defs,
        &app,
    )
}

#[tauri::command]
fn connect_ssh(
    host: String,
    port: Option<u16>,
    username: String,
    identity_file: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<String, String> {
    let ssh_port = port.unwrap_or(22);
    let pty = PtySession::open_ssh(&host, ssh_port, &username, identity_file.as_deref())?;

    let session_id = uuid::Uuid::new_v4().to_string();
    let display_name = format!("{}@{}", username, host);

    let mut entry = SessionEntry::new_pty(
        session_id.clone(),
        "ssh".to_string(),
        display_name.clone(),
        pty,
    );
    entry.apply_json_plugins(&state.json_plugin_defs.lock().unwrap());
    entry.apply_protocol_dictionaries(&state.protocol_dict_defs.lock().unwrap());

    let receive_buffer = Arc::new(ReceiveBuffer::new());
    entry.receive_buffer = Some(receive_buffer.clone());

    let (coalescer, reader) = session_reader(
        state.sessions.clone(),
        &session_id,
        state.line_ending.clone(),
        &app,
        receive_buffer,
    );
    entry.rx_coalescer = Some(coalescer);
    register_and_start_reader(&state.sessions, entry, reader);

    log::info!("SSH to {} (session {})", display_name, session_id);

    // Start status polling thread
    start_status_poller(
        app.clone(),
        state.sessions.clone(),
        session_id.clone(),
        state.line_ending.clone(),
    );
    emit_sessions_changed(&app, &state.sessions);

    Ok(session_id)
}

/// A session's terminal received OSC 7, which names a folder and the computer it
/// is on (gh #445).
#[tauri::command]
fn report_folder(
    session_id: String,
    host: String,
    path: String,
    state: State<AppState>,
    app: AppHandle,
) {
    let changed = state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&session_id)
        .is_some_and(|e| e.told_folder(&host, &path));
    if changed {
        emit_sessions_changed(&app, &state.sessions);
    }
}

#[tauri::command]
fn resize_terminal(
    cols: u16,
    rows: u16,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    match &entry.backend {
        SessionBackend::Pty(pty) => pty.resize(cols, rows),
        SessionBackend::Serial(_) => Ok(()), // No-op for serial sessions
    }
}

#[tauri::command]
fn disconnect(
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;

    // Remove entry from map and release lock BEFORE shutdown.
    // shutdown() can block (PTY reader thread join), and holding the
    // mutex would deadlock all other IPC commands that need sessions.
    let removed_entry = {
        let mut sessions = state.sessions.lock().unwrap();
        // Disconnecting means disconnecting: stop any retry loop before the
        // entry goes away, so it can't reopen the port we just closed (gh #183).
        if let Some(entry) = sessions.get(&sid) {
            entry.auto_reconnect.store(false, Ordering::Relaxed);
        }
        sessions.remove(&sid)
    };

    // Now shutdown outside the lock
    if let Some(mut entry) = removed_entry {
        entry.shutdown();
    } else {
        return Err(format!("Session not found: {}", sid));
    }

    app_control_server::clear_active_if(&state.active_session_id, &sid);

    emit_sessions_changed(&app, &state.sessions);

    Ok(())
}

/// Take the session's writer, hex store and decoders under the sessions-map lock, then
/// write after releasing it.
///
/// A serial write can wait up to its write timeout (5 s) for flow control
/// (gh #330), and every session's RX callback takes the sessions-map lock for
/// each chunk it receives; writing under the lock would stall RX on all of
/// them for that long. The hex store and the decoders get exactly the bytes that
/// went out, the partial ones included when the write fails part-way.
fn send_to_session(
    sessions: &Mutex<HashMap<String, SessionEntry>>,
    sid: &str,
    bytes: &[u8],
    not_found: &str,
) -> Result<(), String> {
    write_to_session(sessions, sid, bytes, not_found, false)
}

/// [`send_to_session`] for what the terminal sends: typing, but also its own
/// answers to the device, which are not a send to wait after (gh #408).
fn send_typed(
    sessions: &Mutex<HashMap<String, SessionEntry>>,
    sid: &str,
    bytes: &[u8],
) -> Result<(), String> {
    write_to_session(sessions, sid, bytes, "Session not found", true)
}

fn write_to_session(
    sessions: &Mutex<HashMap<String, SessionEntry>>,
    sid: &str,
    bytes: &[u8],
    not_found: &str,
    typed: bool,
) -> Result<(), String> {
    let (writer, hex_store, decoder_engine) = {
        let sessions = sessions.lock().unwrap();
        let entry = sessions.get(sid).ok_or(not_found)?;
        let writer = entry.writer()?;
        // Before the write: a quick device answers during it (gh #408).
        if let Some(buffer) = &entry.receive_buffer {
            if typed {
                buffer.note_typed(bytes);
            } else {
                buffer.note_send();
            }
        }
        (
            writer,
            entry.hex_store.clone(),
            entry.decoder_engine.clone(),
        )
    };
    writer.write_and_record_tx(&hex_store, &decoder_engine, bytes)
}

#[tauri::command]
fn send_data(
    data: String,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    send_typed(&state.sessions, &sid, data.as_bytes())
}

#[tauri::command]
fn send_hex(hex: String, session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;

    let bytes: Result<Vec<u8>, _> = hex
        .split_whitespace()
        .map(|h| u8::from_str_radix(h.trim_start_matches("0x"), 16))
        .collect();

    let bytes = bytes.map_err(|e| format!("Invalid hex: {}", e))?;

    send_to_session(&state.sessions, &sid, &bytes, "Session not found")
}

#[tauri::command]
fn modem_status(
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<serial::ModemStatus, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    match &entry.backend {
        SessionBackend::Serial(_) => entry
            .with_serial(|s| s.modem_status())
            .unwrap_or_else(|| Err("No serial connection".to_string())),
        SessionBackend::Pty(_) => Err("Modem signals not available for PTY sessions".to_string()),
    }
}

#[tauri::command]
fn set_dtr(level: bool, session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    match &entry.backend {
        SessionBackend::Serial(_) => entry
            .with_serial(|s| s.set_dtr(level))
            .unwrap_or_else(|| Err("No serial connection".to_string())),
        SessionBackend::Pty(_) => Err("DTR not available for PTY sessions".to_string()),
    }
}

#[tauri::command]
fn set_rts(level: bool, session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    match &entry.backend {
        SessionBackend::Serial(_) => entry
            .with_serial(|s| s.set_rts(level))
            .unwrap_or_else(|| Err("No serial connection".to_string())),
        SessionBackend::Pty(_) => Err("RTS not available for PTY sessions".to_string()),
    }
}

#[tauri::command]
fn send_break(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    match &entry.backend {
        SessionBackend::Serial(_) => entry
            .with_serial(|s| s.send_break())
            .unwrap_or_else(|| Err("No serial connection".to_string())),
        SessionBackend::Pty(_) => Err("Break not available for PTY sessions".to_string()),
    }
}

#[tauri::command]
fn session_status(
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<serde_json::Value, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    let mut result = serde_json::json!({
        "session_id": sid,
        "session_type": entry.session_type,
        "connected": entry.is_connected(),
        "name": entry.name,
        "port": entry.name,
        "bytes_sent": entry.bytes_sent(),
        "bytes_received": entry.bytes_received(),
        "lost_at": entry.port_link.times().lost_at,
        "returned_at": entry.port_link.times().returned_at,
    });
    if let Some(ref server) = entry.script_server {
        result["socket_path"] = serde_json::json!(server.socket_path());
    }
    Ok(result)
}

#[tauri::command]
fn list_sessions(state: State<AppState>) -> Vec<SessionInfoResponse> {
    let mut list = session_list_snapshot(&state.sessions);
    // Modbus client/server connections are first-class sessions too (gh #191) —
    // they hold a serial port or a TCP listener for as long as they live, so
    // every consumer of `sessions_list` should see them.
    list.extend(modbus_session_rows(
        &state.modbus_clients,
        &state.modbus_servers,
    ));
    list
}

/// Find sessions living in *other* processes (gh #186).
///
/// A `bothwire direct` session started while the app was down, or with
/// `--standalone` (gh #218), has its own registry — `list_sessions` cannot see
/// it. This probes every session socket on the machine, skips the ones this
/// process owns, and reaps socket files confirmed to have no listener so a
/// crashed session can't leave a phantom row behind.
///
/// Read-only by construction: probing uses `ping`, which does not count as a
/// driving client, so polling this never lights the gh #182 indicator.
#[tauri::command]
fn discover_external_sessions(state: State<AppState>) -> discovery::Discovery {
    let owned: std::collections::HashSet<String> =
        state.sessions.lock().unwrap().keys().cloned().collect();
    discovery::discover(&owned, discovery::PROBE_TIMEOUT)
}

/// Start streaming an external session's `hex` + `rx` into this window
/// (gh #226).
///
/// Idempotent: following an already-followed session reports `started: false`
/// rather than opening a second subscription. Events arrive as `external-rx` /
/// `external-hex`, and `external-follow-ended` fires if the far side goes away.
#[tauri::command]
fn external_follow_start(
    session_id: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<external_follow::FollowStarted, String> {
    // Refuse to "follow" a session this process owns: those already stream
    // through `serial-rx` and the hex store, and attaching to our own socket
    // would double-count us as an outside client (gh #182).
    if state.sessions.lock().unwrap().contains_key(&session_id) {
        return Err(format!(
            "Session {} is owned by this app — it already streams locally",
            session_id
        ));
    }
    let sink: Arc<external_follow::EventSink> =
        Arc::new(move |id: &str, event: &str, payload: serde_json::Value| {
            let _ = app.emit(
                event,
                serde_json::json!({ "sessionId": id, "data": payload }),
            );
        });
    let registry = state.external_follows.clone();
    registry.start(&session_id, sink, registry.clone())
}

/// Stop streaming `session_id`. Returns whether a follow was running.
#[tauri::command]
fn external_follow_stop(session_id: String, state: State<AppState>) -> bool {
    state.external_follows.stop(&session_id)
}

/// Guard for the three commands below: they drive a session in *another*
/// process, and must never be pointed at one this app owns — those have their
/// own paths (`send_data`, `send_break`, `disconnect`) which keep the local
/// hex store, terminal and status bar in step.
fn ensure_external(session_id: &str, state: &State<AppState>) -> Result<(), String> {
    if state.sessions.lock().unwrap().contains_key(session_id) {
        return Err(format!(
            "Session {} is owned by this app — use the session's own controls",
            session_id
        ));
    }
    Ok(())
}

/// Write to an external session's port (gh #220).
///
/// Only reachable once the user has taken control in the UI; the pane is
/// read-only until then.
#[tauri::command]
fn external_session_send(
    session_id: String,
    data: String,
    hex: Option<bool>,
    state: State<AppState>,
) -> Result<external_control::ControlResult, String> {
    ensure_external(&session_id, &state)?;
    if hex.unwrap_or(false) {
        external_control::send_hex(&session_id, &data)
    } else {
        external_control::send_text(&session_id, &data)
    }
}

/// Assert a break on an external session's port.
#[tauri::command]
fn external_session_break(
    session_id: String,
    state: State<AppState>,
) -> Result<external_control::ControlResult, String> {
    ensure_external(&session_id, &state)?;
    external_control::send_break(&session_id)
}

/// Read an external session's recent activity + client roster (gh #221).
///
/// A read, not a use: the far side treats `activity_log` as a probe, so polling
/// this never marks the app as a client driving that session.
#[tauri::command]
fn external_session_activity(
    session_id: String,
    limit: Option<usize>,
    state: State<AppState>,
) -> Result<serde_json::Value, String> {
    ensure_external(&session_id, &state)?;
    external_control::activity_log(&session_id, limit.unwrap_or(50))
}

/// Read an **app-owned** session's activity log and client roster (gh #230).
///
/// The counterpart to `external_session_activity`, which refuses these. The
/// backend has recorded this since gh #221 and emitted `session-activity` on
/// every change, but nothing rendered it for the app's own sessions — so the
/// feature was visible only for sessions another *process* owned, which is
/// backwards from where a user is most likely to be looking.
///
/// Reads the shared `ActivityLog` handle directly rather than going out over
/// the session's own socket: this app owns the session, and a socket round trip
/// would register it as a driving client (gh #182/#186) for a pure read.
#[tauri::command]
fn session_activity(
    session_id: String,
    limit: Option<usize>,
    state: State<AppState>,
) -> Result<serde_json::Value, String> {
    let sid = resolve_session_id(&state, Some(session_id))?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    let deps = entry
        .script_deps
        .as_ref()
        .ok_or("Session has no activity log")?;
    let limit = limit.unwrap_or(200).min(crate::activity::ACTIVITY_CAPACITY);
    Ok(serde_json::json!({
        "ok": true,
        "session_id": sid,
        "entries": deps.activity.entries(limit),
        "clients": deps.activity.clients(),
    }))
}

/// Every app-owned session's activity, newest entry last, tagged by session
/// (gh #230) — the "walk up to the machine and see what happened" view.
///
/// Assembled here rather than in the frontend because only the backend can see
/// every session's ring at once; a frontend that accumulated `session-activity`
/// events would start empty and miss everything from before the window opened.
#[tauri::command]
fn all_sessions_activity(
    limit_per_session: Option<usize>,
    state: State<AppState>,
) -> Result<serde_json::Value, String> {
    let limit = limit_per_session
        .unwrap_or(200)
        .min(crate::activity::ACTIVITY_CAPACITY);
    let sessions = state.sessions.lock().unwrap();
    let mut rows: Vec<serde_json::Value> = Vec::new();
    for (sid, entry) in sessions.iter() {
        let Some(deps) = entry.script_deps.as_ref() else {
            continue;
        };
        let label = entry.name.clone();
        for e in deps.activity.entries(limit) {
            rows.push(serde_json::json!({
                "session_id": sid,
                "session_label": label,
                "timestamp": e.timestamp,
                "action": e.action,
                "client": e.client,
                "detail": e.detail,
                "ok": e.ok,
            }));
        }
    }
    // One timeline, so the rows have to interleave by time rather than stay
    // grouped by session — the point of the view is what happened *when*.
    rows.sort_by_key(|r| r["timestamp"].as_u64().unwrap_or(0));
    Ok(serde_json::json!({"ok": true, "entries": rows}))
}

/// Export an activity log as the plain-text + HTML pair the decoder, hex and
/// traffic views already produce (gh #230).
///
/// Rows come from the frontend rather than being re-read here, so the file
/// matches what the user is looking at — the panel may be showing one session
/// or the global feed, and it is the *visible* list they mean to save. That
/// also makes this the answer to persistence: the log is an in-memory 500-entry
/// ring that dies with the session, so "save before it's gone" is the contract
/// until someone decides where a durable log would live and who prunes it.
#[tauri::command]
fn save_activity_report(
    path: String,
    title: String,
    entries: Vec<ActivityReportRow>,
    include_html: bool,
) -> Result<(), String> {
    let mut plain = String::new();
    plain.push_str(
        "Bothwire Activity Log
",
    );
    plain.push_str(
        "===================
",
    );
    plain.push_str(&format!(
        "Scope:   {}
",
        title
    ));
    plain.push_str(&format!(
        "Entries: {}

",
        entries.len()
    ));
    for e in &entries {
        let when = format_activity_timestamp(e.timestamp);
        let status = if e.ok { " " } else { "!" };
        let session = e
            .session_label
            .as_deref()
            .map(|l| format!("[{}] ", l))
            .unwrap_or_default();
        plain.push_str(&format!(
            "{} {} {}{:<24} {:<16} {}
",
            when,
            status,
            session,
            e.client,
            e.action,
            e.detail.as_deref().unwrap_or(""),
        ));
    }
    std::fs::write(&path, &plain).map_err(|e| format!("Write {}: {}", path, e))?;

    if include_html {
        let html_path = std::path::PathBuf::from(&path).with_extension("html");
        let mut html = String::new();
        html.push_str(
            "<!doctype html><meta charset=\"utf-8\"><title>Bothwire activity log</title>",
        );
        html.push_str("<style>body{background:#1a1a1a;color:#e0e0e0;font-family:ui-monospace,Menlo,monospace;padding:16px;}");
        html.push_str("h1{color:#e0e0e0;border-bottom:1px solid #444;padding-bottom:4px;}");
        html.push_str("table{border-collapse:collapse;width:100%;}");
        html.push_str("td{padding:2px 8px;vertical-align:top;white-space:nowrap;}");
        html.push_str("td.detail{white-space:normal;color:#9aa0a6;}");
        html.push_str("tr.failed td{color:#ff6b6b;}");
        html.push_str(".t{color:#7f848e;}.c{color:#61afef;}.a{color:#98c379;}.s{color:#d19a66;}");
        // Print-friendly, matching the other exports (gh #4 roadmap item).
        html.push_str("@media print{body{background:#fff;color:#000;}td.detail{color:#333;}");
        html.push_str(".t,.c,.a,.s{color:#000;}tr.failed td{color:#a00;}}");
        html.push_str("</style>");
        html.push_str(&format!("<h1>Activity — {}</h1>", html_escape(&title)));
        html.push_str("<table>");
        for e in &entries {
            let cls = if e.ok { "" } else { " class=\"failed\"" };
            html.push_str(&format!("<tr{}>", cls));
            html.push_str(&format!(
                "<td class=\"t\">{}</td>",
                html_escape(&format_activity_timestamp(e.timestamp))
            ));
            if let Some(label) = &e.session_label {
                html.push_str(&format!("<td class=\"s\">{}</td>", html_escape(label)));
            }
            html.push_str(&format!("<td class=\"c\">{}</td>", html_escape(&e.client)));
            html.push_str(&format!("<td class=\"a\">{}</td>", html_escape(&e.action)));
            html.push_str(&format!(
                "<td class=\"detail\">{}</td>",
                html_escape(e.detail.as_deref().unwrap_or(""))
            ));
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        std::fs::write(&html_path, &html)
            .map_err(|e| format!("Write {}: {}", html_path.display(), e))?;
    }
    Ok(())
}

/// `HH:MM:SS` from epoch milliseconds, in UTC.
///
/// Deliberately not local time: the frontend renders local for the reader, but
/// an exported file gets shared, and a bare local timestamp with no offset is
/// ambiguous the moment it leaves this machine.
fn format_activity_timestamp(ms: u64) -> String {
    let secs = ms / 1000;
    let h = (secs / 3600) % 24;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    format!("{:02}:{:02}:{:02}Z", h, m, s)
}

/// One row of an exported activity log. `session_label` is present only for the
/// global feed, where rows come from more than one session.
#[derive(Debug, Clone, serde::Deserialize)]
struct ActivityReportRow {
    timestamp: u64,
    action: String,
    client: String,
    #[serde(default)]
    detail: Option<String>,
    ok: bool,
    #[serde(default)]
    session_label: Option<String>,
}

/// Ask an external session to end itself (gh #220).
///
/// The graceful counterpart to killing a pid: the owner closes its port and
/// removes its socket on the way out. Deliberately a separate, explicitly
/// labelled action — closing an external row in the sidebar never does this.
#[tauri::command]
fn external_session_shutdown(
    session_id: String,
    state: State<AppState>,
) -> Result<external_control::ControlResult, String> {
    ensure_external(&session_id, &state)?;
    // Drop our stream first: the session is about to tear down its socket, and
    // a follow left attached would report a spurious "ended" error to the user.
    state.external_follows.stop(&session_id);
    external_control::shutdown(&session_id)
}

/// The window reports which terminal session it shows, or null for none.
///
/// The session it shows is also the default for CLI clients. Showing none
/// leaves that default alone.
#[tauri::command]
fn select_session(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    show_in_window(&state, session_id)
}

fn show_in_window(state: &AppState, session_id: Option<String>) -> Result<(), String> {
    if let Some(ref id) = session_id {
        if !state.sessions.lock().unwrap().contains_key(id) {
            return Err(format!("Session not found: {}", id));
        }
        *state.active_session_id.lock().unwrap() = Some(id.clone());
    }
    *state.window_session_id.lock().unwrap() = session_id;
    Ok(())
}

/// Turn auto-reconnect on or off for a session (gh #183).
///
/// The session's watcher reads the flag, so this works in either direction at
/// any time: turning it on after a drop starts retrying (gh #360), and turning
/// it off stops at once rather than after the current backoff.
#[tauri::command]
fn set_auto_reconnect(
    session_id: Option<String>,
    enabled: bool,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    entry.auto_reconnect.store(enabled, Ordering::Relaxed);
    Ok(())
}

/// Try once, now, to put a dropped session back on its port (gh #360). Works
/// whether or not auto-reconnect is on.
///
/// `async` because opening a port can block, and a plain command runs on the
/// main thread.
#[tauri::command(async)]
fn reconnect_session(
    session_id: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let watch = SessionWatch::new(&app, state.sessions.clone(), state.line_ending.clone());
    watch.reopen(&session_id).map(|_| ())
}

#[tauri::command]
fn get_auto_reconnect(session_id: Option<String>, state: State<AppState>) -> Result<bool, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    Ok(entry.auto_reconnect.load(Ordering::Relaxed))
}

#[tauri::command]
fn close_session(session_id: String, state: State<AppState>, app: AppHandle) -> Result<(), String> {
    disconnect(Some(session_id), state, app)
}

fn parse_line_ending(mode: &str) -> Option<LineEnding> {
    match mode {
        "raw" => Some(LineEnding::Raw),
        "cr_to_crlf" => Some(LineEnding::CrToLfCr),
        "cr_to_lf" => Some(LineEnding::CrToLf),
        "lf_to_crlf" => Some(LineEnding::LfToCrLf),
        _ => None,
    }
}

#[tauri::command]
fn set_line_ending(mode: String, state: State<AppState>) -> Result<(), String> {
    let le = parse_line_ending(&mode).ok_or_else(|| {
        format!(
            "Invalid line ending mode: {}. Options: raw, cr_to_crlf, cr_to_lf, lf_to_crlf",
            mode
        )
    })?;
    *state.line_ending.lock().unwrap() = le;
    Ok(())
}

#[tauri::command]
fn get_line_ending(state: State<AppState>) -> String {
    match *state.line_ending.lock().unwrap() {
        LineEnding::Raw => "raw".into(),
        LineEnding::CrToLfCr => "cr_to_crlf".into(),
        LineEnding::CrToLf => "cr_to_lf".into(),
        LineEnding::LfToCrLf => "lf_to_crlf".into(),
    }
}

#[tauri::command]
fn set_local_echo(enabled: bool, state: State<AppState>) {
    state.local_echo.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
fn get_local_echo(state: State<AppState>) -> bool {
    state.local_echo.load(Ordering::Relaxed)
}

#[tauri::command]
fn set_font_size(size: u32, state: State<AppState>) -> Result<(), String> {
    if !(6..=72).contains(&size) {
        return Err(format!("Font size must be between 6 and 72, got {}", size));
    }
    state.font_size.store(size, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn get_font_size(state: State<AppState>) -> u32 {
    state.font_size.load(Ordering::Relaxed)
}

#[tauri::command]
fn set_scrollback(lines: u32, state: State<AppState>) -> Result<(), String> {
    if !(100..=1_000_000).contains(&lines) {
        return Err(format!(
            "Scrollback must be between 100 and 1000000, got {}",
            lines
        ));
    }
    state.scrollback.store(lines, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn get_scrollback(state: State<AppState>) -> u32 {
    state.scrollback.load(Ordering::Relaxed)
}

#[tauri::command]
fn hex_dump(
    since_index: Option<usize>,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<HexDumpResponse, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    let mut hex = entry.hex_store.lock().unwrap();
    hex.flush_pending();
    let idx = since_index.unwrap_or(0);
    let entries: Vec<HexEntryJson> = hex.entries_since(idx).iter().map(|e| e.into()).collect();
    Ok(HexDumpResponse {
        entries,
        // Monotonic total so the frontend's next `since_index` keeps advancing
        // correctly even after ring-buffer eviction.
        total_entries: hex.total_seen(),
        rx_bytes: hex.rx_bytes(),
        tx_bytes: hex.tx_bytes(),
    })
}

#[tauri::command]
fn hex_clear(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    entry.hex_store.lock().unwrap().clear();
    Ok(())
}

#[tauri::command]
fn decoder_list(
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<Vec<DecoderInfo>, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    let engine = entry.decoder_engine.lock().unwrap();
    Ok(engine.list())
}

#[tauri::command]
fn decoder_enable(
    id: String,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    if entry.decoder_engine.lock().unwrap().enable(&id) {
        Ok(())
    } else {
        Err(format!("Unknown decoder: {}", id))
    }
}

#[tauri::command]
fn decoder_disable(
    id: String,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    if entry.decoder_engine.lock().unwrap().disable(&id) {
        Ok(())
    } else {
        Err(format!("Unknown decoder: {}", id))
    }
}

/// The decoded messages of a session, from number `since` on.
#[tauri::command]
fn decoder_messages(
    since: Option<u64>,
    limit: Option<usize>,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<Vec<NumberedMessage>, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    let engine = entry.decoder_engine.lock().unwrap();
    Ok(engine.messages_from(since.unwrap_or(0), limit.unwrap_or(usize::MAX)))
}

#[tauri::command]
fn decoder_clear(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    entry.decoder_engine.lock().unwrap().clear();
    Ok(())
}

#[tauri::command]
fn log_start(
    path: String,
    timestamped: bool,
    session_id: Option<String>,
    state: State<AppState>,
) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let format = if timestamped {
        LogFormat::Timestamped
    } else {
        LogFormat::Raw
    };
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    let result = entry.logger.lock().unwrap().start(&path, format);
    result
}

#[tauri::command]
fn log_stop(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let sid = resolve_session_id(&state, session_id)?;
    let mut sessions = state.sessions.lock().unwrap();
    let entry = sessions.get_mut(&sid).ok_or("Session not found")?;
    entry.logger.lock().unwrap().stop();
    Ok(())
}

#[derive(serde::Serialize)]
struct LogStatus {
    active: bool,
    path: Option<String>,
}

#[tauri::command]
fn log_status(session_id: Option<String>, state: State<AppState>) -> Result<LogStatus, String> {
    let sid = resolve_session_id(&state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions.get(&sid).ok_or("Session not found")?;
    let logger = entry.logger.lock().unwrap();
    Ok(LogStatus {
        active: logger.is_active(),
        path: logger.path().map(|s| s.to_string()),
    })
}

/// Send file contents line-by-line with a delay between lines
#[tauri::command]
fn send_file(
    path: String,
    delay_ms: Option<u64>,
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<u64, String> {
    let sid = resolve_session_id(&state, session_id)?;

    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read file {}: {}", path, e))?;
    let delay = Duration::from_millis(delay_ms.unwrap_or(50));

    send_lines(
        &state.sessions,
        &sid,
        &content,
        delay,
        |sent, total, bytes| {
            let _ = app.emit(
                "send-file-progress",
                serde_json::json!({
                    "sessionId": sid,
                    "sent": sent,
                    "total": total,
                    "bytes": bytes,
                }),
            );
        },
    )
}

/// Send `content` a line at a time, `delay` apart, and return the bytes sent.
/// `progress` gets the lines sent, the lines in all, and the bytes sent.
fn send_lines(
    sessions: &Mutex<HashMap<String, SessionEntry>>,
    sid: &str,
    content: &str,
    delay: Duration,
    progress: impl Fn(usize, usize, u64),
) -> Result<u64, String> {
    let lines: Vec<&str> = content.lines().collect();
    let mut bytes_sent: u64 = 0;

    for (i, line) in lines.iter().enumerate() {
        let data = format!("{}\n", line);
        send_to_session(sessions, sid, data.as_bytes(), "Session not found")?;
        bytes_sent += data.len() as u64;
        progress(i + 1, lines.len(), bytes_sent);

        if i < lines.len() - 1 {
            std::thread::sleep(delay);
        }
    }

    Ok(bytes_sent)
}

/// A compact description of a loaded JSON decoder plugin for UI listing.
/// Doesn't include rule details — those belong to the `JSONDecoderDefinition`
/// itself and can be fetched separately if the UI needs to edit.
#[derive(Debug, Clone, serde::Serialize)]
struct JSONPluginInfo {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    rule_count: usize,
}

/// The directory we scan for JSON decoder plugins.
fn decoder_plugins_dir() -> std::path::PathBuf {
    config_dir::config_path("decoders")
}

fn plugin_info_from(def: &JSONDecoderDefinition) -> JSONPluginInfo {
    JSONPluginInfo {
        id: format!("json-{}", def.id),
        name: def.name.clone(),
        description: def.description.clone(),
        rule_count: def.rules.len(),
    }
}

/// Summary of a loaded Protocol Dictionary definition for UI listing.
#[derive(Debug, Clone, serde::Serialize)]
struct ProtocolDictInfo {
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vendor: Option<String>,
    message_type_count: usize,
}

fn proto_dict_info_from(def: &ProtocolDictionaryDefinition) -> ProtocolDictInfo {
    ProtocolDictInfo {
        id: format!("proto-dict-{}", def.id),
        name: def.name.clone(),
        description: def.description.clone(),
        vendor: def.vendor.clone(),
        message_type_count: def.message_types.len(),
    }
}

#[tauri::command]
fn protocol_dictionaries_list(state: State<AppState>) -> Vec<ProtocolDictInfo> {
    state
        .protocol_dict_defs
        .lock()
        .unwrap()
        .iter()
        .map(proto_dict_info_from)
        .collect()
}

/// Validate `source_path` as a Protocol Dictionary definition and persist
/// it into the decoders directory (named `<id>.json`), then rescan so new
/// sessions pick it up. Existing sessions keep their previous dictionary set.
///
/// The *parsed* definition — not the raw source file — is serialized to
/// disk so the `id` gets baked in. If `id` is missing from the source JSON
/// (as in docs/samples/), serde generates a fresh UUID on every parse;
/// without persisting it, subsequent scans produce different ids and the
/// delete command can never match.
#[tauri::command]
fn protocol_dictionary_import(
    source_path: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<ProtocolDictInfo, String> {
    let source = std::path::Path::new(&source_path);
    let def = ProtocolDictionaryDefinition::load_from_path(source)?;
    let dir = decoder_plugins_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create decoders dir: {}", e))?;
    let dest = dir.join(format!("{}.json", def.id));
    let serialized = serde_json::to_string_pretty(&def)
        .map_err(|e| format!("Could not serialize dictionary: {}", e))?;
    std::fs::write(&dest, serialized)
        .map_err(|e| format!("Could not write dictionary file: {}", e))?;

    let info = proto_dict_info_from(&def);

    // Rescan from disk so future sessions see the import.
    let defs = decoders::protocol_dictionary::scan_protocol_dictionaries(&dir);
    *state.protocol_dict_defs.lock().unwrap() = defs;

    // Register the newly-imported dictionary with every live session's
    // engine so it shows up in the Decoder pane immediately (symmetric
    // with delete, which already unregisters in-place).
    let single = [def];
    for entry in state.sessions.lock().unwrap().values_mut() {
        entry
            .decoder_engine
            .lock()
            .unwrap()
            .add_protocol_dictionaries(&single);
    }

    let _ = app.emit("decoders-changed", ());

    Ok(info)
}

/// Remove the Protocol Dictionary whose decoder-id matches `id` from disk
/// and the in-memory list. `id` is the UI-facing `proto-dict-<uuid>` form.
#[tauri::command]
fn protocol_dictionary_delete(
    id: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let uuid = id
        .strip_prefix("proto-dict-")
        .ok_or_else(|| format!("Not a protocol dictionary id: {}", id))?;
    let dir = decoder_plugins_dir();
    let target = decoders::protocol_dictionary::scan_protocol_dictionary_files(&dir)
        .into_iter()
        .find(|(_, d)| d.id == uuid)
        .map(|(p, _)| p)
        .ok_or_else(|| format!("Protocol dictionary not found: {}", id))?;
    std::fs::remove_file(&target)
        .map_err(|e| format!("Could not delete {}: {}", target.display(), e))?;

    let defs = decoders::protocol_dictionary::scan_protocol_dictionaries(&dir);
    *state.protocol_dict_defs.lock().unwrap() = defs;

    // Unregister from every live session's engine so the Decoder pane
    // updates immediately instead of waiting for a session restart.
    for entry in state.sessions.lock().unwrap().values_mut() {
        entry.decoder_engine.lock().unwrap().remove(&id);
    }

    let _ = app.emit("decoders-changed", ());

    Ok(())
}

#[tauri::command]
fn json_plugins_list(state: State<AppState>) -> Vec<JSONPluginInfo> {
    state
        .json_plugin_defs
        .lock()
        .unwrap()
        .iter()
        .map(plugin_info_from)
        .collect()
}

/// Validate `source_path` as a JSON decoder plugin and persist it into the
/// plugins directory (named `<id>.json`), then rescan so new sessions
/// pick it up. Existing sessions keep their previous plugin set.
///
/// The parsed definition — not the source file — is serialized to disk so
/// the auto-generated `id` is baked in (same rationale as
/// `protocol_dictionary_import`).
#[tauri::command]
fn json_plugin_import(
    source_path: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<JSONPluginInfo, String> {
    let source = std::path::Path::new(&source_path);
    let def = JSONDecoderDefinition::load_from_path(source)?;
    let dir = decoder_plugins_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create plugins dir: {}", e))?;
    let dest = dir.join(format!("{}.json", def.id));
    let serialized = serde_json::to_string_pretty(&def)
        .map_err(|e| format!("Could not serialize plugin: {}", e))?;
    std::fs::write(&dest, serialized).map_err(|e| format!("Could not write plugin file: {}", e))?;

    let info = plugin_info_from(&def);

    // Rescan from disk so future sessions see the import.
    let defs = decoders::json_plugin::scan_plugins_dir(&dir);
    *state.json_plugin_defs.lock().unwrap() = defs;

    // Register the newly-imported plugin with every live session's engine
    // (symmetric with delete).
    let single = [def];
    for entry in state.sessions.lock().unwrap().values_mut() {
        entry
            .decoder_engine
            .lock()
            .unwrap()
            .add_json_plugins(&single);
    }

    let _ = app.emit("decoders-changed", ());

    Ok(info)
}

/// Remove the plugin whose decoder-id matches `id` from disk and the
/// in-memory list. `id` is the UI-facing `json-<uuid>` form.
#[tauri::command]
fn json_plugin_delete(id: String, state: State<AppState>, app: AppHandle) -> Result<(), String> {
    let uuid = id
        .strip_prefix("json-")
        .ok_or_else(|| format!("Not a JSON plugin id: {}", id))?;
    let dir = decoder_plugins_dir();
    let target = decoders::json_plugin::scan_plugin_files(&dir)
        .into_iter()
        .find(|(_, d)| d.id == uuid)
        .map(|(p, _)| p)
        .ok_or_else(|| format!("Plugin not found: {}", id))?;
    std::fs::remove_file(&target)
        .map_err(|e| format!("Could not delete {}: {}", target.display(), e))?;

    let defs = decoders::json_plugin::scan_plugins_dir(&dir);
    *state.json_plugin_defs.lock().unwrap() = defs;

    // Unregister from every live session's engine (same rationale as
    // protocol_dictionary_delete).
    for entry in state.sessions.lock().unwrap().values_mut() {
        entry.decoder_engine.lock().unwrap().remove(&id);
    }

    let _ = app.emit("decoders-changed", ());

    Ok(())
}

#[tauri::command]
fn macro_list(state: State<AppState>) -> Vec<macros::Macro> {
    let store = state.macro_store.lock().unwrap();
    store.list().to_vec()
}

#[tauri::command]
fn macro_save(macro_data: macros::Macro, state: State<AppState>) -> Result<(), String> {
    let mut store = state.macro_store.lock().unwrap();
    store.add(macro_data);
    store.save()
}

#[tauri::command]
fn macro_delete(id: String, state: State<AppState>) -> Result<(), String> {
    let mut store = state.macro_store.lock().unwrap();
    if store.remove(&id) {
        store.save()
    } else {
        Err(format!("Macro not found: {}", id))
    }
}

/// Execute a macro's action sequence against a resolved session.
///
/// Shared by the `macro_run` Tauri command and the native menu event handler
/// (Ctrl/Cmd+1–9 accelerators) so both paths go through the same logic.
fn run_macro_by_id(
    state: &AppState,
    macro_id: &str,
    session_id: Option<String>,
) -> Result<(), String> {
    let sid = resolve_session_id(state, session_id)?;

    let mac = {
        let store = state.macro_store.lock().unwrap();
        store
            .get(macro_id)
            .cloned()
            .ok_or_else(|| format!("Macro not found: {}", macro_id))?
    };

    let sessions_arc = state.sessions.clone();

    for action in &mac.actions {
        match action.action_type.as_str() {
            "send" => {
                if let Some(ref text) = action.text {
                    let bytes = macros::process_escapes(text);
                    if !bytes.is_empty() {
                        send_to_session(&sessions_arc, &sid, &bytes, "Not connected")?;
                    }
                }
            }
            "send_hex" => {
                if let Some(ref hex) = action.text {
                    let bytes: Result<Vec<u8>, _> = hex
                        .split_whitespace()
                        .map(|h| {
                            u8::from_str_radix(
                                h.trim_start_matches("0x").trim_start_matches("0X"),
                                16,
                            )
                        })
                        .collect();
                    let bytes = bytes.map_err(|e| format!("Invalid hex: {}", e))?;
                    if !bytes.is_empty() {
                        send_to_session(&sessions_arc, &sid, &bytes, "Not connected")?;
                    }
                }
            }
            "delay" => {
                if let Some(ms) = action.delay_ms {
                    std::thread::sleep(Duration::from_millis(ms));
                }
            }
            other => {
                return Err(format!("Unknown action type: {}", other));
            }
        }
    }

    Ok(())
}

#[tauri::command]
fn macro_run(id: String, session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    run_macro_by_id(&state, &id, session_id)
}

#[tauri::command]
fn transfer_status(state: State<AppState>) -> TransferProgress {
    state.transfer_progress.lock().unwrap().clone()
}

/// Persist the latest transfer progress snapshot and push it to the frontend
/// as a `transfer-progress` event (consumed by `TransferProgress.tsx`).
fn report_transfer_progress(
    app: &AppHandle,
    store: &Arc<Mutex<TransferProgress>>,
    progress: TransferProgress,
) {
    *store.lock().unwrap() = progress.clone();
    let _ = app.emit("transfer-progress", progress);
}

/// Put the end of a transfer in the session's activity log, unless the session has
/// been closed.
fn note_transfer_end(sessions: &SessionsMap, session_id: &str, progress: &TransferProgress) {
    let deps = sessions
        .lock()
        .unwrap()
        .get(session_id)
        .and_then(|e| e.script_deps.clone());
    if let Some(deps) = deps {
        deps.activity.record_app(
            activity::now_ms(),
            "transfer",
            Some(progress.summary()),
            !matches!(progress.state, TransferState::Failed(_)),
        );
        script_server::emit_activity(&deps, session_id);
    }
}

/// A file transfer that has the session's port.
struct RunningTransfer {
    progress: TransferProgress,
    /// What to send. Empty for a receive.
    file: Vec<u8>,
    /// The file that is sent, or the folder for a received one.
    path: std::path::PathBuf,
    session_id: String,
    sessions: SessionsMap,
    rx_buffer: Arc<Mutex<VecDeque<u8>>>,
    transfer_active: Arc<AtomicBool>,
}

impl RunningTransfer {
    /// Run it to its end. `report` gets every step, and how it ended.
    fn run(self, line: &Line, mut report: impl FnMut(TransferProgress)) {
        let mut progress = self.progress;
        let name = progress.file_name.clone();
        let outcome = transfer::run(
            progress.protocol,
            progress.direction,
            &self.file,
            name.as_deref().unwrap_or("file.bin"),
            line,
            |step| {
                progress.advance(step);
                report(progress.clone());
            },
        );

        // Release the session's RX stream back to the normal pipeline.
        self.transfer_active.store(false, Ordering::Relaxed);
        self.rx_buffer.lock().unwrap().clear();

        // A received file is saved under the name the sender chose, if that can
        // be used and is free.
        let fallback = format!("{:?}-received.bin", progress.protocol).to_lowercase();
        progress.finish(outcome, |name, data| {
            transfer::received::save(&self.path, name, &fallback, data)
        });
        note_transfer_end(&self.sessions, &self.session_id, &progress);
        report(progress);
    }
}

/// Abort an in-flight file transfer. Sets the shared cancel flag; the running
/// protocol engine's send/recv callbacks observe it and bail out. The transfer
/// thread then tells the device (see `transfer::line`), gives the port back to
/// the terminal and emits a `Cancelled` progress event.
#[tauri::command]
fn transfer_cancel(state: State<AppState>) -> Result<(), String> {
    state.transfer_cancel.store(true, Ordering::Relaxed);
    Ok(())
}

/// The port of `entry`, to run a file transfer on. What arrives meanwhile goes to
/// the protocol, so one mark covers everything the transfer sends (gh #408).
fn transfer_port(entry: &SessionEntry) -> Result<serial::SerialWriter, String> {
    let port = entry
        .with_serial(|s| s.writer())
        .ok_or("Failed to acquire serial port for transfer")?;
    if let Some(buffer) = &entry.receive_buffer {
        buffer.note_send();
    }
    Ok(port)
}

/// Start an XMODEM/YMODEM/ZMODEM file transfer over a serial session.
///
/// - `protocol`: `"xmodem"` | `"ymodem"` | `"zmodem"`
/// - `direction`: `"send"` | `"receive"`
/// - `path`: for **send**, the file to transmit; for **receive**, the
///   destination *directory* the incoming file is written into.
///
/// Drives the matching engine in `transfer::*` on a background thread, diverting
/// the session's RX stream into its per-session transfer buffer for the duration
/// and emitting `transfer-progress` events. Returns as soon as the transfer has
/// started (or synchronously errors if setup fails).
#[tauri::command]
fn transfer_start(
    protocol: String,
    direction: String,
    path: String,
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let proto = match protocol.to_lowercase().as_str() {
        "xmodem" => TransferProtocol::Xmodem,
        "ymodem" => TransferProtocol::Ymodem,
        "zmodem" => TransferProtocol::Zmodem,
        other => return Err(format!("Unknown transfer protocol: {other}")),
    };
    let dir = match direction.to_lowercase().as_str() {
        "send" => TransferDirection::Send,
        "receive" => TransferDirection::Receive,
        other => return Err(format!("Unknown transfer direction: {other}")),
    };

    let sid = resolve_session_id(&state, session_id)?;

    // Acquire the per-session transfer handles + a writer for the port while
    // briefly holding the lock, then run the (blocking) protocol off-thread.
    let (writer, rx_buffer, transfer_active) = {
        let sessions = state.sessions.lock().unwrap();
        let entry = sessions.get(&sid).ok_or("Session not found")?;
        if !matches!(entry.backend, SessionBackend::Serial(_)) {
            return Err("File transfer requires a serial session".into());
        }
        if entry.transfer_active.load(Ordering::Relaxed) {
            return Err("A file transfer is already in progress on this session".into());
        }
        (
            transfer_port(entry)?,
            entry.transfer_rx_buffer.clone(),
            entry.transfer_active.clone(),
        )
    };

    // Read the outgoing file up front so I/O errors surface synchronously.
    let send_data: Vec<u8> = if dir == TransferDirection::Send {
        std::fs::read(&path).map_err(|e| format!("Failed to read {path}: {e}"))?
    } else {
        Vec::new()
    };
    let file_name = std::path::Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());
    let total_bytes_send: Option<u64> = if dir == TransferDirection::Send {
        Some(send_data.len() as u64)
    } else {
        None
    };

    // Begin: reset cancel flag, clear the divert buffer, mark active.
    state.transfer_cancel.store(false, Ordering::Relaxed);
    rx_buffer.lock().unwrap().clear();
    transfer_active.store(true, Ordering::Relaxed);

    let cancel = state.transfer_cancel.clone();
    let progress_store = state.transfer_progress.clone();

    let progress = TransferProgress {
        protocol: proto,
        direction: dir,
        state: TransferState::InProgress,
        total_bytes: total_bytes_send,
        file_name,
        ..TransferProgress::idle()
    };
    report_transfer_progress(&app, &progress_store, progress.clone());

    let line = Line::new(Box::new(writer), rx_buffer.clone(), cancel);
    let transfer = RunningTransfer {
        progress,
        file: send_data,
        path: path.into(),
        session_id: sid,
        sessions: state.sessions.clone(),
        rx_buffer,
        transfer_active,
    };
    std::thread::spawn(move || {
        transfer.run(&line, |progress| {
            report_transfer_progress(&app, &progress_store, progress)
        })
    });

    Ok(())
}

#[tauri::command]
fn profile_list(state: State<AppState>) -> Vec<ConnectionProfile> {
    state.profile_store.lock().unwrap().list()
}

#[tauri::command]
fn profile_save(profile: ConnectionProfile, state: State<AppState>) -> Result<(), String> {
    let mut store = state.profile_store.lock().unwrap();
    store.add(profile);
    store
        .save()
        .map_err(|e| format!("Failed to save profiles: {}", e))
}

#[tauri::command]
fn profile_delete(id: String, state: State<AppState>) -> Result<(), String> {
    let mut store = state.profile_store.lock().unwrap();
    store.remove(&id);
    store
        .save()
        .map_err(|e| format!("Failed to save profiles: {}", e))
}

#[tauri::command]
fn profile_connect(id: String, state: State<AppState>) -> Result<ConnectionProfile, String> {
    let mut store = state.profile_store.lock().unwrap();
    store.mark_used(&id);
    let _ = store.save();
    store
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("Profile not found: {}", id))
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> settings::AppSettings {
    state.settings.lock().unwrap().clone()
}

/// What to tell the user about config files that were damaged when the app
/// started, and what became of them (gh #384).
#[tauri::command]
fn get_config_problems(state: State<AppState>) -> Vec<Problem> {
    state.config_problems.clone()
}

/// What `settings-changed` carries: the whole settings struct, plus who wrote it.
#[derive(Clone, serde::Serialize)]
struct SettingsChanged {
    #[serde(flatten)]
    settings: settings::AppSettings,
    /// The `origin` the writing window passed to `update_settings`, so that
    /// window can skip its own broadcast. By the time it arrives the user may
    /// have changed something else, and re-applying the older struct would undo
    /// that. `None` when every window has to apply it.
    origin: Option<String>,
}

/// Settings are process-wide but each window keeps its own copy, so a change
/// made in one window has to be broadcast or the others drift — most visibly
/// theme and layout (gh #178).
fn broadcast_settings<R: Runtime>(
    app: &AppHandle<R>,
    settings: settings::AppSettings,
    origin: Option<String>,
) {
    let _ = app.emit("settings-changed", SettingsChanged { settings, origin });
}

/// Copy the settings the backend acts on itself into live state. Runs on
/// startup as well as on every change: the state is built from hardcoded
/// defaults, so without the startup call a saved line ending showed in the
/// toolbar but was not applied to the data (gh #356).
fn apply_live_settings(state: &AppState, settings: &settings::AppSettings) {
    *state.settings.lock().unwrap() = settings.clone();
    *state.line_ending.lock().unwrap() =
        parse_line_ending(&settings.line_ending).unwrap_or(LineEnding::CrToLfCr);
    state
        .local_echo
        .store(settings.local_echo, Ordering::Relaxed);
    state.font_size.store(settings.font_size, Ordering::Relaxed);
    state
        .scrollback
        .store(settings.scrollback, Ordering::Relaxed);
}

#[tauri::command]
fn update_settings<R: Runtime>(
    new_settings: settings::AppSettings,
    origin: Option<String>,
    state: State<AppState>,
    app: AppHandle<R>,
) -> Result<(), String> {
    // SettingsStore::update already persists to disk; no extra save() needed.
    let settings = new_settings.normalized();
    let saved = state
        .settings_store
        .lock()
        .unwrap()
        .update(settings.clone());
    // Even when the write failed: the settings hold for this run, and the
    // caller gets the error to show (gh #356).
    apply_live_settings(&state, &settings);
    broadcast_settings(&app, settings, origin);
    saved
}

#[tauri::command]
fn reset_settings<R: Runtime>(
    state: State<AppState>,
    app: AppHandle<R>,
) -> Result<settings::AppSettings, String> {
    // SettingsStore::reset already persists to disk; no extra save() needed.
    let settings = {
        let mut store = state.settings_store.lock().unwrap();
        store.reset()?;
        store.get()
    };
    apply_live_settings(&state, &settings);
    broadcast_settings(&app, settings.clone(), None);
    Ok(settings)
}

/// Narrow updater for the ScriptPanel batch config. Merges just the three
/// batch fields into the stored settings so concurrent UI surfaces (e.g. the
/// SettingsPanel) don't overwrite each other via full-struct updates. Broadcast
/// like any other change: every window writes the whole struct back from its own
/// copy, so one that missed this would restore the old batch config with its
/// next write.
#[tauri::command]
fn update_batch_config<R: Runtime>(
    folder_path: Option<String>,
    stop_on_failure: bool,
    delay_sec: u32,
    state: State<AppState>,
    app: AppHandle<R>,
) -> Result<(), String> {
    let mut settings = state.settings.lock().unwrap().clone();
    settings.batch_folder_path = folder_path;
    settings.batch_stop_on_failure = stop_on_failure;
    settings.batch_delay_sec = delay_sec;
    let settings = settings.normalized();
    let saved = state
        .settings_store
        .lock()
        .unwrap()
        .update(settings.clone());
    apply_live_settings(&state, &settings);
    broadcast_settings(&app, settings, None);
    saved
}

// ── Script commands ──────────────────────────────────────────────────────────

/// Extension sniff so `script_list_folder` can surface only real Python files.
fn is_python_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("py"))
        .unwrap_or(false)
}

#[derive(Debug, Clone, serde::Serialize)]
struct ScriptFileInfo {
    #[serde(rename = "relativePath")]
    relative_path: String,
    #[serde(rename = "absolutePath")]
    absolute_path: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: u64,
    #[serde(rename = "modifiedMs")]
    modified_ms: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct ScriptLogMessage {
    level: String,
    text: String,
    /// Frontend-supplied timestamp; serialized into the saved log for
    /// traceability, but we don't inspect it here.
    #[serde(default, rename = "tsMs")]
    #[allow(dead_code)]
    ts_ms: u64,
}

/// Look up the per-session Unix-socket path that the script must connect to
/// (Python's `bothwire` client reads `BOTHWIRE_SOCKET`).
fn session_socket_path(state: &AppState, session_id: Option<String>) -> Result<String, String> {
    let sid = resolve_session_id(state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions
        .get(&sid)
        .ok_or_else(|| format!("Session not found: {}", sid))?;
    entry
        .script_server
        .as_ref()
        .map(|s| s.socket_path().to_string())
        .ok_or_else(|| "Session has no script server".to_string())
}

/// Fetch the shared ScriptDeps for a session so Tauri commands can reach the
/// run_id slot + breakpoint gate.
fn session_script_deps(
    state: &AppState,
    session_id: Option<String>,
) -> Result<(String, Arc<script_server::ScriptDeps>), String> {
    let sid = resolve_session_id(state, session_id)?;
    let sessions = state.sessions.lock().unwrap();
    let entry = sessions
        .get(&sid)
        .ok_or_else(|| format!("Session not found: {}", sid))?;
    let deps = entry
        .script_deps
        .as_ref()
        .cloned()
        .ok_or_else(|| "Session has no script server".to_string())?;
    Ok((sid, deps))
}

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn emit_script_log<R: Runtime>(app: &AppHandle<R>, run_id: &str, level: &str, text: &str) {
    let _ = app.emit(
        "script-log",
        serde_json::json!({
            "runId": run_id,
            "level": level,
            "text": text,
            "tsMs": now_ms(),
        }),
    );
}

fn emit_script_state<R: Runtime>(
    app: &AppHandle<R>,
    run_id: &str,
    state_name: &str,
    exit_code: Option<i32>,
    duration_ms: Option<u128>,
) {
    let mut payload = serde_json::json!({
        "runId": run_id,
        "state": state_name,
    });
    if let Some(c) = exit_code {
        payload["exitCode"] = serde_json::json!(c);
    }
    if let Some(d) = duration_ms {
        payload["durationMs"] = serde_json::json!(d as u64);
    }
    let _ = app.emit("script-state", payload);
}

/// Run a single Python script against the named (or active) session.
/// Returns an opaque `run_id` the UI uses to correlate subsequent events and
/// call `script_stop`.
#[tauri::command]
fn script_run(
    path: String,
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<String, String> {
    let (_sid, deps) = session_script_deps(&state, session_id.clone())?;
    let socket_path = session_socket_path(&state, session_id)?;
    let run_id = uuid::Uuid::new_v4().to_string();

    let pid = Arc::new(std::sync::atomic::AtomicI32::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    state.active_scripts.lock().unwrap().insert(
        run_id.clone(),
        ActiveScriptRun {
            pid: pid.clone(),
            cancel: cancel.clone(),
        },
    );

    // Tag the script_server's handlers with this run_id so log/breakpoint
    // events coming back over the Unix socket carry it. Reset the breakpoint
    // gate so a prior run's Aborted state doesn't leak into this one.
    *deps.current_run_id.lock().unwrap() = Some(run_id.clone());
    deps.breakpoint_gate.reset();
    deps.step_gate.reset();

    let active_scripts = state.active_scripts.clone();
    let run_id_thread = run_id.clone();
    let app_thread = app.clone();
    let deps_for_thread = deps.clone();

    std::thread::spawn(move || {
        emit_script_state(&app_thread, &run_id_thread, "running", None, None);
        emit_script_log(
            &app_thread,
            &run_id_thread,
            "info",
            &format!("Started: {}", path),
        );

        let app_for_log = app_thread.clone();
        let run_id_for_log = run_id_thread.clone();
        let start = std::time::Instant::now();

        let spawn_result = scripts::spawn_script(
            std::path::Path::new(&path),
            &socket_path,
            move |ev| match ev {
                scripts::ScriptEvent::Stdout(line) => {
                    emit_script_log(&app_for_log, &run_id_for_log, "stdout", &line);
                }
                scripts::ScriptEvent::Stderr(line) => {
                    emit_script_log(&app_for_log, &run_id_for_log, "stderr", &line);
                }
            },
        );

        let exit_code = match spawn_result {
            Ok(handle) => {
                pid.store(handle.pid() as i32, std::sync::atomic::Ordering::SeqCst);
                handle.wait()
            }
            Err(e) => {
                emit_script_log(&app_thread, &run_id_thread, "error", &e);
                1
            }
        };

        pid.store(0, std::sync::atomic::Ordering::SeqCst);
        let duration_ms = start.elapsed().as_millis();
        let passed = exit_code == 0;
        let stopped = cancel.load(std::sync::atomic::Ordering::SeqCst);

        if passed {
            emit_script_log(
                &app_thread,
                &run_id_thread,
                "pass",
                &format!("Passed ({} ms)", duration_ms),
            );
        } else {
            emit_script_log(
                &app_thread,
                &run_id_thread,
                "fail",
                &format!("Failed (exit {}, {} ms)", exit_code, duration_ms),
            );
        }

        let final_state = if stopped {
            "stopped"
        } else if passed {
            "finished"
        } else {
            "failed"
        };
        emit_script_state(
            &app_thread,
            &run_id_thread,
            final_state,
            Some(exit_code),
            Some(duration_ms),
        );
        active_scripts.lock().unwrap().remove(&run_id_thread);
        // Clear the script_server's run_id + ensure any lingering blocked
        // breakpoint is unblocked so the ScriptServer thread can finish.
        *deps_for_thread.current_run_id.lock().unwrap() = None;
        deps_for_thread.breakpoint_gate.release();
    });

    Ok(run_id)
}

/// Run a list of Python scripts sequentially, emitting per-script events.
#[tauri::command]
fn script_batch_run(
    files: Vec<String>,
    stop_on_failure: bool,
    delay_sec: f64,
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<String, String> {
    if files.is_empty() {
        return Err("No scripts specified".to_string());
    }
    let (_sid, deps) = session_script_deps(&state, session_id.clone())?;
    let socket_path = session_socket_path(&state, session_id)?;
    let run_id = uuid::Uuid::new_v4().to_string();

    let cancel = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(std::sync::atomic::AtomicI32::new(0));
    state.active_scripts.lock().unwrap().insert(
        run_id.clone(),
        ActiveScriptRun {
            pid: pid.clone(),
            cancel: cancel.clone(),
        },
    );

    // Tag the ScriptServer so log/breakpoint events coming back over the
    // socket carry this batch's run_id. Without this every event comes
    // through with an empty runId and the frontend drops them as belonging
    // to "some other run."
    *deps.current_run_id.lock().unwrap() = Some(run_id.clone());
    deps.breakpoint_gate.reset();
    deps.step_gate.reset();

    let active_scripts = state.active_scripts.clone();
    let app_thread = app.clone();
    let run_id_thread = run_id.clone();
    let deps_for_thread = deps.clone();
    let paths: Vec<std::path::PathBuf> = files.iter().map(std::path::PathBuf::from).collect();

    std::thread::spawn(move || {
        emit_script_state(&app_thread, &run_id_thread, "running", None, None);
        let start = std::time::Instant::now();

        let options = scripts::BatchOptions {
            stop_on_failure,
            delay_sec,
        };

        let app_cb = app_thread.clone();
        let run_id_cb = run_id_thread.clone();
        let results = scripts::run_batch(
            &paths,
            &socket_path,
            &options,
            &cancel,
            move |ev| match ev {
                scripts::BatchEvent::ScriptStarted { index, total, file } => {
                    let _ = app_cb.emit(
                        "batch-progress",
                        serde_json::json!({
                            "runId": run_id_cb,
                            "index": index,
                            "total": total,
                            "file": file,
                            "status": "running",
                        }),
                    );
                    emit_script_log(
                        &app_cb,
                        &run_id_cb,
                        "info",
                        &format!("[{}/{}] {}", index + 1, total, file),
                    );
                }
                scripts::BatchEvent::ScriptStdout { line, .. } => {
                    emit_script_log(&app_cb, &run_id_cb, "stdout", &line);
                }
                scripts::BatchEvent::ScriptStderr { line, .. } => {
                    emit_script_log(&app_cb, &run_id_cb, "stderr", &line);
                }
                scripts::BatchEvent::ScriptSkipped { index, file, error } => {
                    emit_script_log(
                        &app_cb,
                        &run_id_cb,
                        "error",
                        &format!("[{}] {}: {}", index + 1, file, error),
                    );
                }
                scripts::BatchEvent::ScriptFinished { index, result } => {
                    let status = if result.passed { "passed" } else { "failed" };
                    let _ = app_cb.emit(
                        "batch-progress",
                        serde_json::json!({
                            "runId": run_id_cb,
                            "index": index,
                            "file": result.file,
                            "status": status,
                            "exitCode": result.exit_code,
                            "durationMs": result.duration_ms as u64,
                        }),
                    );
                    let level = if result.passed { "pass" } else { "fail" };
                    let msg = if result.passed {
                        format!("PASS: {} ({} ms)", result.file, result.duration_ms)
                    } else {
                        format!(
                            "FAIL: {} (exit {}, {} ms)",
                            result.file, result.exit_code, result.duration_ms
                        )
                    };
                    emit_script_log(&app_cb, &run_id_cb, level, &msg);
                }
                scripts::BatchEvent::BatchFinished {
                    passed,
                    failed,
                    total_ran,
                } => {
                    let _ = app_cb.emit(
                        "batch-finished",
                        serde_json::json!({
                            "runId": run_id_cb,
                            "passed": passed,
                            "failed": failed,
                            "totalRan": total_ran,
                        }),
                    );
                }
            },
        );

        pid.store(0, std::sync::atomic::Ordering::SeqCst);
        let duration_ms = start.elapsed().as_millis();
        let stopped = cancel.load(std::sync::atomic::Ordering::SeqCst);
        let all_passed = results.iter().all(|r| r.passed) && results.len() == paths.len();
        let final_state = if stopped {
            "stopped"
        } else if all_passed {
            "finished"
        } else {
            "failed"
        };
        emit_script_state(
            &app_thread,
            &run_id_thread,
            final_state,
            None,
            Some(duration_ms),
        );
        active_scripts.lock().unwrap().remove(&run_id_thread);
        *deps_for_thread.current_run_id.lock().unwrap() = None;
        deps_for_thread.breakpoint_gate.release();
    });

    Ok(run_id)
}

/// Request cancellation of a running script or batch. Sets the cancel flag;
/// for batches this prevents the next script from spawning. Per-script kill
/// for single runs is deferred — users can always close/kill via system means.
#[tauri::command]
fn script_stop(run_id: String, state: State<AppState>) -> Result<(), String> {
    let scripts = state.active_scripts.lock().unwrap();
    let run = scripts
        .get(&run_id)
        .ok_or_else(|| format!("Run not found: {}", run_id))?;
    run.cancel.store(true, Ordering::SeqCst);
    let pid = run.pid.load(Ordering::SeqCst);
    if pid > 0 {
        #[cfg(unix)]
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
    // If the run is blocked on a breakpoint, abort so the gate returns false
    // and the Python client exits instead of waiting forever.
    drop(scripts);
    // Walk all sessions and abort any breakpoint gate that might be holding
    // this run — cheaper than threading the session_id through.
    let sessions = state.sessions.lock().unwrap();
    for entry in sessions.values() {
        if let Some(deps) = &entry.script_deps {
            let current = deps.current_run_id.lock().unwrap().clone();
            if current.as_deref() == Some(run_id.as_str()) {
                deps.breakpoint_gate.abort();
                deps.step_gate.abort();
            }
        }
    }
    Ok(())
}

/// Release a currently-paused breakpoint on the given (or active) session's
/// running script. Script returns from `ser.breakpoint()` and keeps going.
#[tauri::command]
fn script_continue(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let (_sid, deps) = session_script_deps(&state, session_id)?;
    deps.breakpoint_gate.release();
    Ok(())
}

/// Pause the running script at the next command boundary. Emits
/// `script-state` with `state: "paused"` so the UI can swap Pause → Resume.
#[tauri::command]
fn script_pause(
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let (_sid, deps) = session_script_deps(&state, session_id)?;
    deps.step_gate.pause();
    let run_id = deps
        .current_run_id
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();
    emit_script_state(&app, &run_id, "paused", None, None);
    Ok(())
}

/// Resume a paused run. Emits `script-state` with `state: "running"`.
#[tauri::command]
fn script_resume(
    session_id: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let (_sid, deps) = session_script_deps(&state, session_id)?;
    deps.step_gate.resume();
    let run_id = deps
        .current_run_id
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();
    emit_script_state(&app, &run_id, "running", None, None);
    Ok(())
}

/// Advance a paused run by exactly one command, then re-pause. Emits no
/// state event — the final state is still `paused`, and the UI keeps the
/// paused banner while the stepped command executes.
#[tauri::command]
fn script_step(session_id: Option<String>, state: State<AppState>) -> Result<(), String> {
    let (_sid, deps) = session_script_deps(&state, session_id)?;
    deps.step_gate.step();
    Ok(())
}

/// Returns the run_ids of currently-running scripts/batches. Called by the
/// GUI on mount to re-subscribe after a panel close/reopen.
#[tauri::command]
fn script_active_runs(state: State<AppState>) -> Vec<String> {
    state
        .active_scripts
        .lock()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

#[tauri::command]
fn script_read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("Read {}: {}", path, e))
}

#[tauri::command]
fn script_write_file(path: String, contents: String) -> Result<(), String> {
    std::fs::write(&path, contents).map_err(|e| format!("Write {}: {}", path, e))
}

#[tauri::command]
fn script_list_folder(path: String) -> Result<Vec<ScriptFileInfo>, String> {
    let base = std::path::PathBuf::from(&path);
    if !base.is_dir() {
        return Err(format!("Not a directory: {}", path));
    }
    let mut out = Vec::new();
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let entries =
            std::fs::read_dir(&dir).map_err(|e| format!("Read dir {}: {}", dir.display(), e))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_python_file(&p) {
                let meta = entry.metadata().ok();
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified_ms = meta
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let rel = p
                    .strip_prefix(&base)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .to_string();
                out.push(ScriptFileInfo {
                    relative_path: rel,
                    absolute_path: p.to_string_lossy().to_string(),
                    size_bytes: size,
                    modified_ms,
                });
            }
        }
    }
    out.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(out)
}

/// Write a log of script messages to disk. If `include_html` is true, a
/// sibling `.html` file is written with the same base name.
#[tauri::command]
fn script_save_log(
    path: String,
    messages: Vec<ScriptLogMessage>,
    include_html: bool,
) -> Result<(), String> {
    let mut plain = String::new();
    for m in &messages {
        plain.push_str(&format!("[{}] {}\n", m.level, m.text));
    }
    std::fs::write(&path, plain).map_err(|e| format!("Write {}: {}", path, e))?;

    if include_html {
        let html_path = std::path::PathBuf::from(&path).with_extension("html");
        let mut html = String::new();
        html.push_str("<!doctype html><meta charset=\"utf-8\"><title>Bothwire script log</title>");
        html.push_str("<style>body{background:#1a1a1a;color:#e0e0e0;font-family:ui-monospace,Menlo,monospace;padding:16px;}");
        html.push_str(".info{color:#7abaff;}.warning{color:#e0c050;}.error{color:#ff6b6b;}");
        html.push_str(".pass{color:#8aff8a;}.fail{color:#ff7676;}.stdout{color:#cccccc;}.stderr{color:#ff9a6b;}");
        html.push_str("@media print{body{background:#fff;color:#000;}.info{color:#0050a0;}.stdout{color:#333;}}");
        html.push_str("</style><pre>\n");
        for m in &messages {
            let level_class = match m.level.as_str() {
                "info" | "warning" | "error" | "pass" | "fail" | "stdout" | "stderr" => {
                    m.level.as_str()
                }
                _ => "info",
            };
            let escaped = m
                .text
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            html.push_str(&format!(
                "<span class=\"{}\">[{}] {}</span>\n",
                level_class, m.level, escaped
            ));
        }
        html.push_str("</pre>");
        std::fs::write(&html_path, html)
            .map_err(|e| format!("Write {}: {}", html_path.display(), e))?;
    }
    Ok(())
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BatchReportRow {
    file: String,
    /// "pending" | "running" | "passed" | "failed" | "skipped"
    status: String,
    #[serde(default, rename = "exitCode")]
    exit_code: Option<i32>,
    #[serde(default, rename = "durationMs")]
    duration_ms: Option<u64>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct BatchReportSummary {
    passed: u32,
    failed: u32,
    #[serde(rename = "totalRan")]
    total_ran: u32,
    #[serde(default, rename = "durationMs")]
    duration_ms: Option<u64>,
    /// ISO-8601 timestamp the batch finished at, frontend-generated.
    #[serde(default, rename = "finishedAt")]
    finished_at: Option<String>,
    #[serde(default, rename = "folderPath")]
    folder_path: Option<String>,
}

fn batch_status_glyph(status: &str) -> &'static str {
    match status {
        "passed" => "PASS",
        "failed" => "FAIL",
        "skipped" => "SKIP",
        "running" => "RUN ",
        _ => "    ",
    }
}

fn batch_status_class(status: &str) -> &'static str {
    match status {
        "passed" => "pass",
        "failed" => "fail",
        "skipped" => "warning",
        "running" => "info",
        _ => "stdout",
    }
}

fn format_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{}ms", ms)
    } else {
        format!("{:.1}s", (ms as f64) / 1000.0)
    }
}

/// Render a script batch report (summary + per-file rows + full log) to a
/// plain-text file, and optionally a sibling `.html` with colored rows
/// matching the ScriptPanel palette.
#[tauri::command]
fn save_batch_report(
    path: String,
    summary: BatchReportSummary,
    rows: Vec<BatchReportRow>,
    messages: Vec<ScriptLogMessage>,
    include_html: bool,
) -> Result<(), String> {
    let mut plain = String::new();
    plain.push_str("Bothwire Batch Report\n");
    plain.push_str("====================\n");
    if let Some(folder) = &summary.folder_path {
        plain.push_str(&format!("Folder:   {}\n", folder));
    }
    if let Some(ts) = &summary.finished_at {
        plain.push_str(&format!("Finished: {}\n", ts));
    }
    if let Some(ms) = summary.duration_ms {
        plain.push_str(&format!("Duration: {}\n", format_ms(ms)));
    }
    plain.push_str(&format!(
        "Summary:  {} passed, {} failed, {} total\n\n",
        summary.passed, summary.failed, summary.total_ran
    ));
    plain.push_str("Per-script results\n");
    plain.push_str("------------------\n");
    for r in &rows {
        let dur = r.duration_ms.map(format_ms).unwrap_or_else(|| "-".into());
        let exit = r
            .exit_code
            .map(|c| format!("exit {}", c))
            .unwrap_or_else(|| "-".into());
        plain.push_str(&format!(
            "  [{}] {:<50} {:>8}  {}\n",
            batch_status_glyph(&r.status),
            r.file,
            exit,
            dur,
        ));
    }
    plain.push_str("\nFull log\n");
    plain.push_str("--------\n");
    for m in &messages {
        plain.push_str(&format!("[{}] {}\n", m.level, m.text));
    }
    std::fs::write(&path, &plain).map_err(|e| format!("Write {}: {}", path, e))?;

    if include_html {
        let html_path = std::path::PathBuf::from(&path).with_extension("html");
        let mut html = String::new();
        html.push_str(
            "<!doctype html><meta charset=\"utf-8\"><title>Bothwire batch report</title>",
        );
        html.push_str("<style>body{background:#1a1a1a;color:#e0e0e0;font-family:ui-monospace,Menlo,monospace;padding:16px;}");
        html.push_str("h1,h2{color:#e0e0e0;border-bottom:1px solid #444;padding-bottom:4px;}");
        html.push_str("table{border-collapse:collapse;margin:8px 0;}");
        html.push_str("th,td{padding:2px 12px 2px 0;text-align:left;}");
        html.push_str(".info{color:#7abaff;}.warning{color:#e0c050;}.error{color:#ff6b6b;}");
        html.push_str(".pass{color:#8aff8a;}.fail{color:#ff7676;}.stdout{color:#cccccc;}.stderr{color:#ff9a6b;}");
        html.push_str("@media print{body{background:#fff;color:#000;}h1,h2{color:#000;border-color:#999;}.info{color:#0050a0;}.stdout{color:#333;}}");
        html.push_str("</style>");
        html.push_str("<h1>Bothwire Batch Report</h1>");
        html.push_str("<div>");
        if let Some(folder) = &summary.folder_path {
            html.push_str(&format!(
                "<div>Folder: <code>{}</code></div>",
                html_escape(folder)
            ));
        }
        if let Some(ts) = &summary.finished_at {
            html.push_str(&format!("<div>Finished: {}</div>", html_escape(ts)));
        }
        if let Some(ms) = summary.duration_ms {
            html.push_str(&format!("<div>Duration: {}</div>", format_ms(ms)));
        }
        html.push_str(&format!(
            "<div><span class=\"pass\">{} passed</span>, <span class=\"fail\">{} failed</span>, {} total</div>",
            summary.passed, summary.failed, summary.total_ran
        ));
        html.push_str("</div>");

        html.push_str("<h2>Per-script results</h2>");
        html.push_str("<table><thead><tr><th>Status</th><th>Script</th><th>Exit</th><th>Duration</th></tr></thead><tbody>");
        for r in &rows {
            let dur = r.duration_ms.map(format_ms).unwrap_or_else(|| "-".into());
            let exit = r
                .exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into());
            html.push_str(&format!(
                "<tr><td class=\"{}\">{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                batch_status_class(&r.status),
                r.status.to_uppercase(),
                html_escape(&r.file),
                html_escape(&exit),
                html_escape(&dur),
            ));
        }
        html.push_str("</tbody></table>");

        html.push_str("<h2>Full log</h2><pre>\n");
        for m in &messages {
            let level_class = match m.level.as_str() {
                "info" | "warning" | "error" | "pass" | "fail" | "stdout" | "stderr" => {
                    m.level.as_str()
                }
                _ => "info",
            };
            html.push_str(&format!(
                "<span class=\"{}\">[{}] {}</span>\n",
                level_class,
                m.level,
                html_escape(&m.text),
            ));
        }
        html.push_str("</pre>");
        std::fs::write(&html_path, html)
            .map_err(|e| format!("Write {}: {}", html_path.display(), e))?;
    }
    Ok(())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

// ── Router commands ──────────────────────────────────────────────────────────

#[tauri::command]
fn router_start(config: RouterConfig, state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.start(config)
}

#[tauri::command]
fn router_stop(state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.stop();
    Ok(())
}

#[tauri::command]
fn router_pause(state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.pause()
}

#[tauri::command]
fn router_resume(state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.resume()
}

#[tauri::command]
fn router_emergency_stop(state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.emergency_stop();
    Ok(())
}

#[tauri::command]
fn router_status(state: State<AppState>) -> Result<RouterStatus, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.status())
}

#[tauri::command]
fn router_traffic(since: Option<u64>, state: State<AppState>) -> Result<Vec<TrafficEntry>, String> {
    let engine = state.router_engine.lock().unwrap();
    match since {
        Some(idx) => Ok(engine.traffic_since(idx)),
        None => Ok(engine.traffic()),
    }
}

#[tauri::command]
fn router_clear(state: State<AppState>) -> Result<(), String> {
    let engine = state.router_engine.lock().unwrap();
    engine.clear_traffic();
    Ok(())
}

#[tauri::command]
fn router_hex_dump(
    since_index: Option<usize>,
    state: State<AppState>,
) -> Result<HexDumpResponse, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.hex_dump(since_index))
}

#[tauri::command]
fn router_decoder_list(state: State<AppState>) -> Result<Vec<decoders::DecoderInfo>, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.decoder_list())
}

#[tauri::command]
fn router_decoder_enable(id: String, state: State<AppState>) -> Result<bool, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.decoder_enable(&id))
}

#[tauri::command]
fn router_decoder_disable(id: String, state: State<AppState>) -> Result<bool, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.decoder_disable(&id))
}

#[tauri::command]
fn router_decoder_messages(
    since: Option<u64>,
    limit: Option<usize>,
    state: State<AppState>,
) -> Result<Vec<NumberedMessage>, String> {
    let engine = state.router_engine.lock().unwrap();
    Ok(engine.decoder_messages(since, limit))
}

#[tauri::command]
fn router_decoder_clear(state: State<AppState>) -> Result<(), String> {
    state.router_engine.lock().unwrap().decoder_clear();
    Ok(())
}

// ===========================================================================
// Modbus client commands
// ===========================================================================

fn modbus_err_to_string(err: ModbusClientError) -> String {
    err.to_string()
}

/// Shape of the map that holds live Modbus sessions. Extracted as an alias
/// so helpers can be called with the raw map from tests without needing a
/// `State<AppState>` (which we can't construct outside a Tauri harness).
type ModbusSessionsMap = Arc<Mutex<HashMap<String, ModbusSessionEntry>>>;

fn with_modbus_client_map<T>(
    clients: &ModbusSessionsMap,
    session_id: &str,
    f: impl FnOnce(&Arc<ModbusClient>) -> Result<T, String>,
) -> Result<T, String> {
    let guard = clients.lock().unwrap();
    let entry = guard
        .get(session_id)
        .ok_or_else(|| format!("Modbus session not found: {}", session_id))?;
    let client = entry.client.clone();
    drop(guard);
    f(&client)
}

fn with_modbus_client<T>(
    state: &State<AppState>,
    session_id: &str,
    f: impl FnOnce(&Arc<ModbusClient>) -> Result<T, String>,
) -> Result<T, String> {
    with_modbus_client_map(&state.modbus_clients, session_id, f)
}

/// Short transport label used in session subtitles ("RTU /dev/cu.x @ 19200").
fn modbus_transport_label(kind: ModbusTransportType) -> &'static str {
    match kind {
        ModbusTransportType::SerialRtu => "RTU",
        ModbusTransportType::SerialAscii => "ASCII",
        ModbusTransportType::Tcp => "TCP",
        ModbusTransportType::TcpTunnel => "TCP Tunnel",
    }
}

/// The Modbus registries rendered as `SessionInfoResponse` rows, for the paths
/// that speak the generic session shape — `list_sessions` and the
/// `sessions-changed` broadcast (gh #191).
fn modbus_session_rows(
    clients: &ModbusSessionsMap,
    servers: &ModbusServersMap,
) -> Vec<SessionInfoResponse> {
    modbus_session_summaries(clients, servers)
        .into_iter()
        .map(|s| SessionInfoResponse {
            id: s.id,
            session_type: s.session_type,
            name: s.name,
            port: s.endpoint,
            baud: s.baud,
            connected: s.connected,
            transport: Some(s.transport),
            // Modbus sessions have no ScriptServer, so nothing can attach to
            // them the way a script/CLI/agent attaches to a serial session.
            client_count: 0,
            folder: None,
        })
        .collect()
}

/// Flatten both Modbus registries into the generic session summary the
/// sidebar/tab strip, `list_sessions` and the app control socket all render
/// (gh #191). Client sessions get `sessionType: "modbus"`, servers/simulators
/// `"modbus-server"`.
fn modbus_session_summaries(
    clients: &ModbusSessionsMap,
    servers: &ModbusServersMap,
) -> Vec<app_control_server::ModbusSessionSummary> {
    let mut out: Vec<app_control_server::ModbusSessionSummary> = clients
        .lock()
        .unwrap()
        .values()
        .map(|e| {
            let is_serial = matches!(
                e.config.transport_type,
                ModbusTransportType::SerialRtu | ModbusTransportType::SerialAscii
            );
            app_control_server::ModbusSessionSummary {
                id: e.id.clone(),
                session_type: "modbus".to_string(),
                name: e.name.clone(),
                endpoint: if is_serial {
                    e.config.serial_port.clone()
                } else {
                    format!("{}:{}", e.config.tcp_host, e.config.tcp_port)
                },
                transport: modbus_transport_label(e.config.transport_type).to_string(),
                baud: if is_serial {
                    e.config.serial_config.baud_rate
                } else {
                    0
                },
                unit_id: Some(e.config.unit_id),
                connected: e.client.is_connected(),
            }
        })
        .collect();

    out.extend(servers.lock().unwrap().values().map(|e| {
        app_control_server::ModbusSessionSummary {
            id: e.id.clone(),
            session_type: "modbus-server".to_string(),
            name: e.name.clone(),
            endpoint: e.server.local_addr().to_string(),
            transport: "TCP Server".to_string(),
            baud: 0,
            unit_id: None,
            connected: e.server.is_running(),
        }
    }));

    out
}

/// Connect a new Modbus client session. Returns the new session id.
#[tauri::command]
fn modbus_connect(
    config: ModbusClientConfig,
    name: Option<String>,
    state: State<AppState>,
) -> Result<String, String> {
    // A Modbus serial transport holds the port for the life of the session, so
    // refuse up front when a regular session or another Modbus session already
    // has it open — gh #191.
    if matches!(
        config.transport_type,
        ModbusTransportType::SerialRtu | ModbusTransportType::SerialAscii
    ) && !config.serial_port.is_empty()
    {
        ensure_port_available(&config.serial_port, &state.sessions, &state.modbus_clients)?;
    }

    let client = match config.transport_type {
        ModbusTransportType::SerialRtu => {
            if config.serial_port.is_empty() {
                return Err("serial_port is required for Serial RTU".into());
            }
            let serial = SerialSession::open(&config.serial_port, &config.serial_config)?;
            let transport = SerialRTUTransport::with_default_framing(Arc::new(serial));
            let client = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
            client.set_timeout(Duration::from_millis(config.timeout_ms));
            client.set_retries(config.retries);
            client
        }
        ModbusTransportType::Tcp => {
            if config.tcp_host.is_empty() {
                return Err("tcp_host is required for Modbus TCP".into());
            }
            let transport = ModbusTCPTransport::new(&config.tcp_host, config.tcp_port);
            // Use the same value for connect timeout as request timeout — it's
            // the only deadline the user supplied.
            transport
                .connect(Duration::from_millis(config.timeout_ms))
                .map_err(|e| format!("Failed to connect Modbus TCP: {}", e))?;
            let client = ModbusClient::new(Box::new(transport), TransportKind::Tcp);
            client.set_timeout(Duration::from_millis(config.timeout_ms));
            client.set_retries(config.retries);
            client
        }
        ModbusTransportType::SerialAscii => {
            if config.serial_port.is_empty() {
                return Err("serial_port is required for Serial ASCII".into());
            }
            let serial = SerialSession::open(&config.serial_port, &config.serial_config)?;
            let transport = SerialASCIITransport::new(Arc::new(serial));
            let client = ModbusClient::new(Box::new(transport), TransportKind::Ascii);
            client.set_timeout(Duration::from_millis(config.timeout_ms));
            client.set_retries(config.retries);
            client
        }
        ModbusTransportType::TcpTunnel => {
            if config.tcp_host.is_empty() {
                return Err("tcp_host is required for TCP Tunnel".into());
            }
            let transport = ModbusTCPTunnelTransport::new(&config.tcp_host, config.tcp_port);
            transport
                .connect(Duration::from_millis(config.timeout_ms))
                .map_err(|e| format!("Failed to connect TCP Tunnel: {}", e))?;
            // TcpTunnel carries RTU frames — use the RTU TransportKind so
            // the frame log formats them as raw RTU (no MBAP expected).
            let client = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
            client.set_timeout(Duration::from_millis(config.timeout_ms));
            client.set_retries(config.retries);
            client
        }
    };

    let session_id = uuid::Uuid::new_v4().to_string();
    let display_name = name.unwrap_or_else(|| {
        format!(
            "Modbus {} @ {}",
            config.unit_id,
            if config.serial_port.is_empty() {
                config.tcp_host.clone()
            } else {
                config.serial_port.clone()
            }
        )
    });

    let entry = ModbusSessionEntry {
        id: session_id.clone(),
        name: display_name,
        config,
        client,
    };

    state
        .modbus_clients
        .lock()
        .unwrap()
        .insert(session_id.clone(), entry);

    Ok(session_id)
}

#[tauri::command]
fn modbus_disconnect(session_id: String, state: State<AppState>) -> Result<(), String> {
    let entry = state.modbus_clients.lock().unwrap().remove(&session_id);
    if let Some(entry) = entry {
        entry.client.stop_polling();
        // Dropping `entry` here drops the client and transport, which drops
        // the Arc<SerialSession>. SerialSession::Drop closes the port.
        Ok(())
    } else {
        Err(format!("Modbus session not found: {}", session_id))
    }
}

#[tauri::command]
fn modbus_sessions_list(state: State<AppState>) -> Vec<ModbusSessionInfo> {
    state
        .modbus_clients
        .lock()
        .unwrap()
        .values()
        .map(ModbusSessionInfo::from)
        .collect()
}

#[tauri::command]
fn modbus_read_holding_registers(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    quantity: u16,
    state: State<AppState>,
) -> Result<Vec<RegisterValue>, String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .read_holding_registers(unit_id, start_address, quantity)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_read_input_registers(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    quantity: u16,
    state: State<AppState>,
) -> Result<Vec<RegisterValue>, String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .read_input_registers(unit_id, start_address, quantity)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_read_coils(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    quantity: u16,
    state: State<AppState>,
) -> Result<Vec<bool>, String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .read_coils(unit_id, start_address, quantity)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_read_discrete_inputs(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    quantity: u16,
    state: State<AppState>,
) -> Result<Vec<bool>, String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .read_discrete_inputs(unit_id, start_address, quantity)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_read_exception_status(
    session_id: String,
    unit_id: u8,
    state: State<AppState>,
) -> Result<u8, String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .read_exception_status(unit_id)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_write_single_coil(
    session_id: String,
    unit_id: u8,
    address: u16,
    value: bool,
    state: State<AppState>,
) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .write_single_coil(unit_id, address, value)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_write_single_register(
    session_id: String,
    unit_id: u8,
    address: u16,
    value: u16,
    state: State<AppState>,
) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .write_single_register(unit_id, address, value)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_write_multiple_coils(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    values: Vec<bool>,
    state: State<AppState>,
) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .write_multiple_coils(unit_id, start_address, &values)
            .map_err(modbus_err_to_string)
    })
}

#[tauri::command]
fn modbus_write_multiple_registers(
    session_id: String,
    unit_id: u8,
    start_address: u16,
    values: Vec<u16>,
    state: State<AppState>,
) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client
            .write_multiple_registers(unit_id, start_address, &values)
            .map_err(modbus_err_to_string)
    })
}

/// Payload emitted to the frontend on each successful poll tick.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ModbusDataChangedEvent {
    session_id: String,
    /// Register results flattened across all targets.
    registers: Vec<RegisterValue>,
    /// Coil results flattened across coil-reading targets.
    coils: Vec<bool>,
}

/// Payload emitted if a poll tick's request fails.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ModbusPollErrorEvent {
    session_id: String,
    error: String,
}

/// Outcome of a single poll tick — used by the production code to emit one
/// of two events, and by tests to assert which would have fired without
/// needing a real Tauri `AppHandle`.
#[derive(Debug, Clone, PartialEq)]
enum PollTickOutcome {
    Data {
        registers: Vec<RegisterValue>,
        coils: Vec<bool>,
    },
    Error(String),
}

/// Run one poll cycle against `client` across the given `targets`, routing
/// each target to the appropriate read method by function code. Halts on the
/// first target that fails and returns a `PollTickOutcome::Error` — callers
/// map that to the `modbus-poll-error` event.
fn run_poll_tick(client: &ModbusClient, targets: &[PollTarget]) -> PollTickOutcome {
    let mut registers: Vec<RegisterValue> = Vec::new();
    let mut coils: Vec<bool> = Vec::new();
    for t in targets {
        let res = match t.function_code & 0x7F {
            0x01 => client
                .read_coils(t.unit_id, t.start_address, t.quantity)
                .map(|bits| coils.extend(bits)),
            0x02 => client
                .read_discrete_inputs(t.unit_id, t.start_address, t.quantity)
                .map(|bits| coils.extend(bits)),
            0x03 => client
                .read_holding_registers(t.unit_id, t.start_address, t.quantity)
                .map(|regs| registers.extend(regs)),
            0x04 => client
                .read_input_registers(t.unit_id, t.start_address, t.quantity)
                .map(|regs| registers.extend(regs)),
            other => Err(ModbusClientError::Transport(
                modbus::transport::ModbusTransportError::SendFailed(format!(
                    "Unsupported poll function code 0x{:02X}",
                    other
                )),
            )),
        };
        if let Err(err) = res {
            return PollTickOutcome::Error(err.to_string());
        }
    }
    PollTickOutcome::Data { registers, coils }
}

#[tauri::command]
fn modbus_poll_start(
    session_id: String,
    targets: Vec<PollTarget>,
    interval_ms: u64,
    state: State<AppState>,
    app: AppHandle,
) -> Result<bool, String> {
    let client = {
        let guard = state.modbus_clients.lock().unwrap();
        guard
            .get(&session_id)
            .map(|e| e.client.clone())
            .ok_or_else(|| format!("Modbus session not found: {}", session_id))?
    };

    let session_id_for_tick = session_id.clone();
    let app_for_tick = app.clone();

    let started = client.start_polling(Duration::from_millis(interval_ms.max(10)), move |c| {
        match run_poll_tick(c, &targets) {
            PollTickOutcome::Data { registers, coils } => {
                let _ = app_for_tick.emit(
                    "modbus-data-changed",
                    ModbusDataChangedEvent {
                        session_id: session_id_for_tick.clone(),
                        registers,
                        coils,
                    },
                );
            }
            PollTickOutcome::Error(error) => {
                let _ = app_for_tick.emit(
                    "modbus-poll-error",
                    ModbusPollErrorEvent {
                        session_id: session_id_for_tick.clone(),
                        error,
                    },
                );
            }
        }
    });

    Ok(started)
}

#[tauri::command]
fn modbus_poll_stop(session_id: String, state: State<AppState>) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client.stop_polling();
        Ok(())
    })
}

#[tauri::command]
fn modbus_frame_log(
    session_id: String,
    state: State<AppState>,
) -> Result<Vec<ModbusFrameLogEntry>, String> {
    with_modbus_client(&state, &session_id, |client| Ok(client.frame_log()))
}

#[tauri::command]
fn modbus_clear_frame_log(session_id: String, state: State<AppState>) -> Result<(), String> {
    with_modbus_client(&state, &session_id, |client| {
        client.clear_frame_log();
        Ok(())
    })
}

// ===========================================================================
// Modbus server (simulator) commands
// ===========================================================================

/// Cap on how many frames the server frame log retains per session.
const MODBUS_SERVER_LOG_CAP: usize = 1000;

/// Shape of the map that holds live Modbus server sessions. Extracted as an
/// alias so the helpers below can be unit-tested with the raw map (no
/// `State<AppState>`, which can't be built outside a Tauri harness).
type ModbusServersMap = Arc<Mutex<HashMap<String, ModbusServerEntry>>>;

/// Start a Modbus TCP server (simulator) bound per `config`, wiring its
/// request/response observer into a fresh frame log. Returns the new server's
/// `ModbusServerInfo` (including the actually-bound address).
fn start_server_in_map(
    servers: &ModbusServersMap,
    config: ModbusServerConfig,
    name: Option<String>,
) -> Result<ModbusServerInfo, String> {
    let frame_log: Arc<Mutex<std::collections::VecDeque<ModbusFrameLogEntry>>> =
        Arc::new(Mutex::new(std::collections::VecDeque::new()));

    let log_for_obs = frame_log.clone();
    let observer: FrameObserver = Box::new(move |dir, frame| {
        if let Some(entry) = mbap_frame_to_log_entry(dir, frame) {
            let mut guard = log_for_obs.lock().unwrap();
            guard.push_back(entry);
            while guard.len() > MODBUS_SERVER_LOG_CAP {
                guard.pop_front();
            }
        }
    });

    let bind_addr = format!("{}:{}", config.bind_host, config.bind_port);
    let server = ModbusTcpServer::start(&bind_addr, DataTable::new(), Some(observer))
        .map_err(|e| format!("Failed to bind Modbus server on {}: {}", bind_addr, e))?;

    let id = uuid::Uuid::new_v4().to_string();
    let bound = server.local_addr().to_string();
    let display_name = name.unwrap_or_else(|| format!("Modbus Server @ {}", bound));

    let entry = ModbusServerEntry {
        id: id.clone(),
        name: display_name,
        config,
        server,
        frame_log,
    };
    let info = ModbusServerInfo::from(&entry);
    servers.lock().unwrap().insert(id, entry);
    Ok(info)
}

/// Stop and remove a running server. Dropping the entry stops the accept
/// thread and closes the listener.
fn stop_server_in_map(servers: &ModbusServersMap, server_id: &str) -> Result<(), String> {
    let entry = servers.lock().unwrap().remove(server_id);
    match entry {
        Some(entry) => {
            entry.server.stop();
            Ok(())
        }
        None => Err(format!("Modbus server not found: {}", server_id)),
    }
}

/// Snapshot every running server.
fn server_status_from_map(servers: &ModbusServersMap) -> Vec<ModbusServerInfo> {
    servers
        .lock()
        .unwrap()
        .values()
        .map(ModbusServerInfo::from)
        .collect()
}

/// Write a block of values into one of a server's data stores. Coils/discrete
/// inputs treat any non-zero value as `true`.
fn set_registers_in_map(
    servers: &ModbusServersMap,
    server_id: &str,
    kind: ModbusRegisterKind,
    start_address: u16,
    values: &[u16],
) -> Result<(), String> {
    let guard = servers.lock().unwrap();
    let entry = guard
        .get(server_id)
        .ok_or_else(|| format!("Modbus server not found: {}", server_id))?;
    let table = entry.server.data_table();
    let ok = match kind {
        ModbusRegisterKind::Holding => table.write_holding(start_address, values),
        ModbusRegisterKind::Input => table.seed_input(start_address, values),
        ModbusRegisterKind::Coil => {
            let bits: Vec<bool> = values.iter().map(|v| *v != 0).collect();
            table.write_coils(start_address, &bits)
        }
        ModbusRegisterKind::Discrete => {
            let bits: Vec<bool> = values.iter().map(|v| *v != 0).collect();
            table.seed_discrete(start_address, &bits)
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "Address range out of bounds: start={} count={}",
            start_address,
            values.len()
        ))
    }
}

/// Read back a block of values from one of a server's data stores. Coils and
/// discrete inputs are returned as 0/1.
fn get_registers_in_map(
    servers: &ModbusServersMap,
    server_id: &str,
    kind: ModbusRegisterKind,
    start_address: u16,
    quantity: u16,
) -> Result<Vec<u16>, String> {
    let guard = servers.lock().unwrap();
    let entry = guard
        .get(server_id)
        .ok_or_else(|| format!("Modbus server not found: {}", server_id))?;
    let table = entry.server.data_table();
    let result = match kind {
        ModbusRegisterKind::Holding => table.read_holding(start_address, quantity),
        ModbusRegisterKind::Input => table.read_input(start_address, quantity),
        ModbusRegisterKind::Coil => table
            .read_coils(start_address, quantity)
            .map(|bits| bits.iter().map(|b| *b as u16).collect()),
        ModbusRegisterKind::Discrete => table
            .read_discrete(start_address, quantity)
            .map(|bits| bits.iter().map(|b| *b as u16).collect()),
    };
    result.ok_or_else(|| {
        format!(
            "Address range out of bounds: start={} quantity={}",
            start_address, quantity
        )
    })
}

/// Snapshot a server's frame log.
fn server_frame_log_from_map(
    servers: &ModbusServersMap,
    server_id: &str,
) -> Result<Vec<ModbusFrameLogEntry>, String> {
    let guard = servers.lock().unwrap();
    let entry = guard
        .get(server_id)
        .ok_or_else(|| format!("Modbus server not found: {}", server_id))?;
    let log = entry.frame_log.lock().unwrap().iter().cloned().collect();
    Ok(log)
}

/// Clear a server's frame log.
fn clear_server_frame_log_in_map(
    servers: &ModbusServersMap,
    server_id: &str,
) -> Result<(), String> {
    let guard = servers.lock().unwrap();
    let entry = guard
        .get(server_id)
        .ok_or_else(|| format!("Modbus server not found: {}", server_id))?;
    entry.frame_log.lock().unwrap().clear();
    Ok(())
}

/// Start a Modbus TCP server (simulator). Returns the new server's info.
#[tauri::command]
fn modbus_server_start(
    config: ModbusServerConfig,
    name: Option<String>,
    state: State<AppState>,
) -> Result<ModbusServerInfo, String> {
    start_server_in_map(&state.modbus_servers, config, name)
}

/// Stop and remove a running Modbus server.
#[tauri::command]
fn modbus_server_stop(server_id: String, state: State<AppState>) -> Result<(), String> {
    stop_server_in_map(&state.modbus_servers, &server_id)
}

/// List every running Modbus server with live connection/request counters.
#[tauri::command]
fn modbus_server_status(state: State<AppState>) -> Vec<ModbusServerInfo> {
    server_status_from_map(&state.modbus_servers)
}

/// Write a block of values into one of a server's data stores.
#[tauri::command]
fn modbus_server_set_registers(
    server_id: String,
    kind: ModbusRegisterKind,
    start_address: u16,
    values: Vec<u16>,
    state: State<AppState>,
) -> Result<(), String> {
    set_registers_in_map(
        &state.modbus_servers,
        &server_id,
        kind,
        start_address,
        &values,
    )
}

/// Read back a block of values from one of a server's data stores.
#[tauri::command]
fn modbus_server_get_registers(
    server_id: String,
    kind: ModbusRegisterKind,
    start_address: u16,
    quantity: u16,
    state: State<AppState>,
) -> Result<Vec<u16>, String> {
    get_registers_in_map(
        &state.modbus_servers,
        &server_id,
        kind,
        start_address,
        quantity,
    )
}

/// Snapshot a server's request/response frame log.
#[tauri::command]
fn modbus_server_frame_log(
    server_id: String,
    state: State<AppState>,
) -> Result<Vec<ModbusFrameLogEntry>, String> {
    server_frame_log_from_map(&state.modbus_servers, &server_id)
}

/// Clear a server's frame log.
#[tauri::command]
fn modbus_server_clear_frame_log(server_id: String, state: State<AppState>) -> Result<(), String> {
    clear_server_frame_log_in_map(&state.modbus_servers, &server_id)
}

#[tauri::command]
fn modbus_profiles_list(state: State<AppState>) -> Vec<ModbusDeviceProfile> {
    state.modbus_profile_store.lock().unwrap().list()
}

#[tauri::command]
fn modbus_profile_save(profile: ModbusDeviceProfile, state: State<AppState>) -> Result<(), String> {
    let mut store = state.modbus_profile_store.lock().unwrap();
    store.add(profile);
    store.save()
}

#[tauri::command]
fn modbus_profile_delete(id: String, state: State<AppState>) -> Result<bool, String> {
    let mut store = state.modbus_profile_store.lock().unwrap();
    let removed = store.remove(&id);
    if removed {
        store.save()?;
    }
    Ok(removed)
}

#[tauri::command]
fn modbus_profile_mark_used(id: String, state: State<AppState>) -> Result<bool, String> {
    let mut store = state.modbus_profile_store.lock().unwrap();
    let ok = store.mark_used(&id);
    if ok {
        store.save()?;
    }
    Ok(ok)
}

/// Menu-item ID prefix for macro accelerators. `macro_run_1` … `macro_run_9`
/// are bound to `CmdOrCtrl+1` … `CmdOrCtrl+9` and look up the macro whose
/// `shortcut_number` matches the slot at fire time.
const MACRO_MENU_ID_PREFIX: &str = "macro_run_";

/// Build the native application menu. The "Macros" submenu holds Ctrl/Cmd+1–9
/// accelerators. Macro names aren't shown here because the menu is built once
/// at startup; users see live names in the Macros popover.
///
/// macOS gets the standard menus as well, since a custom menu replaces Tauri's
/// default one and AppKit takes Cmd+C, Cmd+V, Cmd+A and Cmd+Q from it (gh #362).
/// Not Close Window: its Cmd+W is Bothwire's Close Session.
///
/// Do not add them on Linux or Windows. Their shortcuts use Ctrl there, and a
/// menu sees the key before the terminal does, so Ctrl+C would never reach the
/// device.
#[doc(hidden)] // public for tests/app_menu.rs
pub fn build_app_menu<R: Runtime>(handle: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let mut macro_submenu = SubmenuBuilder::new(handle, "Macros");
    for i in 1u32..=9 {
        let item = MenuItemBuilder::with_id(
            format!("{}{}", MACRO_MENU_ID_PREFIX, i),
            format!("Run Macro {}", i),
        )
        .accelerator(format!("CmdOrCtrl+{}", i))
        .build(handle)?;
        macro_submenu = macro_submenu.item(&item);
    }
    let macro_submenu = macro_submenu.build()?;

    #[cfg(not(target_os = "macos"))]
    return MenuBuilder::new(handle).item(&macro_submenu).build();

    #[cfg(target_os = "macos")]
    {
        use tauri::menu::{AboutMetadata, WINDOW_SUBMENU_ID};
        let package = handle.package_info();
        let app_submenu = SubmenuBuilder::new(handle, &package.name)
            .about(Some(AboutMetadata {
                name: Some(package.name.clone()),
                version: Some(package.version.to_string()),
                ..Default::default()
            }))
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        let edit_submenu = SubmenuBuilder::new(handle, "Edit")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .select_all()
            .build()?;
        // The ID makes AppKit list the open windows here.
        let window_submenu = SubmenuBuilder::with_id(handle, WINDOW_SUBMENU_ID, "Window")
            .minimize()
            .maximize()
            .fullscreen()
            .build()?;
        MenuBuilder::new(handle)
            .items(&[&app_submenu, &edit_submenu, &macro_submenu, &window_submenu])
            .build()
    }
}

/// Dispatch native menu events. For `macro_run_N` IDs, look up the macro whose
/// `shortcut_number` is `N` and run it in a background thread so macro delays
/// don't block the UI event loop.
fn handle_menu_event<R: Runtime>(app: &AppHandle<R>, event: tauri::menu::MenuEvent) {
    let id = event.id().as_ref().to_string();
    let Some(num_str) = id.strip_prefix(MACRO_MENU_ID_PREFIX) else {
        return;
    };
    let Ok(slot) = num_str.parse::<u32>() else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let macro_id = {
            let store = state.macro_store.lock().unwrap();
            store.get_by_shortcut(slot).map(|m| m.id.clone())
        };
        if let Some(mid) = macro_id {
            let shown = state.window_session_id.lock().unwrap().clone();
            let result = match shown {
                Some(sid) => run_macro_by_id(&state, &mid, Some(sid)),
                None => Err("No terminal session is on screen".to_string()),
            };
            if let Err(e) = result {
                log::warn!("Macro slot {} failed: {}", slot, e);
            }
        } else {
            log::debug!("Macro slot {} fired but no macro is assigned", slot);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Before anything reads or writes a config file (gh #368).
    let import = upgrade::import_old_config_and_say_so();

    let state = AppState::load_from_config_dir();
    state.config_problems.iter().for_each(Problem::say);

    let plugins_dir = decoder_plugins_dir();
    let json_plugin_defs = decoders::json_plugin::scan_plugins_dir(&plugins_dir);
    if !json_plugin_defs.is_empty() {
        log::info!(
            "Loaded {} JSON decoder plugin(s) from {}",
            json_plugin_defs.len(),
            plugins_dir.display()
        );
    }
    let protocol_dict_defs =
        decoders::protocol_dictionary::scan_protocol_dictionaries(&plugins_dir);
    if !protocol_dict_defs.is_empty() {
        log::info!(
            "Loaded {} protocol dictionary/dictionaries from {}",
            protocol_dict_defs.len(),
            plugins_dir.display()
        );
    }

    tauri::Builder::default()
        .menu(build_app_menu)
        .on_menu_event(handle_menu_event)
        .manage(AppState {
            json_plugin_defs: Arc::new(Mutex::new(json_plugin_defs)),
            protocol_dict_defs: Arc::new(Mutex::new(protocol_dict_defs)),
            ..state
        })
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            list_ports,
            list_bus_devices,
            connect,
            connect_shell,
            connect_ssh,
            report_folder,
            resize_terminal,
            disconnect,
            send_data,
            send_hex,
            modem_status,
            set_dtr,
            set_rts,
            send_break,
            session_status,
            list_sessions,
            discover_external_sessions,
            external_follow_start,
            external_follow_stop,
            external_session_send,
            external_session_break,
            external_session_activity,
            session_activity,
            all_sessions_activity,
            save_activity_report,
            external_session_shutdown,
            set_auto_reconnect,
            get_auto_reconnect,
            reconnect_session,
            select_session,
            close_session,
            set_line_ending,
            get_line_ending,
            set_local_echo,
            get_local_echo,
            set_font_size,
            get_font_size,
            set_scrollback,
            get_scrollback,
            send_file,
            hex_dump,
            hex_clear,
            decoder_list,
            decoder_enable,
            decoder_disable,
            decoder_messages,
            decoder_clear,
            log_start,
            log_stop,
            log_status,
            json_plugins_list,
            json_plugin_import,
            json_plugin_delete,
            protocol_dictionaries_list,
            protocol_dictionary_import,
            protocol_dictionary_delete,
            macro_list,
            macro_save,
            macro_delete,
            macro_run,
            transfer_status,
            transfer_start,
            transfer_cancel,
            profile_list,
            profile_save,
            profile_delete,
            profile_connect,
            get_settings,
            get_config_problems,
            update_settings,
            reset_settings,
            update_batch_config,
            router_start,
            router_stop,
            router_pause,
            router_resume,
            router_emergency_stop,
            router_status,
            router_traffic,
            router_clear,
            router_hex_dump,
            router_decoder_list,
            router_decoder_enable,
            router_decoder_disable,
            router_decoder_messages,
            router_decoder_clear,
            modbus_connect,
            modbus_disconnect,
            modbus_sessions_list,
            modbus_read_holding_registers,
            modbus_read_input_registers,
            modbus_read_coils,
            modbus_read_discrete_inputs,
            modbus_read_exception_status,
            modbus_write_single_coil,
            modbus_write_single_register,
            modbus_write_multiple_coils,
            modbus_write_multiple_registers,
            modbus_poll_start,
            modbus_poll_stop,
            modbus_frame_log,
            modbus_clear_frame_log,
            modbus_server_start,
            modbus_server_stop,
            modbus_server_status,
            modbus_server_set_registers,
            modbus_server_get_registers,
            modbus_server_frame_log,
            modbus_server_clear_frame_log,
            modbus_profiles_list,
            modbus_profile_save,
            modbus_profile_delete,
            modbus_profile_mark_used,
            script_run,
            script_batch_run,
            script_stop,
            script_continue,
            script_pause,
            script_resume,
            script_step,
            script_active_runs,
            script_read_file,
            script_write_file,
            script_list_folder,
            script_save_log,
            save_batch_report,
        ])
        .setup(move |app| {
            // Someone who starts the app from the Dock never sees stderr.
            if let Some(report) = import.filter(|r| r.needs_attention) {
                app.dialog()
                    .message(report.text)
                    .title("Bothwire")
                    .kind(tauri_plugin_dialog::MessageDialogKind::Warning)
                    .show(|_| {});
            }

            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }

            // Start the app-level control server (/tmp/bothwire-app.sock).
            // Share Arc-clones of the pieces of AppState the server reads
            // from, plus inject session-creation callbacks so the server
            // can drive the same code paths the GUI uses (including the
            // AppHandle-requiring reader setup and status poller) without
            // duplicating logic.
            let state: State<AppState> = app.state();
            let saved_settings = state.settings_store.lock().unwrap().get();
            apply_live_settings(&state, &saved_settings);
            let sessions = state.sessions.clone();
            let active = state.active_session_id.clone();
            let line_ending = state.line_ending.clone();
            let json_plugin_defs = state.json_plugin_defs.clone();
            let protocol_dict_defs = state.protocol_dict_defs.clone();

            let create_serial_app = app.handle().clone();
            let create_serial_sessions = sessions.clone();
            let create_serial_le = line_ending.clone();
            let create_serial_json = json_plugin_defs.clone();
            let create_serial_dicts = protocol_dict_defs.clone();
            let create_serial_modbus = state.modbus_clients.clone();
            let create_serial_settings = state.settings.clone();
            let create_serial: app_control_server::CreateSerialFn =
                Arc::new(move |params: app_control_server::CreateSerialParams| {
                    let auto_reconnect_default =
                        create_serial_settings.lock().unwrap().auto_reconnect;
                    create_serial_session_impl(
                        params,
                        &create_serial_sessions,
                        &create_serial_le,
                        &create_serial_json,
                        &create_serial_dicts,
                        &create_serial_modbus,
                        &create_serial_app,
                        auto_reconnect_default,
                    )
                });

            let create_shell_app = app.handle().clone();
            let create_shell_sessions = sessions.clone();
            let create_shell_le = line_ending.clone();
            let create_shell_json = json_plugin_defs.clone();
            let create_shell_dicts = protocol_dict_defs.clone();
            let create_shell: app_control_server::CreateShellFn = Arc::new(move || {
                create_shell_session_impl(
                    &create_shell_sessions,
                    &create_shell_le,
                    &create_shell_json,
                    &create_shell_dicts,
                    &create_shell_app,
                )
            });

            // Lets `list_sessions` over the control socket report Modbus
            // client/server connections alongside regular sessions (gh #191).
            let modbus_clients_for_list = state.modbus_clients.clone();
            let modbus_servers_for_list = state.modbus_servers.clone();
            let modbus_sessions: app_control_server::ModbusSessionsFn = Arc::new(move || {
                modbus_session_summaries(&modbus_clients_for_list, &modbus_servers_for_list)
            });

            // The server closes sessions itself (rather than through a
            // creation callback), so it needs its own way to tell the GUI the
            // list changed (gh #178).
            let notify_app = app.handle().clone();
            let notify_sessions = sessions.clone();
            let notify_sessions_changed: app_control_server::NotifySessionsChangedFn =
                Arc::new(move || emit_sessions_changed(&notify_app, &notify_sessions));

            let deps = Arc::new(AppControlDeps {
                sessions,
                active_session_id: active,
                profile_store: state.profile_store.clone(),
                create_serial: Some(create_serial),
                create_shell: Some(create_shell),
                json_plugin_defs,
                protocol_dict_defs,
                router_engine: Some(state.router_engine.clone()),
                modbus_sessions: Some(modbus_sessions),
                notify_sessions_changed: Some(notify_sessions_changed),
            });
            let mut server = AppControlServer::new();
            server.start(deps);
            app.manage(Mutex::new(server));

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Bothwire UI");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use tempfile::TempDir;

    /// Returns the state together with the temp dir backing its on-disk stores.
    /// Bind the guard for the whole test: the stores write into this dir, and
    /// dropping the guard removes it even if an assert unwinds.
    fn make_test_state() -> (AppState, TempDir) {
        let tmp = tempfile::Builder::new()
            .prefix("bothwire-test-state-")
            .tempdir()
            .unwrap();
        (load_test_state(&tmp), tmp)
    }

    /// The state the app starts with when `dir` is its config directory.
    fn load_test_state(dir: &TempDir) -> AppState {
        AppState::load(
            |name| dir.path().join(name),
            dir.path().join("settings.json"),
        )
    }

    /// gh #422. The variables belong to the whole process, so the app's part runs
    /// in one of its own: this same test again, with them set.
    #[test]
    fn the_app_keeps_every_file_in_bothwire_config_dir() {
        const NAME: &str = "tests::the_app_keeps_every_file_in_bothwire_config_dir";
        const IN_CHILD: &str = "BOTHWIRE_TEST_CONFIG_DIR_CHILD";
        if std::env::var_os(IN_CHILD).is_some() {
            let state = AppState::load_from_config_dir();
            state.settings_store.lock().unwrap().save().unwrap();
            state.profile_store.lock().unwrap().save().unwrap();
            state.macro_store.lock().unwrap().save().unwrap();
            state.modbus_profile_store.lock().unwrap().save().unwrap();
            std::fs::create_dir_all(decoder_plugins_dir()).unwrap();
            return;
        }

        let names = |dir: &std::path::Path| {
            let entries = std::fs::read_dir(dir).unwrap();
            let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let stores = [
            "decoders",
            "macros.json",
            "modbus-clients.json",
            "profiles.json",
        ];
        // `BOTHWIRE_SETTINGS_FILE`: unset, empty (the same), and a file of its own.
        for settings_file in [None, Some(""), Some("own.json")] {
            let home = tempfile::tempdir().unwrap();
            let dir = home.path().join("dev");
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([NAME, "--exact"])
                .env(IN_CHILD, "1")
                .env("HOME", home.path())
                .env("XDG_CONFIG_HOME", home.path().join(".config"))
                .env("BOTHWIRE_CONFIG_DIR", &dir)
                .env_remove("BOTHWIRE_SETTINGS_FILE");
            if let Some(name) = settings_file {
                let own = home.path().join(name);
                let value = if name.is_empty() {
                    "".as_ref()
                } else {
                    own.as_os_str()
                };
                child.env("BOTHWIRE_SETTINGS_FILE", value);
            }
            let out = child.output().unwrap();
            assert!(out.status.success(), "{out:?}");

            let mut expected = stores.to_vec();
            if settings_file == Some("own.json") {
                assert_eq!(names(home.path()), ["dev", "own.json"]);
            } else {
                assert_eq!(names(home.path()), ["dev"]);
                expected.push("settings.json");
            }
            assert_eq!(names(&dir), expected);
        }
    }

    /// An open session on a pretend port that never answers, and what it is sent.
    fn add_silent_session(state: &AppState) -> (Arc<ReceiveBuffer>, Arc<Mutex<Vec<u8>>>) {
        let (serial, sent) = test_port::session(|_| {});
        let mut entry = SessionEntry::new("a".into(), "/dev/fake".into(), 115200, serial);
        let buffer = Arc::new(ReceiveBuffer::new());
        entry.receive_buffer = Some(buffer.clone());
        state.sessions.lock().unwrap().insert("a".into(), entry);
        (buffer, sent)
    }

    /// Run a macro in that session that sends `text`.
    fn run_macro(state: &AppState, text: &str) {
        state.macro_store.lock().unwrap().add(macros::Macro {
            id: "m".into(),
            name: "m".into(),
            actions: vec![macros::MacroAction {
                action_type: "send".into(),
                text: Some(text.into()),
                delay_ms: None,
            }],
            shortcut_number: None,
        });
        run_macro_by_id(state, "m", Some("a".into())).unwrap();
    }

    /// Whether `OK` is in what arrived since the last send.
    fn answered(buffer: &ReceiveBuffer) -> bool {
        let from = receive_buffer::WaitFrom::At(buffer.last_send());
        let waited = buffer.wait_literal("OK", from, Duration::ZERO, false);
        waited.matched.is_some()
    }

    #[test]
    fn what_the_app_sends_counts_as_the_sessions_last_send() {
        // gh #408: hex and files go through `send_to_session`.
        let (state, _dir) = make_test_state();
        let (buffer, _) = add_silent_session(&state);

        buffer.feed(b"OK");
        assert!(answered(&buffer), "nothing was sent yet");
        send_to_session(&state.sessions, "a", b"AT\r", "gone").unwrap();
        assert!(!answered(&buffer));

        buffer.feed(b"OK");
        run_macro(&state, r"AT\r");
        assert!(!answered(&buffer));

        buffer.feed(b"OK");
        send_typed(&state.sessions, "a", b"A").unwrap();
        assert!(!answered(&buffer));

        buffer.feed(b"OK");
        transfer_port(&state.sessions.lock().unwrap()["a"]).unwrap();
        assert!(!answered(&buffer));
    }

    /// Put a serial session with the AT decoder on in the registry, and read its port.
    fn start_at_session(serial: SerialSession) -> (SessionsMap, rx_coalescer::RxCoalescer) {
        let entry = SessionEntry::new("a".into(), "/dev/fake".into(), 115200, serial);
        entry.decoder_engine.lock().unwrap().enable("at-commands");
        let sessions: SessionsMap = Arc::default();
        let coalescer = rx_coalescer::RxCoalescer::start(Duration::from_millis(5), |_| {});
        let reader = make_reader_callback(
            sessions.clone(),
            "a",
            Arc::new(Mutex::new(LineEnding::Raw)),
            Arc::new(ReceiveBuffer::new()),
            coalescer.pusher(),
        );
        register_and_start_reader(&sessions, entry, reader);
        (sessions, coalescer)
    }

    /// What the decoder pane and the hex view list, in their order.
    fn listed(sessions: &SessionsMap) -> (Vec<String>, Vec<String>) {
        let (hex, decoders) = {
            let sessions = sessions.lock().unwrap();
            let entry = &sessions["a"];
            (entry.hex_store.clone(), entry.decoder_engine.clone())
        };
        let messages = decoders.lock().unwrap().messages(None, None);
        let mut hex = hex.lock().unwrap();
        hex.flush_pending();
        (
            messages.into_iter().map(|m| m.summary).collect(),
            hex.entries()
                .iter()
                .map(|e| format!("{} {}", e.direction, String::from_utf8_lossy(&e.bytes)))
                .collect(),
        )
    }

    fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
        let started = std::time::Instant::now();
        while !done() {
            if started.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// The device's answer is in while the sender has not got further than the write
    /// (gh #418).
    #[test]
    fn a_command_is_listed_before_an_answer_that_overtakes_the_sender() {
        let line = test_port::Line::default();
        let received: Arc<std::sync::OnceLock<Arc<Mutex<decoders::DecoderEngine>>>> =
            Arc::default();
        let (said, decoders) = (line.said.clone(), received.clone());
        let (serial, _) = test_port::session_on(line, move |_| {
            said.lock().unwrap().extend_from_slice(b"OK\r\n");
            // Hold the sender up for as long as the reader needs to record the answer.
            wait_until(Duration::from_millis(300), || {
                let decoders = decoders.get().unwrap().lock().unwrap();
                !decoders.messages(None, None).is_empty()
            });
        });
        let (sessions, coalescer) = start_at_session(serial);
        let decoders = sessions.lock().unwrap()["a"].decoder_engine.clone();
        assert!(received.set(decoders).is_ok());

        send_to_session(&sessions, "a", b"AT+CSQ\r", "gone").unwrap();
        wait_until(Duration::from_secs(3), || listed(&sessions).0.len() == 2);
        let (messages, rows) = listed(&sessions);
        assert_eq!(messages, ["Command: AT+CSQ", "OK"]);
        assert_eq!(rows, ["TX AT+CSQ\r", "RX OK\r\n"]);
        sessions.lock().unwrap().get_mut("a").unwrap().shutdown();
        coalescer.stop();
    }

    /// While the device holds a command back, what it says is listed at once, and so
    /// before the command. Windows waits inside the write, where the port cannot be read
    /// either.
    #[cfg(unix)]
    #[test]
    fn a_command_that_waits_for_the_device_does_not_hold_back_what_it_says() {
        let line = test_port::Line::default();
        line.full.store(true, Ordering::Relaxed);
        let (serial, sent) = test_port::session_on(line.clone(), |_| {});
        let (sessions, coalescer) = start_at_session(serial);
        let sender = {
            let sessions = sessions.clone();
            std::thread::spawn(move || send_to_session(&sessions, "a", b"AT+CSQ\r", "gone"))
        };
        std::thread::sleep(Duration::from_millis(50));

        line.said.lock().unwrap().extend_from_slice(b"RING\r\n");
        assert!(wait_until(Duration::from_millis(500), || {
            listed(&sessions).0.len() == 1
        }));
        assert!(!sender.is_finished());
        assert!(sent.lock().unwrap().is_empty());

        line.full.store(false, Ordering::Relaxed);
        sender.join().unwrap().unwrap();
        assert_eq!(listed(&sessions).0[1], "Command: AT+CSQ");
        sessions.lock().unwrap().get_mut("a").unwrap().shutdown();
        coalescer.stop();
    }

    /// Accepts blocks, up to the one that ends the transfer.
    struct TransferDevice {
        received: Arc<Mutex<VecDeque<u8>>>,
        cancel: Arc<AtomicBool>,
        /// What happens to a piece that begins with this byte and number.
        ends_at: ([u8; 2], TransferEnd),
    }

    #[derive(Clone, Copy)]
    enum TransferEnd {
        PortGone,
        Cancelled,
    }

    impl transfer::line::Outgoing for TransferDevice {
        fn send(&self, data: &[u8], _: &mut dyn FnMut(usize) -> bool) -> Result<(), String> {
            let (at, end) = &self.ends_at;
            if at.starts_with(&data[..data.len().min(2)]) {
                match end {
                    TransferEnd::PortGone => return Err("port closed".into()),
                    TransferEnd::Cancelled => self.cancel.store(true, Ordering::Relaxed),
                }
            }
            self.received
                .lock()
                .unwrap()
                .push_back(transfer::xmodem::ACK);
            Ok(())
        }
        fn discard(&self) {}
        fn port_end(&self) -> Option<serial::PortEnd> {
            None
        }
    }

    /// gh #412
    #[test]
    fn a_transfer_reports_its_steps_and_its_end_goes_in_the_activity_log() {
        use transfer::xmodem::{CRC_INIT, EOT, SOH};
        let (serial, _) = test_port::session(|_| {});
        let mut entry = SessionEntry::new("a".into(), "/dev/fake".into(), 115200, serial);
        let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::default();
        let events_cb = events.clone();
        let deps = build_script_deps(
            &entry,
            Arc::new(ReceiveBuffer::new()),
            Arc::new(move |name, payload| {
                events_cb.lock().unwrap().push((name.into(), payload));
            }),
            script_server::no_shutdown(),
        );
        entry.script_deps = Some(deps.clone());
        let sessions: SessionsMap = Arc::default();
        sessions.lock().unwrap().insert("a".into(), entry);

        let send = |session_id: &str, ends_at| {
            let rx_buffer = Arc::new(Mutex::new(VecDeque::from([CRC_INIT])));
            let transfer_active = Arc::new(AtomicBool::new(true));
            let cancel = Arc::new(AtomicBool::new(false));
            let device = TransferDevice {
                received: rx_buffer.clone(),
                cancel: cancel.clone(),
                ends_at,
            };
            let line = Line::new(Box::new(device), rx_buffer.clone(), cancel);
            let transfer = RunningTransfer {
                progress: TransferProgress {
                    state: TransferState::InProgress,
                    file_name: Some("fw.bin".into()),
                    total_bytes: Some(300),
                    ..TransferProgress::idle()
                },
                file: vec![0x37; 300],
                path: "fw.bin".into(),
                session_id: session_id.into(),
                sessions: sessions.clone(),
                rx_buffer: rx_buffer.clone(),
                transfer_active: transfer_active.clone(),
            };
            let mut reported = Vec::new();
            transfer.run(&line, |p| reported.push((p.bytes_transferred, p.state)));
            assert!(!transfer_active.load(Ordering::Relaxed));
            assert!(rx_buffer.lock().unwrap().is_empty());
            reported
        };
        let step = |bytes| (bytes, TransferState::InProgress);

        for (ends_at, reported, ok, detail) in [
            (
                ([EOT, 0], TransferEnd::PortGone),
                vec![
                    step(128),
                    step(256),
                    step(300),
                    (300, TransferState::Unconfirmed),
                ],
                true,
                "XMODEM: sent fw.bin, not confirmed by the device",
            ),
            (
                ([SOH, 2], TransferEnd::Cancelled),
                vec![step(128), (128, TransferState::Cancelled)],
                true,
                "XMODEM: sending fw.bin cancelled after 128 of 300 B",
            ),
            (
                ([SOH, 2], TransferEnd::PortGone),
                vec![
                    step(128),
                    (
                        128,
                        TransferState::Failed("Send failed: port closed".into()),
                    ),
                ],
                false,
                "XMODEM: sending fw.bin failed: Send failed: port closed",
            ),
        ] {
            assert_eq!(send("a", ends_at), reported);
            let noted = deps.activity.entries(1).pop().unwrap();
            assert_eq!(noted.action, "transfer");
            assert_eq!(noted.detail.as_deref(), Some(detail));
            assert_eq!(noted.ok, ok, "{detail}");
            let (event, payload) = events.lock().unwrap().pop().unwrap();
            assert_eq!(event, "session-activity");
            assert_eq!(payload["sessionId"], "a");
            let shown = payload["entries"].as_array().unwrap().last().unwrap();
            assert_eq!(shown["detail"], detail);
        }

        // The session was closed meanwhile.
        send("gone", ([EOT, 0], TransferEnd::PortGone));
        assert!(events.lock().unwrap().is_empty());
    }

    /// The session's own reader sees that the port is gone. A reconnect right after that
    /// does not keep the transfer alive (gh #443).
    #[test]
    fn a_transfer_ends_with_the_port_it_started_on() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Event {
            Unplug,
            Replug,
            Disconnect,
        }
        for (event, message) in [
            (Event::Unplug, "The device was unplugged"),
            (Event::Replug, "The device was unplugged"),
            (Event::Disconnect, "The session was disconnected"),
        ] {
            let port = test_port::Line::default();
            let (serial, sent) = test_port::session_on(port.clone(), |_| {});
            let (sessions, coalescer) = start_at_session(serial);
            let (line, transfer) = {
                let sessions_now = sessions.lock().unwrap();
                let entry = &sessions_now["a"];
                entry.transfer_active.store(true, Ordering::Relaxed);
                let rx_buffer = entry.transfer_rx_buffer.clone();
                let writer = transfer_port(entry).unwrap();
                let transfer = RunningTransfer {
                    progress: TransferProgress {
                        direction: TransferDirection::Receive,
                        ..TransferProgress::idle()
                    },
                    file: Vec::new(),
                    path: "unused".into(),
                    session_id: "a".into(),
                    sessions: sessions.clone(),
                    rx_buffer: rx_buffer.clone(),
                    transfer_active: entry.transfer_active.clone(),
                };
                let line = Line::new(Box::new(writer), rx_buffer, Arc::default());
                (line, transfer)
            };
            let running = std::thread::spawn(move || {
                let mut last = TransferProgress::idle();
                transfer.run(&line, |progress| last = progress);
                last
            });
            assert!(wait_until(Duration::from_secs(5), || {
                !sent.lock().unwrap().is_empty()
            }));
            assert!(!running.is_finished());

            let started = std::time::Instant::now();
            if event == Event::Disconnect {
                let mut entry = sessions.lock().unwrap().remove("a").unwrap();
                entry.shutdown();
            } else {
                port.gone.store(true, Ordering::Relaxed);
            }
            if event == Event::Replug {
                assert!(wait_until(Duration::from_secs(5), || {
                    !sessions.lock().unwrap()["a"].is_connected()
                }));
                let slot = sessions.lock().unwrap()["a"].serial_handle().unwrap();
                *slot.lock().unwrap() = Some(test_port::session(|_| {}).0);
                assert!(sessions.lock().unwrap()["a"].is_connected());
            }
            let ended = running.join().unwrap();
            let took = started.elapsed();
            assert_eq!(ended.state, TransferState::Failed(message.into()));
            assert!(took < Duration::from_secs(1), "{event:?}: {took:?}");
            // The reader may still be ending, and must not be the last to have the session.
            if let Some(entry) = sessions.lock().unwrap().get_mut("a") {
                entry.shutdown();
            }
            coalescer.stop();
        }
    }

    #[test]
    fn a_hex_escape_in_a_macro_is_one_byte() {
        // gh #409
        let (state, _dir) = make_test_state();
        let (_, sent) = add_silent_session(&state);
        let high: String = (0x80..=0xFF).map(|b| format!(r"\x{b:02X}")).collect();
        run_macro(&state, &format!("é{high}"));
        let expected: Vec<u8> = [0xC3, 0xA9].into_iter().chain(0x80..=0xFF).collect();
        assert_eq!(*sent.lock().unwrap(), expected);
        let hex_store = state.sessions.lock().unwrap()["a"].hex_store.clone();
        assert_eq!(hex_store.lock().unwrap().tx_bytes(), 130);
    }

    #[test]
    fn an_automatic_answer_of_the_terminal_is_not_a_send() {
        // A busybox shell asks for the cursor position after every prompt.
        let (state, _dir) = make_test_state();
        let (buffer, _) = add_silent_session(&state);
        buffer.feed(b"OK\r\n# \x1b[6n");
        send_typed(&state.sessions, "a", b"\x1b[24;3R").unwrap();
        assert!(answered(&buffer));
        // The same bytes from a macro are somebody's send.
        run_macro(&state, r"\x1b[24;3R");
        assert!(!answered(&buffer));
    }

    #[test]
    fn the_state_has_what_is_left_of_damaged_files_and_what_to_say_about_them() {
        // gh #384
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        put("settings.json", r#"{"font_size": "big", "layout": "tabs"}"#);
        put("profiles.json", r#"[{"name": "Bad"}]"#);
        put("macros.json", "[{");
        put("modbus-clients.json", r#"[{"name": "Bad"}]"#);

        let state = load_test_state(&dir);
        assert_eq!(state.settings.lock().unwrap().layout, "tabs");
        let said: Vec<_> = state
            .config_problems
            .iter()
            .map(|p| (p.file.rsplit(['/', '\\']).next().unwrap(), p.lost.join(" ")))
            .collect();
        assert_eq!(
            said,
            [
                ("settings.json", "font_size".to_string()),
                ("profiles.json", "Bad".to_string()),
                ("macros.json", String::new()),
                ("modbus-clients.json", "Bad".to_string()),
            ]
        );
        assert!(state.config_problems[2].unreadable.is_some());

        let empty = tempfile::tempdir().unwrap();
        assert_eq!(load_test_state(&empty).config_problems, []);
    }

    #[test]
    fn test_project_compiles() {
        // Reaching here means the crate compiled and the test harness linked.
    }

    // ── The session socket talks to the *real* session (gh #222) ─────────
    //
    // PTY-backed, so Linux-only — same gate as `serial::tests::pty_tests`,
    // which these mirror. Windows CI runs clippy over all targets, and
    // `libc::openpty` doesn't exist there.
    #[cfg(target_os = "linux")]
    mod session_socket_wiring {
        use super::*;

        /// Open a PTY pair and return (master file, slave device path).
        fn pty_pair() -> (std::fs::File, String) {
            use std::ffi::CStr;
            use std::os::fd::FromRawFd;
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

        fn pty_backed_entry() -> (std::fs::File, SessionEntry) {
            let (master, slave_path) = pty_pair();
            let serial = SerialSession::open(&slave_path, &SerialConfig::default())
                .expect("open PTY as serial port");
            let entry =
                SessionEntry::new(uuid::Uuid::new_v4().to_string(), slave_path, 115200, serial);
            (master, entry)
        }

        fn null_event_sink() -> Arc<script_server::EventSink> {
            Arc::new(|_name, _payload| {})
        }

        /// A `send` over the socket has to reach the device — the deps' port must
        /// be the session's port, not an empty slot.
        #[test]
        fn test_script_deps_write_reaches_the_sessions_port() {
            use std::io::Read;
            let (mut master, entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );

            let written = deps
                .session
                .lock()
                .unwrap()
                .as_ref()
                .expect("deps must hold the live port")
                .write(b"PING\r")
                .expect("write through deps");
            assert_eq!(written, 5);

            std::thread::sleep(Duration::from_millis(100));
            let mut buf = [0u8; 64];
            let n = master.read(&mut buf).expect("read from PTY master");
            assert_eq!(&buf[..n], b"PING\r");
        }

        /// `session_info` reads port + connected state off this handle; an empty
        /// one is what made it report `connected:false, port:""` for live sessions.
        #[test]
        fn test_script_deps_report_the_session_as_connected() {
            let (_master, entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );
            let guard = deps.session.lock().unwrap();
            let status = guard.as_ref().expect("deps must hold the port").status();
            assert!(status.connected);
            assert_eq!(status.port, entry.name);
        }

        /// One store, not two: what the hex pane shows is what `hex_dump` returns.
        #[test]
        fn test_script_deps_share_the_sessions_stores() {
            let (_master, entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );

            assert!(Arc::ptr_eq(&deps.hex_store, &entry.hex_store));
            assert!(Arc::ptr_eq(&deps.decoder_engine, &entry.decoder_engine));
            assert!(Arc::ptr_eq(&deps.logger, &entry.logger));

            // Behavioural check, not just pointer identity: bytes recorded on the
            // session's store are visible through the deps' handle.
            entry.hex_store.lock().unwrap().append_rx(b"hello");
            let mut hex = deps.hex_store.lock().unwrap();
            hex.flush_pending();
            assert_eq!(hex.rx_bytes(), 5);
            assert!(!hex.entries_since(0).is_empty());
        }

        /// A session's decoders must be the ones `decoder_list` enumerates — the
        /// old placeholder engine was built with `new()` (empty), not
        /// `with_defaults()`, so the socket always reported zero decoders.
        #[test]
        fn test_script_deps_expose_the_sessions_decoders() {
            let (_master, entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );
            assert!(
                !deps.decoder_engine.lock().unwrap().list().is_empty(),
                "socket clients should see the session's default decoders"
            );
        }

        /// The pieces `make_reader_callback` needs, kept alive for the duration of
        /// a reader test.
        struct ReaderHarness {
            session_id: String,
            sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
            recv_buf: Arc<ReceiveBuffer>,
            coalescer: rx_coalescer::RxCoalescer,
        }

        fn reader_test_harness(entry: SessionEntry) -> ReaderHarness {
            let session_id = entry.id.clone();
            let sessions: Arc<Mutex<HashMap<String, SessionEntry>>> =
                Arc::new(Mutex::new(HashMap::new()));
            sessions.lock().unwrap().insert(session_id.clone(), entry);
            let recv_buf = Arc::new(ReceiveBuffer::new());
            let coalescer =
                rx_coalescer::RxCoalescer::start(Duration::from_millis(16), |_batch| {});
            ReaderHarness {
                session_id,
                sessions,
                recv_buf,
                coalescer,
            }
        }

        /// RX has to fan out to subscribed socket clients, or `bothwire follow` and
        /// MCP `follow_hex`/`follow_decoder` subscribe successfully and then sit
        /// silent forever.
        #[test]
        fn test_reader_dispatches_rx_to_subscribed_socket_clients() {
            let (_master, mut entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );
            entry.script_deps = Some(deps.clone());

            let seen: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
            let seen_cb = seen.clone();
            deps.rx_observers.register(Box::new(move |data: &[u8]| {
                seen_cb.lock().unwrap().extend_from_slice(data);
            }));

            let harness = reader_test_harness(entry);
            let reader = make_reader_callback(
                harness.sessions.clone(),
                &harness.session_id,
                Arc::new(Mutex::new(LineEnding::Raw)),
                harness.recv_buf.clone(),
                harness.coalescer.pusher(),
            );
            reader(b"DEVICE-SAYS-HI");

            assert_eq!(seen.lock().unwrap().as_slice(), b"DEVICE-SAYS-HI");
            // …and the same bytes still reach the session's own subsystems.
            let sessions_guard = harness.sessions.lock().unwrap();
            let entry = sessions_guard.get(&harness.session_id).unwrap();
            let mut hex = entry.hex_store.lock().unwrap();
            hex.flush_pending();
            assert_eq!(hex.rx_bytes(), 14);
            harness.coalescer.stop();
        }

        /// A multi-byte character split across two reads reaches the terminal
        /// whole, not as two U+FFFD (gh #332); bytes that aren't UTF-8 still
        /// show as U+FFFD, and are not held back.
        #[test]
        fn test_reader_decodes_utf8_split_across_reads() {
            let (_master, entry) = pty_backed_entry();
            let session_id = entry.id.clone();
            let sessions: Arc<Mutex<HashMap<String, SessionEntry>>> =
                Arc::new(Mutex::new(HashMap::new()));
            sessions.lock().unwrap().insert(session_id.clone(), entry);
            let shown = Arc::new(Mutex::new(String::new()));
            let shown_cb = shown.clone();
            let coalescer = rx_coalescer::RxCoalescer::start(Duration::from_millis(5), move |b| {
                shown_cb.lock().unwrap().push_str(&b)
            });
            let reader = make_reader_callback(
                sessions,
                &session_id,
                Arc::new(Mutex::new(LineEnding::CrToLf)),
                Arc::new(ReceiveBuffer::new()),
                coalescer.pusher(),
            );

            let text = "23.5°C ±0.1 µs → ok 😀\r";
            for b in text.as_bytes() {
                reader(std::slice::from_ref(b));
            }
            reader(b"bad \xff\xfe end");
            coalescer.stop();
            assert_eq!(
                *shown.lock().unwrap(),
                "23.5°C ±0.1 µs → ok 😀\nbad \u{fffd}\u{fffd} end"
            );
        }

        /// A file transfer owns the byte stream: subscribers must not siphon off
        /// the protocol engine's bytes mid-transfer.
        #[test]
        fn test_reader_diverts_transfer_bytes_away_from_subscribers() {
            let (_master, mut entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );
            entry.script_deps = Some(deps.clone());
            entry.transfer_active.store(true, Ordering::Relaxed);
            let transfer_buffer = entry.transfer_rx_buffer.clone();

            let seen: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
            let seen_cb = seen.clone();
            deps.rx_observers.register(Box::new(move |data: &[u8]| {
                seen_cb.lock().unwrap().extend_from_slice(data);
            }));

            let harness = reader_test_harness(entry);
            let reader = make_reader_callback(
                harness.sessions.clone(),
                &harness.session_id,
                Arc::new(Mutex::new(LineEnding::Raw)),
                harness.recv_buf.clone(),
                harness.coalescer.pusher(),
            );
            reader(&[0x01, 0x02, 0x03]);

            assert!(seen.lock().unwrap().is_empty());
            assert_eq!(*transfer_buffer.lock().unwrap(), [1, 2, 3]);
            harness.coalescer.stop();
        }

        // ── GUI sends don't hold the sessions lock while they write (gh #330) ──

        fn entry_with_flow_control(flow_control: &str) -> (std::fs::File, SessionEntry) {
            let (master, slave_path) = pty_pair();
            let config = SerialConfig {
                flow_control: flow_control.into(),
                ..SerialConfig::default()
            };
            let serial = SerialSession::open(&slave_path, &config).expect("open PTY");
            let entry =
                SessionEntry::new(uuid::Uuid::new_v4().to_string(), slave_path, 115200, serial);
            (master, entry)
        }

        /// Everything the master side can read right now, without blocking.
        fn drain(master: &mut std::fs::File) -> Vec<u8> {
            use std::io::Read;
            use std::os::fd::AsRawFd;
            unsafe {
                let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let mut out = Vec::new();
            let mut buf = [0u8; 65536];
            let mut idle = 0;
            while idle < 20 {
                match master.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        out.extend_from_slice(&buf[..n]);
                        idle = 0;
                    }
                    _ => {
                        idle += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
            out
        }

        fn hex_counts(sessions: &SessionsMap, id: &str) -> (u64, u64) {
            let sessions = sessions.lock().unwrap();
            let mut hex = sessions[id].hex_store.lock().unwrap();
            hex.flush_pending();
            (hex.rx_bytes(), hex.tx_bytes())
        }

        /// While one session's send waits out XOFF, another session's RX, whose
        /// callback takes the sessions-map lock for every chunk, keeps flowing.
        /// The GUI's send paths used to write under that lock; with the write
        /// timeout at 5 s, that froze RX on every session for as long.
        #[test]
        fn test_a_send_held_by_xoff_does_not_stall_rx_on_another_session() {
            use std::io::Write;
            let (mut master_a, entry_a) = entry_with_flow_control("software");
            let (mut master_b, entry_b) = entry_with_flow_control("none");
            entry_a.with_serial(|s| s.set_write_timeout(Duration::from_secs(4)));
            let (id_a, id_b) = (entry_a.id.clone(), entry_b.id.clone());

            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let coalescer = rx_coalescer::RxCoalescer::start(Duration::from_millis(5), |_| {});
            entry_b.with_serial(|s| {
                s.start_reader(make_reader_callback(
                    sessions.clone(),
                    &id_b,
                    Arc::new(Mutex::new(LineEnding::Raw)),
                    Arc::new(ReceiveBuffer::new()),
                    coalescer.pusher(),
                ))
            });
            sessions.lock().unwrap().insert(id_a.clone(), entry_a);
            sessions.lock().unwrap().insert(id_b.clone(), entry_b);

            // The device on A says XOFF, and the tty stops A's output.
            master_a.write_all(&[0x13]).unwrap();
            std::thread::sleep(Duration::from_millis(100));

            let sender = {
                let sessions = sessions.clone();
                let id_a = id_a.clone();
                std::thread::spawn(move || {
                    send_to_session(&sessions, &id_a, b"held\r\n", "Session not found")
                })
            };
            std::thread::sleep(Duration::from_millis(300));
            assert!(!sender.is_finished(), "the send should be waiting for XON");

            // B's device talks while A's send waits. Its reader needs the
            // sessions lock to record the bytes.
            let started = std::time::Instant::now();
            master_b.write_all(b"B-RX\r\n").unwrap();
            while hex_counts(&sessions, &id_b).0 < 6 && started.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let took = started.elapsed();
            assert_eq!(hex_counts(&sessions, &id_b).0, 6, "B's RX never arrived");
            assert!(took < Duration::from_secs(1), "B's RX took {took:?}");
            assert!(
                !sender.is_finished(),
                "A's send ended before XON, so this proved nothing"
            );

            // XON lets A's send through, and only then is it recorded as TX.
            assert_eq!(hex_counts(&sessions, &id_a).1, 0);
            master_a.write_all(&[0x11]).unwrap();
            assert_eq!(sender.join().unwrap(), Ok(()));
            assert_eq!(drain(&mut master_a), b"held\r\n");
            assert_eq!(hex_counts(&sessions, &id_a).1, 6);

            coalescer.stop();
            for entry in sessions.lock().unwrap().values_mut() {
                entry.shutdown();
            }
        }

        /// A send that fails part-way records as TX exactly the bytes that
        /// reached the wire, not all of them and not none.
        #[test]
        fn test_a_partial_gui_send_records_only_the_bytes_that_went_out() {
            let (mut master, entry) = entry_with_flow_control("none");
            entry.with_serial(|s| s.set_write_timeout(Duration::from_millis(300)));
            let id = entry.id.clone();
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            sessions.lock().unwrap().insert(id.clone(), entry);

            // Nobody reads the master, so the pty fills and the write times out.
            let data = vec![b'A'; 1024 * 1024];
            let err = send_to_session(&sessions, &id, &data, "Session not found")
                .expect_err("a full pty should time the send out");
            assert!(
                err.contains(&format!("of {} bytes sent", data.len())),
                "{err}"
            );

            let wire = drain(&mut master);
            assert!(
                !wire.is_empty() && wire.len() < data.len(),
                "{}",
                wire.len()
            );
            assert_eq!(hex_counts(&sessions, &id).1, wire.len() as u64);

            sessions.lock().unwrap().get_mut(&id).unwrap().shutdown();
        }

        /// A device that talks as its port opens: what it says before the
        /// session is in the registry reaches the hex view, the decoders and
        /// the log, not only the terminal (gh #358).
        #[test]
        fn test_the_first_bytes_after_opening_reach_every_view() {
            use std::io::Write;
            let (mut master, mut entry) = pty_backed_entry();
            let id = entry.id.clone();
            let tmp = TempDir::new().unwrap();
            let log = tmp.path().join("boot.log");
            entry
                .logger
                .lock()
                .unwrap()
                .start(log.to_str().unwrap(), LogFormat::Raw)
                .unwrap();
            let decoder = entry.decoder_engine.lock().unwrap().list()[0].id.clone();
            entry.decoder_engine.lock().unwrap().enable(&decoder);

            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let shown = Arc::new(Mutex::new(String::new()));
            let shown_cb = shown.clone();
            let coalescer = rx_coalescer::RxCoalescer::start(Duration::from_millis(5), move |b| {
                shown_cb.lock().unwrap().push_str(&b)
            });
            let reader = make_reader_callback(
                sessions.clone(),
                &id,
                Arc::new(Mutex::new(LineEnding::Raw)),
                Arc::new(ReceiveBuffer::new()),
                coalescer.pusher(),
            );
            entry.rx_coalescer = Some(coalescer);

            let boot = b"BOOT rom v1\r\nOK\r\n";
            master.write_all(boot).unwrap();
            register_and_start_reader(&sessions, entry, reader);

            let started = std::time::Instant::now();
            while shown.lock().unwrap().len() < boot.len()
                && started.elapsed() < Duration::from_secs(3)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(shown.lock().unwrap().as_bytes(), boot);
            assert_eq!(hex_counts(&sessions, &id).0, boot.len() as u64);

            let mut sessions = sessions.lock().unwrap();
            let entry = sessions.get_mut(&id).unwrap();
            let messages = entry
                .decoder_engine
                .lock()
                .unwrap()
                .messages(None, None)
                .len();
            assert!(messages > 0, "{decoder} saw nothing");
            entry.logger.lock().unwrap().stop();
            assert_eq!(std::fs::read(&log).unwrap(), boot);
            entry.shutdown();
        }

        /// Two devices, the window on one, a socket client's default on the
        /// other: a macro goes to the one it was run for, and to neither when
        /// nobody said (gh #357).
        #[test]
        fn test_a_macro_reaches_the_device_it_was_run_for() {
            let (state, _tmp) = make_test_state();
            let (mut master_a, a) = pty_backed_entry();
            let (mut master_b, b) = pty_backed_entry();
            let (id_a, id_b) = (a.id.clone(), b.id.clone());
            state.sessions.lock().unwrap().insert(id_a.clone(), a);
            state.sessions.lock().unwrap().insert(id_b.clone(), b);
            state.macro_store.lock().unwrap().add(macros::Macro {
                id: "m1".into(),
                name: "reboot".into(),
                actions: vec![macros::MacroAction {
                    action_type: "send".into(),
                    text: Some("reboot\\r".into()),
                    delay_ms: None,
                }],
                shortcut_number: Some(1),
            });
            *state.active_session_id.lock().unwrap() = Some(id_b.clone());

            assert!(run_macro_by_id(&state, "m1", None).is_err());
            assert_eq!(drain(&mut master_a), b"");
            assert_eq!(drain(&mut master_b), b"");

            run_macro_by_id(&state, "m1", Some(id_a)).unwrap();
            assert_eq!(drain(&mut master_a), b"reboot\r");
            assert_eq!(drain(&mut master_b), b"");

            for entry in state.sessions.lock().unwrap().values_mut() {
                entry.shutdown();
            }
        }

        /// The summaries of a session's decoded messages, with their direction.
        fn decoded(sessions: &SessionsMap, id: &str) -> Vec<(Direction, String)> {
            let engine = sessions.lock().unwrap()[id].decoder_engine.clone();
            let messages = engine.lock().unwrap().messages(None, None);
            messages
                .into_iter()
                .map(|m| (m.direction, m.summary))
                .collect()
        }

        /// What goes out is decoded, marked as sent, whichever way it is sent: typed a
        /// key at a time, by a macro, or as a file. The rules for sent data in the
        /// sample dictionary match (gh #390).
        #[test]
        fn test_every_way_of_sending_is_decoded_as_sent() {
            let (state, _tmp) = make_test_state();
            let (mut master, mut entry) = pty_backed_entry();
            let id = entry.id.clone();
            let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../docs/samples/at-modem.json");
            entry.apply_protocol_dictionaries(&[ProtocolDictionaryDefinition::load_from_path(
                &sample,
            )
            .unwrap()]);
            {
                let mut engine = entry.decoder_engine.lock().unwrap();
                let decoder = engine.list().last().unwrap().id.clone();
                assert!(engine.enable(&decoder));
            }
            state.sessions.lock().unwrap().insert(id.clone(), entry);

            for key in "AT+CMGF=1\r".chars() {
                let key = key.to_string();
                send_to_session(&state.sessions, &id, key.as_bytes(), "gone").unwrap();
            }
            assert_eq!(
                decoded(&state.sessions, &id),
                [(Direction::Tx, "SMS Format".to_string())],
                "one message for the line, not one for each key"
            );

            state.macro_store.lock().unwrap().add(macros::Macro {
                id: "m1".into(),
                name: "register".into(),
                actions: vec![macros::MacroAction {
                    action_type: "send".into(),
                    text: Some("AT+CREG=1\\r".into()),
                    delay_ms: None,
                }],
                shortcut_number: None,
            });
            run_macro_by_id(&state, "m1", Some(id.clone())).unwrap();
            let sent = send_lines(
                &state.sessions,
                &id,
                "ATI\nAT+GMR\n",
                Duration::ZERO,
                |_, _, _| {},
            );
            assert_eq!(sent, Ok(11));

            let got = decoded(&state.sessions, &id);
            assert!(got.iter().all(|(d, _)| *d == Direction::Tx), "{got:?}");
            let labels: Vec<_> = got.iter().map(|(_, s)| s.as_str()).collect();
            assert_eq!(
                labels,
                ["SMS Format", "Set CREG", "AT Command", "AT Command"]
            );

            let wire = drain(&mut master);
            assert_eq!(wire, b"AT+CMGF=1\rAT+CREG=1\rATI\nAT+GMR\n");
            assert_eq!(hex_counts(&state.sessions, &id).1, wire.len() as u64);
            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(&id)
                .unwrap()
                .shutdown();
        }

        /// The device would take the bytes for part of the file (gh #392).
        #[test]
        fn test_every_way_of_sending_is_refused_during_a_transfer() {
            let (state, _tmp) = make_test_state();
            let (mut master, entry) = pty_backed_entry();
            let id = entry.id.clone();
            let transfer_active = entry.transfer_active.clone();
            let transfer = entry.with_serial(|s| s.writer()).unwrap();
            state.sessions.lock().unwrap().insert(id.clone(), entry);
            state.macro_store.lock().unwrap().add(macros::Macro {
                id: "m1".into(),
                name: "register".into(),
                actions: vec![macros::MacroAction {
                    action_type: "send".into(),
                    text: Some("AT+CREG=1\\r".into()),
                    delay_ms: None,
                }],
                shortcut_number: None,
            });

            transfer_active.store(true, Ordering::Relaxed);
            let started = std::time::Instant::now();
            for sent in [
                send_to_session(&state.sessions, &id, b"x", "gone"),
                run_macro_by_id(&state, "m1", Some(id.clone())).map(|_| ()),
                send_lines(&state.sessions, &id, "a\nb\n", Duration::ZERO, |_, _, _| {})
                    .map(|_| ()),
            ] {
                let err = sent.unwrap_err();
                assert!(err.contains("a file transfer is running"), "{err}");
            }
            assert!(started.elapsed() < Duration::from_secs(1));
            transfer.write_until(b"block", &mut |_| false).unwrap();
            transfer_active.store(false, Ordering::Relaxed);
            send_to_session(&state.sessions, &id, b"after", "gone").unwrap();

            assert_eq!(drain(&mut master), b"blockafter");
            assert_eq!(hex_counts(&state.sessions, &id).1, 5);
        }

        /// A device that answers at once: the command is listed before its answer. It
        /// used to be recorded only after the port had drained, by when the answer was
        /// already in (gh #390).
        #[test]
        fn test_a_command_is_listed_before_its_answer() {
            use std::io::{Read, Write};
            let (master, entry) = pty_backed_entry();
            let id = entry.id.clone();
            entry.decoder_engine.lock().unwrap().enable("at-commands");
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let coalescer = rx_coalescer::RxCoalescer::start(Duration::from_millis(5), |_| {});
            let reader = make_reader_callback(
                sessions.clone(),
                &id,
                Arc::new(Mutex::new(LineEnding::Raw)),
                Arc::new(ReceiveBuffer::new()),
                coalescer.pusher(),
            );
            register_and_start_reader(&sessions, entry, reader);

            // The modem answers the first of two commands while the second, with a long
            // tail, is still being taken in.
            let mut modem = master;
            let device = std::thread::spawn(move || {
                let mut seen = Vec::new();
                let mut buf = [0u8; 64];
                let mut answered = false;
                while !seen.ends_with(b"\rEND\r") {
                    let n = modem.read(&mut buf).unwrap();
                    seen.extend_from_slice(&buf[..n]);
                    if !answered && seen.contains(&b'\r') {
                        answered = true;
                        modem.write_all(b"OK\r\n").unwrap();
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
                modem
            });
            let mut data = b"AT+CSQ\r".to_vec();
            data.extend(vec![b'x'; 64 * 1024]);
            data.extend(b"\rEND\r");
            send_to_session(&sessions, &id, &data, "gone").unwrap();
            let _modem = device.join().unwrap();

            let started = std::time::Instant::now();
            while decoded(&sessions, &id).len() < 4 && started.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let got = decoded(&sessions, &id);
            assert_eq!(got.len(), 4, "{} messages", got.len());
            assert_eq!(got[0], (Direction::Tx, "Command: AT+CSQ".to_string()));
            assert_eq!(got[1], (Direction::Rx, "OK".to_string()));

            coalescer.stop();
            sessions.lock().unwrap().get_mut(&id).unwrap().shutdown();
        }

        /// A session that has gone away is an error, and nothing is recorded.
        #[test]
        fn test_a_gui_send_to_an_unknown_session_is_an_error() {
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            assert_eq!(
                send_to_session(&sessions, "nope", b"x", "Not connected"),
                Err("Not connected".to_string())
            );
        }

        // ── Graceful shutdown of an app-owned session (gh #220) ──────

        /// The `shutdown` command's hook: the session leaves the registry and
        /// its port closes, without anyone signalling a process.
        #[test]
        fn test_close_session_in_registry_removes_and_closes_it() {
            let (_master, entry) = pty_backed_entry();
            let id = entry.id.clone();
            let handle = entry.serial_handle().expect("serial backend");
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            sessions.lock().unwrap().insert(id.clone(), entry);

            close_session_in_registry(&sessions, &id).expect("closes");

            assert!(sessions.lock().unwrap().is_empty(), "entry must be gone");
            let guard = handle.lock().unwrap();
            let session = guard.as_ref().expect("port object still there");
            assert!(!session.is_connected(), "port must be closed");
        }

        /// Asking twice is the user clicking twice, or two clients racing —
        /// the second gets a clear answer rather than a panic or a silent ok.
        #[test]
        fn test_close_session_in_registry_reports_an_unknown_session() {
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let err = close_session_in_registry(&sessions, "nope").unwrap_err();
            assert!(err.contains("already closed"), "{err}");
        }

        /// Auto-reconnect swaps the port *inside* the shared slot, so socket
        /// clients keep working across a replug instead of holding a dead port.
        #[test]
        fn test_reconnect_swap_is_visible_through_script_deps() {
            let (_master, entry) = pty_backed_entry();
            let deps = build_script_deps(
                &entry,
                Arc::new(ReceiveBuffer::new()),
                null_event_sink(),
                script_server::no_shutdown(),
            );

            // Simulate the swap the reconnect loop performs.
            let (_master2, replacement_path) = pty_pair();
            let replacement = SerialSession::open(&replacement_path, &SerialConfig::default())
                .expect("open replacement PTY");
            match &entry.backend {
                SessionBackend::Serial(shared) => *shared.lock().unwrap() = Some(replacement),
                SessionBackend::Pty(_) => panic!("expected a serial backend"),
            }

            let guard = deps.session.lock().unwrap();
            let status = guard.as_ref().expect("deps see the reopened port").status();
            assert_eq!(status.port, replacement_path);
            assert!(status.connected);
        }

        // ── Dead-port release (gh #302) ──────────────────────────────────

        /// Drop the PTY master and wait for the reader to notice — the stand-in
        /// for a USB device leaving the bus.
        fn dropped_session() -> (SessionsMap, String) {
            let (master, entry) = pty_backed_entry();
            let id = entry.id.clone();
            entry.with_serial(|s| s.start_reader(|_| {}));
            drop(master);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while entry.is_connected() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!entry.is_connected(), "reader never noticed the drop");
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            sessions.lock().unwrap().insert(id.clone(), entry);
            (sessions, id)
        }

        fn holds_a_port_handle(sessions: &SessionsMap, id: &str) -> bool {
            sessions.lock().unwrap()[id]
                .with_serial(|s| s.try_clone_port().is_some())
                .unwrap_or(false)
        }

        /// The bug: a dropped session reported "disconnected" while still
        /// holding the device node open, which is what stops the kernel giving
        /// the device its old name back.
        #[test]
        fn test_a_dropped_session_still_holds_its_handle_until_released() {
            let (sessions, id) = dropped_session();
            assert!(
                holds_a_port_handle(&sessions, &id),
                "precondition: the drop alone does not close the handle"
            );

            release_dead_port(&sessions, &id);

            assert!(
                !holds_a_port_handle(&sessions, &id),
                "the dead handle must be closed"
            );
        }

        /// Releasing the handle must not take the session with it: the
        /// reconnect loop reads its config, and the swap needs the slot.
        #[test]
        fn test_release_keeps_the_session_and_its_config() {
            let (sessions, id) = dropped_session();
            release_dead_port(&sessions, &id);

            let guard = sessions.lock().unwrap();
            let entry = guard.get(&id).expect("session must survive the release");
            let config = entry
                .with_serial(|s| s.config())
                .expect("the SerialSession stays in its slot");
            assert_eq!(config.baud_rate, SerialConfig::default().baud_rate);
            assert!(!entry.is_connected());
        }

        /// The watcher acts on a drop it saw a moment ago. If the Reconnect
        /// button put the port back in between, it must not be closed again or
        /// reported as lost.
        #[test]
        fn test_a_port_put_back_meanwhile_is_not_closed_or_reported_lost() {
            let mut plug = Plug::new();
            plug.plug("dev", Some("OURS"));
            let s = Watched::start(&plug, "dev");

            s.watch.note_drop(&s.id);

            assert!(holds_a_port_handle(&s.watch.sessions, &s.id));
            let sessions = s.watch.sessions.lock().unwrap();
            assert!(sessions[&s.id].is_connected());
            assert_eq!(sessions[&s.id].port_link.times().lost_at, None);
        }

        #[test]
        fn test_release_is_a_no_op_for_an_unknown_session() {
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            release_dead_port(&sessions, "no-such-session");
        }

        // ── Drop and return, end to end (gh #302, #360) ──────────────────

        /// A device that can be unplugged and plugged back in under any name:
        /// a pty behind a symlink, plus the port list that goes with it.
        struct Plug {
            dir: tempfile::TempDir,
            ports: Arc<Mutex<Vec<PortInfo>>>,
            master: Option<std::fs::File>,
        }

        impl Plug {
            fn new() -> Self {
                Self {
                    dir: tempfile::tempdir().unwrap(),
                    ports: Arc::new(Mutex::new(Vec::new())),
                    master: None,
                }
            }

            fn path(&self, name: &str) -> String {
                self.dir.path().join(name).to_string_lossy().into_owned()
            }

            fn plug(&mut self, name: &str, serial_number: Option<&str>) {
                let (master, slave) = pty_pair();
                std::os::unix::fs::symlink(slave, self.path(name)).unwrap();
                self.ports.lock().unwrap().push(PortInfo {
                    path: self.path(name),
                    description: None,
                    manufacturer: None,
                    vendor_id: Some("2fe3".into()),
                    product_id: Some("0004".into()),
                    serial_number: serial_number.map(str::to_string),
                    port_type: "usb".into(),
                });
                self.master = Some(master);
            }

            fn unplug(&mut self, name: &str) {
                std::fs::remove_file(self.path(name)).unwrap();
                let path = self.path(name);
                self.ports.lock().unwrap().retain(|p| p.path != path);
                self.master = None;
            }
        }

        /// A watched session, and everything it told the UI.
        struct Watched {
            watch: SessionWatch,
            id: String,
            events: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
            terminal: Arc<Mutex<String>>,
            thread: Option<std::thread::JoinHandle<()>>,
        }

        impl Watched {
            fn start(plug: &Plug, name: &str) -> Self {
                let port = plug.path(name);
                let serial = SerialSession::open(&port, &SerialConfig::default()).unwrap();
                let id = uuid::Uuid::new_v4().to_string();
                let mut entry = SessionEntry::new(id.clone(), port, 115200, serial);
                let recv_buf = Arc::new(ReceiveBuffer::new());
                entry.receive_buffer = Some(recv_buf.clone());
                let terminal = Arc::new(Mutex::new(String::new()));
                let term = terminal.clone();
                let coalescer = RxCoalescer::start(Duration::from_millis(5), move |text| {
                    term.lock().unwrap().push_str(&text)
                });

                let events = Arc::new(Mutex::new(Vec::new()));
                let (status_log, list_log) = (events.clone(), events.clone());
                let ports = plug.ports.clone();
                let watch = SessionWatch {
                    sessions: Arc::new(Mutex::new(HashMap::new())),
                    modbus_clients: Arc::new(Mutex::new(HashMap::new())),
                    line_ending: Arc::new(Mutex::new(LineEnding::Raw)),
                    emit: Arc::new(move |name, payload| {
                        status_log.lock().unwrap().push((name.into(), payload));
                    }),
                    sessions_changed: Arc::new(move || {
                        let event = ("sessions-changed".to_string(), serde_json::Value::Null);
                        list_log.lock().unwrap().push(event);
                    }),
                    list_ports: Arc::new(move || Ok(ports.lock().unwrap().clone())),
                };
                entry.with_serial(|s| {
                    s.start_reader(make_reader_callback(
                        watch.sessions.clone(),
                        &id,
                        watch.line_ending.clone(),
                        recv_buf,
                        coalescer.pusher(),
                    ))
                });
                entry.rx_coalescer = Some(coalescer);
                watch.sessions.lock().unwrap().insert(id.clone(), entry);

                let (runner, run_id) = (watch.clone(), id.clone());
                let thread = Some(std::thread::spawn(move || runner.run(&run_id)));
                let me = Self {
                    watch,
                    id,
                    events,
                    terminal,
                    thread,
                };
                // The first status means the identity has been read.
                assert!(eventually(|| me.last_status().is_some()));
                me
            }

            fn last_status(&self) -> Option<serde_json::Value> {
                let events = self.events.lock().unwrap();
                let last = events.iter().rev().find(|(n, _)| n == "session-status");
                last.map(|(_, p)| p.clone())
            }

            fn status_reaches(&self, connected: bool) -> bool {
                eventually(|| {
                    self.last_status()
                        .is_some_and(|s| s["connected"] == connected)
                })
            }

            fn set_auto_reconnect(&self, on: bool) {
                self.watch.sessions.lock().unwrap()[&self.id]
                    .auto_reconnect
                    .store(on, Ordering::Relaxed);
            }

            fn port(&self) -> String {
                self.watch.sessions.lock().unwrap()[&self.id].name.clone()
            }

            fn terminal_shows(&self, text: &str) -> bool {
                eventually(|| self.terminal.lock().unwrap().contains(text))
            }

            /// Bytes from the device reach the terminal.
            fn hears(&self, plug: &mut Plug, text: &str) -> bool {
                use std::io::Write;
                let master = plug.master.as_mut().expect("plugged in");
                master.write_all(text.as_bytes()).unwrap();
                self.terminal_shows(text)
            }
        }

        impl Drop for Watched {
            fn drop(&mut self) {
                let entry = self.watch.sessions.lock().unwrap().remove(&self.id);
                drop(entry);
                // Closing the session is what ends the watcher.
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
            }
        }

        fn eventually(cond: impl Fn() -> bool) -> bool {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                if cond() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        }

        /// The default user: auto-reconnect off, a cable pulled and put back,
        /// one press of Reconnect.
        #[test]
        fn test_one_reconnect_after_a_replug_works_with_auto_reconnect_off() {
            let mut plug = Plug::new();
            plug.plug("dev", Some("OURS"));
            let s = Watched::start(&plug, "dev");
            let port = plug.path("dev");

            plug.unplug("dev");
            assert!(s.status_reaches(false));
            let lost = s.last_status().unwrap();
            assert!(lost["lost_at"].is_u64(), "{lost}");
            assert!(lost["returned_at"].is_null(), "{lost}");
            assert_eq!(lost["reconnecting"], false);
            assert!(s.terminal_shows(&format!("{port} disconnected at ")));

            // Pressed too early: it says why, and the session is still there.
            let err = s.watch.reopen(&s.id).unwrap_err();
            assert!(err.contains("not attached"), "{err}");

            plug.plug("dev", Some("OURS"));
            std::thread::sleep(Duration::from_millis(1300));
            assert_eq!(
                s.last_status().unwrap()["connected"],
                false,
                "it must not reconnect by itself with the setting off"
            );

            let transfer = s.watch.sessions.lock().unwrap()[&s.id]
                .transfer_active
                .clone();
            assert_eq!(s.watch.reopen(&s.id), Ok(port.clone()));
            // The reopened port still knows about a transfer, as the entry does.
            transfer.store(true, Ordering::Relaxed);
            let err = send_to_session(&s.watch.sessions, &s.id, b"x", "gone").unwrap_err();
            assert!(err.contains("a file transfer is running"), "{err}");
            transfer.store(false, Ordering::Relaxed);
            let back = s.last_status().unwrap();
            assert_eq!(back["connected"], true);
            assert_eq!(back["lost_at"], lost["lost_at"]);
            assert!(back["returned_at"].as_u64() >= lost["lost_at"].as_u64());
            assert!(s.terminal_shows(&format!("reconnected to {port} at ")));
            assert!(s.hears(&mut plug, "hello again"));

            // The watcher is still on duty for the next drop.
            plug.unplug("dev");
            assert!(s.status_reaches(false));
            assert!(!holds_a_port_handle(&s.watch.sessions, &s.id));
        }

        /// The bug in #360: the thread that reads the setting had already
        /// exited, so turning it on after the drop did nothing.
        #[test]
        fn test_turning_auto_reconnect_on_after_the_drop_reconnects() {
            let mut plug = Plug::new();
            plug.plug("dev", Some("OURS"));
            let s = Watched::start(&plug, "dev");
            plug.unplug("dev");
            assert!(s.status_reaches(false));

            s.set_auto_reconnect(true);
            assert!(eventually(
                || s.last_status().unwrap()["reconnecting"] == true
            ));
            s.set_auto_reconnect(false);
            assert!(eventually(|| {
                let status = s.last_status().unwrap();
                status["reconnecting"] == false && status["reconnect_attempt"] == 0
            }));

            plug.plug("dev", Some("OURS"));
            s.set_auto_reconnect(true);
            assert!(s.status_reaches(true));
            assert_eq!(s.last_status().unwrap()["reconnect_attempt"], 0);
            assert!(s.hears(&mut plug, "back by itself"));
        }

        /// Another board took our name while ours was away. It is left alone;
        /// when ours turns up under a new name, the session goes there.
        #[test]
        fn test_a_stranger_on_the_old_path_is_not_opened_and_the_device_is_followed() {
            let mut plug = Plug::new();
            plug.plug("dev", Some("OURS"));
            let s = Watched::start(&plug, "dev");
            plug.unplug("dev");
            assert!(s.status_reaches(false));

            plug.plug("dev", Some("THEIRS"));
            let stranger = plug.master.take();
            assert!(s.watch.reopen(&s.id).unwrap_err().contains("not attached"));
            assert!(!holds_a_port_handle(&s.watch.sessions, &s.id));

            plug.plug("dev-2", Some("OURS"));
            let moved = plug.path("dev-2");
            assert_eq!(s.watch.reopen(&s.id), Ok(moved.clone()));
            assert_eq!(s.port(), moved);
            assert_eq!(s.last_status().unwrap()["port"], moved.as_str());
            assert!(s
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|(name, _)| name == "sessions-changed"));
            // What `session_info` reports comes from the port in the slot.
            let handle = s.watch.sessions.lock().unwrap()[&s.id]
                .serial_handle()
                .unwrap();
            assert_eq!(
                handle.lock().unwrap().as_ref().unwrap().status().port,
                moved
            );
            assert!(s.hears(&mut plug, "found you"));
            drop(stranger);
        }

        /// A session whose port dropped keeps its row in the UI, not its port:
        /// a new connection gets it at once, and Reconnect then says who has it.
        #[test]
        fn test_a_dead_session_does_not_block_its_own_port() {
            let mut plug = Plug::new();
            plug.plug("dev", Some("OURS"));
            let s = Watched::start(&plug, "dev");
            let port = plug.path("dev");
            let available =
                || ensure_port_available(&port, &s.watch.sessions, &s.watch.modbus_clients);
            assert!(available().is_err(), "a live session does hold its port");

            plug.unplug("dev");
            assert!(eventually(|| {
                !s.watch.sessions.lock().unwrap()[&s.id].is_connected()
            }));
            // Straight away, without waiting for the watcher's next look.
            assert_eq!(available(), Ok(()));
            assert!(!holds_a_port_handle(&s.watch.sessions, &s.id));

            plug.plug("dev", Some("OURS"));
            let serial = SerialSession::open(&port, &SerialConfig::default()).unwrap();
            let newer = SessionEntry::new("newer".into(), port.clone(), 115200, serial);
            let sessions = &s.watch.sessions;
            sessions.lock().unwrap().insert("newer".into(), newer);
            let err = s.watch.reopen(&s.id).unwrap_err();
            assert!(err.contains("already open in Bothwire"), "{err}");
            let newer = sessions.lock().unwrap().remove("newer");
            drop(newer);
        }
    }

    #[test]
    fn test_local_echo_default_off() {
        let (state, _tmp) = make_test_state();
        assert!(!state.local_echo.load(Ordering::Relaxed));
    }

    #[test]
    fn test_local_echo_toggle() {
        let (state, _tmp) = make_test_state();
        state.local_echo.store(true, Ordering::Relaxed);
        assert!(state.local_echo.load(Ordering::Relaxed));
        state.local_echo.store(false, Ordering::Relaxed);
        assert!(!state.local_echo.load(Ordering::Relaxed));
    }

    #[test]
    fn test_font_size_default() {
        let (state, _tmp) = make_test_state();
        assert_eq!(state.font_size.load(Ordering::Relaxed), 14);
    }

    #[test]
    fn test_font_size_range() {
        let (state, _tmp) = make_test_state();
        state.font_size.store(6, Ordering::Relaxed);
        assert_eq!(state.font_size.load(Ordering::Relaxed), 6);
        state.font_size.store(72, Ordering::Relaxed);
        assert_eq!(state.font_size.load(Ordering::Relaxed), 72);
    }

    #[test]
    fn test_scrollback_default() {
        let (state, _tmp) = make_test_state();
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 10000);
    }

    #[test]
    fn test_scrollback_range() {
        let (state, _tmp) = make_test_state();
        state.scrollback.store(500, Ordering::Relaxed);
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 500);
        state.scrollback.store(100000, Ordering::Relaxed);
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 100000);
    }

    #[test]
    fn test_send_file_reads_temp_file() {
        let dir = std::env::temp_dir();
        let path = dir.join("bothwire_test_send_file.txt");
        std::fs::write(&path, "line1\nline2\nline3\n").unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "line1");
        assert_eq!(lines[1], "line2");
        assert_eq!(lines[2], "line3");

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_send_file_nonexistent() {
        let result = std::fs::read_to_string("/tmp/bothwire_nonexistent_file_xyz.txt");
        assert!(result.is_err());
    }

    // ── Settings over the real IPC (gh #356) ─────────────────────────────
    //
    // Every settings save used to be rejected because the page and the command
    // disagreed about an argument's name, which a test calling the Rust
    // function directly cannot see. These send the JSON the page sends through
    // Tauri's own argument parsing, and then read the file with a new store.
    //
    // Not on Windows: a mock app links code that needs the common-controls
    // manifest, which a test executable doesn't have, so it fails to start.
    #[cfg(not(windows))]
    mod settings_ipc {
        use super::*;
        use serde_json::{json, Value};
        use std::sync::mpsc;
        use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime};
        use tauri::{Listener, WebviewWindow};

        struct Page {
            window: WebviewWindow<MockRuntime>,
            tmp: TempDir,
        }

        impl Page {
            fn open() -> Self {
                Self::open_with("{}")
            }

            /// With `json` in the settings file.
            fn open_with(json: &str) -> Self {
                let tmp = tempfile::tempdir().unwrap();
                std::fs::write(tmp.path().join("settings.json"), json).unwrap();
                let state = load_test_state(&tmp);
                let app = mock_builder()
                    .manage(state)
                    .invoke_handler(tauri::generate_handler![
                        super::super::get_settings,
                        super::super::get_config_problems,
                        super::super::update_settings,
                        super::super::reset_settings,
                        super::super::update_batch_config,
                        super::super::decoder_messages,
                        super::super::decoder_clear,
                    ])
                    .build(mock_context(noop_assets()))
                    .unwrap();
                let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                    .build()
                    .unwrap();
                Page { window, tmp }
            }

            fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
                get_ipc_response(
                    &self.window,
                    tauri::webview::InvokeRequest {
                        cmd: cmd.into(),
                        callback: tauri::ipc::CallbackFn(0),
                        error: tauri::ipc::CallbackFn(1),
                        url: "tauri://localhost".parse().unwrap(),
                        body: tauri::ipc::InvokeBody::Json(args),
                        headers: Default::default(),
                        invoke_key: tauri::test::INVOKE_KEY.to_string(),
                    },
                )
                .map(|body| body.deserialize::<Value>().unwrap())
            }

            /// The current settings as the page holds them, with `patch` on top.
            fn settings_with(&self, patch: Value) -> Value {
                let mut s = self.invoke("get_settings", json!({})).unwrap();
                for (k, v) in patch.as_object().unwrap() {
                    s[k] = v.clone();
                }
                s
            }

            /// What the next launch would load.
            fn on_disk(&self) -> settings::AppSettings {
                SettingsStore::load(self.tmp.path().join("settings.json")).get()
            }

            fn state(&self) -> State<'_, AppState> {
                self.window.state()
            }
        }

        /// The decoder pane's Clear, as the page sends it (gh #390).
        #[test]
        fn decoder_clear_empties_the_session_it_names() {
            let page = Page::open();
            let decode = |id: &str, data: &[u8]| {
                let sessions = page.state().sessions.clone();
                let sessions = sessions.lock().unwrap();
                let mut engine = sessions[id].decoder_engine.lock().unwrap();
                engine.enable("at-commands");
                engine.process(data, decoders::Direction::Tx);
            };
            let numbers = |id: &str| -> Vec<u64> {
                let args = json!({ "sessionId": id, "since": 0, "limit": 200 });
                let page = page.invoke("decoder_messages", args).unwrap();
                let page = page.as_array().unwrap().iter();
                page.map(|m| m["index"].as_u64().unwrap()).collect()
            };
            for id in ["a", "b"] {
                let shell = PtySession::open_shell().unwrap();
                let entry = SessionEntry::new_pty(id.into(), "shell".into(), id.into(), shell);
                let sessions = page.state().sessions.clone();
                sessions.lock().unwrap().insert(id.into(), entry);
                decode(id, b"AT\rATI\r");
            }

            page.invoke("decoder_clear", json!({ "sessionId": "a" }))
                .unwrap();
            assert!(numbers("a").is_empty());
            assert_eq!(numbers("b"), [0, 1]);
            decode("a", b"AT\r");
            assert_eq!(numbers("a"), [2]);

            for entry in page.state().sessions.lock().unwrap().values_mut() {
                entry.shutdown();
            }
        }

        #[test]
        fn a_save_is_read_back_by_a_new_store() {
            let page = Page::open();
            let new = page.settings_with(json!({
                "mode": "light",
                "line_ending": "raw",
                "local_echo": true,
                "default_baud": 4800,
                "layout": "tabs",
                "recent_connections": [{
                    "kind": "serial", "label": "port", "port": "/dev/ttyUSB0",
                    "baud_rate": 4800, "last_used": "2026-01-01T00:00:00Z",
                }],
            }));
            page.invoke("update_settings", json!({ "newSettings": new }))
                .unwrap();

            let saved = page.on_disk();
            assert_eq!(saved.mode, "light");
            assert_eq!(saved.line_ending, "raw");
            assert!(saved.local_echo);
            assert_eq!(saved.default_baud, 4800);
            assert_eq!(saved.layout, "tabs");
            assert_eq!(saved.recent_connections[0].baud_rate, Some(4800));
            // Applied now as well as saved.
            assert_eq!(*page.state().line_ending.lock().unwrap(), LineEnding::Raw);
        }

        #[test]
        fn reset_reaches_the_file_and_the_live_state() {
            let page = Page::open();
            let new = page.settings_with(json!({ "line_ending": "raw", "local_echo": true }));
            page.invoke("update_settings", json!({ "newSettings": new }))
                .unwrap();
            page.invoke("reset_settings", json!({})).unwrap();

            assert_eq!(page.on_disk(), settings::AppSettings::default());
            let state = page.state();
            assert_eq!(*state.line_ending.lock().unwrap(), LineEnding::CrToLfCr);
            assert!(!state.local_echo.load(Ordering::Relaxed));
        }

        #[test]
        fn a_failed_write_is_an_error_but_still_applies() {
            let page = Page::open();
            // A directory where the file goes: no write can succeed.
            let file = page.tmp.path().join("settings.json");
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap();
            let new = page.settings_with(json!({ "line_ending": "raw" }));
            let err = page
                .invoke("update_settings", json!({ "newSettings": new }))
                .unwrap_err();
            assert!(err.as_str().unwrap().contains("Failed to write settings"));
            assert_eq!(*page.state().line_ending.lock().unwrap(), LineEnding::Raw);
            // Everything that reads the settings sees the change, and the store
            // knows that it is not saved (gh #384).
            let shown = page.invoke("get_settings", json!({})).unwrap();
            assert_eq!(shown["line_ending"], "raw");
            let stored = page.state().settings_store.lock().unwrap().get();
            assert_eq!(stored, settings::AppSettings::default());

            // The next save that works takes it along.
            std::fs::remove_dir(&file).unwrap();
            let args = json!({ "folderPath": null, "stopOnFailure": true, "delaySec": 7 });
            page.invoke("update_batch_config", args).unwrap();
            assert_eq!(page.on_disk().line_ending, "raw");
            assert_eq!(page.on_disk().batch_delay_sec, 7);
        }

        #[test]
        fn a_failed_reset_changes_nothing() {
            let page = Page::open();
            let new = page.settings_with(json!({ "line_ending": "raw" }));
            page.invoke("update_settings", json!({ "newSettings": new }))
                .unwrap();
            let file = page.tmp.path().join("settings.json");
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir(&file).unwrap();

            let err = page.invoke("reset_settings", json!({})).unwrap_err();
            assert!(err.as_str().unwrap().contains("Failed to write settings"));
            let shown = page.invoke("get_settings", json!({})).unwrap();
            assert_eq!(shown["line_ending"], "raw");
            assert_eq!(*page.state().line_ending.lock().unwrap(), LineEnding::Raw);
        }

        #[test]
        fn the_page_can_ask_what_was_damaged() {
            let ask = |page: &Page| page.invoke("get_config_problems", json!({})).unwrap();
            assert_eq!(ask(&Page::open()), json!([]));

            let page = Page::open_with(r#"{"font_size": "big"}"#);
            let problems = ask(&page);
            let file = page.tmp.path().join("settings.json");
            assert_eq!(problems[0]["file"], json!(file));
            assert_eq!(problems[0]["lost"], json!(["font_size"]));
            assert_eq!(problems[0]["unreadable"], Value::Null);
            assert_eq!(problems[0]["copyError"], Value::Null);
            let copy = problems[0]["copy"].as_str().unwrap();
            assert_eq!(
                std::fs::read_to_string(copy).unwrap(),
                r#"{"font_size": "big"}"#
            );
        }

        #[test]
        fn a_change_is_broadcast_with_its_origin() {
            let page = Page::open();
            let (tx, rx) = mpsc::channel();
            page.window.listen_any("settings-changed", move |e| {
                tx.send(serde_json::from_str::<Value>(e.payload()).unwrap())
                    .unwrap();
            });
            let new = page.settings_with(json!({ "font_size": 20 }));
            page.invoke(
                "update_settings",
                json!({ "newSettings": new, "origin": "window-a" }),
            )
            .unwrap();
            let event = rx.recv().unwrap();
            assert_eq!(event["font_size"], 20);
            assert_eq!(event["origin"], "window-a");

            // The batch config bypasses `update_settings`, but every window
            // still has to hear about it.
            page.invoke(
                "update_batch_config",
                json!({ "folderPath": "/scripts", "stopOnFailure": false, "delaySec": 3 }),
            )
            .unwrap();
            let event = rx.recv().unwrap();
            assert_eq!(event["batch_folder_path"], "/scripts");
            assert_eq!(event["font_size"], 20);
            assert_eq!(event["origin"], Value::Null);
        }
    }

    #[test]
    fn saved_settings_are_applied_to_live_state() {
        // What `setup` does on launch.
        let (state, _tmp) = make_test_state();
        for (saved, live) in [
            ("raw", LineEnding::Raw),
            ("cr_to_lf", LineEnding::CrToLf),
            ("lf_to_crlf", LineEnding::LfToCrLf),
            ("cr_to_crlf", LineEnding::CrToLfCr),
            ("not a mode", LineEnding::CrToLfCr),
        ] {
            apply_live_settings(
                &state,
                &settings::AppSettings {
                    line_ending: saved.into(),
                    local_echo: true,
                    ..Default::default()
                },
            );
            assert_eq!(*state.line_ending.lock().unwrap(), live, "{saved}");
        }
        assert!(state.local_echo.load(Ordering::Relaxed));
    }

    #[test]
    fn test_line_ending_modes() {
        let modes = vec![
            ("raw", LineEnding::Raw),
            ("cr_to_crlf", LineEnding::CrToLfCr),
            ("cr_to_lf", LineEnding::CrToLf),
            ("lf_to_crlf", LineEnding::LfToCrLf),
        ];
        for (name, expected) in modes {
            let le = match name {
                "raw" => LineEnding::Raw,
                "cr_to_crlf" => LineEnding::CrToLfCr,
                "cr_to_lf" => LineEnding::CrToLf,
                "lf_to_crlf" => LineEnding::LfToCrLf,
                _ => panic!("unknown"),
            };
            assert_eq!(le, expected);
        }
    }

    #[test]
    fn test_sessions_map_initially_empty() {
        let (state, _tmp) = make_test_state();
        let sessions = state.sessions.lock().unwrap();
        assert!(sessions.is_empty());
    }

    #[test]
    fn test_no_active_session_initially() {
        let (state, _tmp) = make_test_state();
        let active = state.active_session_id.lock().unwrap();
        assert!(active.is_none());
    }

    #[test]
    fn test_resolve_session_id_none_without_active() {
        let (state, _tmp) = make_test_state();
        let result = resolve_session_id(&state, None);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("No active session"));
    }

    /// Put sessions without an open port into the registry.
    fn add_fake_sessions(state: &AppState, ids: &[&str]) {
        let mut sessions = state.sessions.lock().unwrap();
        for id in ids {
            let port = format!("/dev/fake-{id}");
            let serial = SerialSession::disconnected_for_test(&port, &SerialConfig::default());
            sessions.insert(
                id.to_string(),
                SessionEntry::new(id.to_string(), port, 115200, serial),
            );
        }
    }

    #[test]
    fn test_resolve_session_id_uses_the_only_session() {
        let (state, _tmp) = make_test_state();
        add_fake_sessions(&state, &["only"]);
        assert_eq!(resolve_session_id(&state, None).unwrap(), "only");
    }

    /// With two devices open, a command that names neither must not run on
    /// one of them, whatever the default pointer says (gh #357).
    #[test]
    fn test_resolve_session_id_refuses_to_guess_between_sessions() {
        let (state, _tmp) = make_test_state();
        add_fake_sessions(&state, &["sid-a", "sid-b"]);
        *state.active_session_id.lock().unwrap() = Some("sid-a".to_string());

        let err = resolve_session_id(&state, None).unwrap_err();
        assert!(err.contains("sid-a (/dev/fake-sid-a)"), "{err}");
        assert!(err.contains("sid-b (/dev/fake-sid-b)"), "{err}");
    }

    /// The window and the socket clients' default are separate: a client
    /// moving its default must not redirect the window's macros, and a window
    /// showing no terminal must not leave them pointed at the last one
    /// (gh #357).
    #[test]
    fn test_window_selection_is_independent_of_the_client_default() {
        let (state, _tmp) = make_test_state();
        add_fake_sessions(&state, &["sid-a", "sid-b"]);
        let window = |state: &AppState| state.window_session_id.lock().unwrap().clone();
        let default = |state: &AppState| state.active_session_id.lock().unwrap().clone();

        show_in_window(&state, Some("sid-a".into())).unwrap();
        assert_eq!(window(&state).as_deref(), Some("sid-a"));
        assert_eq!(default(&state).as_deref(), Some("sid-a"));

        // What the control socket's `select_session` does.
        *state.active_session_id.lock().unwrap() = Some("sid-b".into());
        assert_eq!(window(&state).as_deref(), Some("sid-a"));

        show_in_window(&state, None).unwrap();
        assert_eq!(window(&state), None);
        assert_eq!(default(&state).as_deref(), Some("sid-b"));

        assert!(show_in_window(&state, Some("gone".into())).is_err());
    }

    #[test]
    fn test_modbus_clients_map_initially_empty() {
        let (state, _tmp) = make_test_state();
        assert!(state.modbus_clients.lock().unwrap().is_empty());
    }

    #[test]
    fn test_modbus_profile_store_initially_empty() {
        let (state, _tmp) = make_test_state();
        assert!(state.modbus_profile_store.lock().unwrap().list().is_empty());
    }

    #[test]
    fn test_modbus_profile_save_and_list() {
        let (state, _tmp) = make_test_state();
        let profile = ModbusDeviceProfile {
            id: "test-1".into(),
            name: "Test PLC".into(),
            config: ModbusClientConfig::default(),
            poll_interval_ms: 500,
            registers: Vec::new(),
            last_used: None,
        };
        {
            let mut store = state.modbus_profile_store.lock().unwrap();
            store.add(profile.clone());
            store.save().unwrap();
        }
        let list = state.modbus_profile_store.lock().unwrap().list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "test-1");
    }

    #[test]
    fn test_modbus_session_info_from_entry() {
        use modbus::transport::{
            FrameObserver, ModbusResponse, ModbusTransport, ModbusTransportError,
        };

        // Stub transport that never sees traffic — just for is_connected() surface.
        struct Stub;
        impl ModbusTransport for Stub {
            fn send_request(
                &mut self,
                _u: u8,
                _f: u8,
                _d: &[u8],
                _t: Duration,
            ) -> Result<ModbusResponse, ModbusTransportError> {
                Err(ModbusTransportError::NotConnected)
            }
            fn send_broadcast(&mut self, _f: u8, _d: &[u8]) -> Result<(), ModbusTransportError> {
                Err(ModbusTransportError::NotConnected)
            }
            fn is_connected(&self) -> bool {
                true
            }
            fn set_on_frame_sent(&mut self, _: Option<FrameObserver>) {}
            fn set_on_frame_received(&mut self, _: Option<FrameObserver>) {}
        }

        let client = ModbusClient::new(Box::new(Stub), TransportKind::Rtu);
        let entry = ModbusSessionEntry {
            id: "s1".into(),
            name: "Stub".into(),
            config: ModbusClientConfig::default(),
            client,
        };
        let info = ModbusSessionInfo::from(&entry);
        assert_eq!(info.id, "s1");
        assert_eq!(info.name, "Stub");
        assert!(info.connected);
        assert!(!info.polling);
    }

    #[test]
    fn test_resolve_session_id_explicit() {
        let (state, _tmp) = make_test_state();
        let result = resolve_session_id(&state, Some("explicit-id".to_string()));
        assert_eq!(result.unwrap(), "explicit-id");
    }

    #[test]
    fn test_list_sessions_empty() {
        let (state, _tmp) = make_test_state();
        let sessions = state.sessions.lock().unwrap();
        let list: Vec<SessionInfoResponse> = sessions
            .values()
            .map(|e| SessionInfoResponse {
                id: e.id.clone(),
                session_type: e.session_type.clone(),
                name: e.name.clone(),
                port: e.name.clone(),
                baud: e.baud,
                connected: e.is_connected(),
                transport: None,
                client_count: 0,
                folder: None,
            })
            .collect();
        assert!(list.is_empty());
    }

    /// A real shell, and the folder that is shown for it (gh #445).
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    mod shell_folder {
        use super::*;
        use std::sync::atomic::AtomicUsize;
        use std::time::Instant;

        struct Shell {
            sessions: SessionsMap,
            changes: Arc<AtomicUsize>,
        }

        impl Shell {
            fn open() -> Self {
                let sessions: SessionsMap = Arc::default();
                let changes = Arc::new(AtomicUsize::new(0));
                let c = changes.clone();
                let count = Arc::new(move || {
                    c.fetch_add(1, Ordering::SeqCst);
                });
                let look = follow_shell_folder(sessions.clone(), "s".into(), count);
                let pty = PtySession::open_shell().unwrap();
                let entry = SessionEntry::new_pty("s".into(), "shell".into(), "s".into(), pty);
                register_and_start_reader(&sessions, entry, move |_: &[u8]| look());
                let shell = Self { sessions, changes };
                shell.wait("no folder at the start", |e| e.folder.get().is_some());
                shell
            }

            fn with<T>(&self, f: impl FnOnce(&mut SessionEntry) -> T) -> T {
                f(self.sessions.lock().unwrap().get_mut("s").unwrap())
            }

            fn type_in(&self, line: &str) {
                self.with(|e| e.write(line.as_bytes())).unwrap();
            }

            /// For up to 20 s, since a busy machine can take seconds to start a
            /// program (gh #402). Returns when it was so.
            fn wait(&self, problem: &str, so: impl Fn(&mut SessionEntry) -> bool) -> Instant {
                let deadline = Instant::now() + Duration::from_secs(20);
                while !self.with(&so) {
                    assert!(Instant::now() < deadline, "{problem}");
                    std::thread::sleep(Duration::from_millis(10));
                }
                Instant::now()
            }

            fn shows(&self, folder: &str) {
                self.wait(&format!("{folder} is not shown"), |e| {
                    e.folder.get().is_some_and(|f| f.path == folder)
                });
            }

            /// Type `cd` and check that the new folder is shown in time.
            fn goes_to(&self, folder: &str) {
                self.type_in(&format!("cd '{folder}'\n"));
                // From when the shell is there, however long it took.
                let there = self.wait("cd did nothing", |e| match &e.backend {
                    SessionBackend::Pty(pty) => pty
                        .look_at_shell()
                        .is_some_and(|look| look.folder == folder),
                    _ => false,
                });
                self.shows(folder);
                let took = there.elapsed();
                assert!(took < Duration::from_secs(2), "shown after {took:?}");
            }
        }

        impl Drop for Shell {
            fn drop(&mut self) {
                let entry = self.sessions.lock().unwrap().remove("s");
                drop(entry);
            }
        }

        /// Two folders, and the temporary one that holds them.
        fn folders() -> (tempfile::TempDir, String, String) {
            let tmp = tempfile::tempdir().unwrap();
            let make = |name: &str| {
                let folder = tmp.path().join(name);
                std::fs::create_dir(&folder).unwrap();
                let folder = folder.canonicalize().unwrap();
                folder.to_string_lossy().into_owned()
            };
            let (a, b) = (make("one"), make("two \u{e9}"));
            (tmp, a, b)
        }

        #[test]
        fn cd_changes_it() {
            let (_tmp, one, two) = folders();
            let shell = Shell::open();
            shell.goes_to(&one);
            let list = session_list_snapshot(&shell.sessions);
            assert_eq!(list[0].folder.as_ref().unwrap().path, one);

            // Output alone is no news for the interface.
            let before = shell.changes.load(Ordering::SeqCst);
            for _ in 0..3 {
                shell.type_in("echo hello\n");
                std::thread::sleep(Duration::from_millis(300));
            }
            assert_eq!(shell.changes.load(Ordering::SeqCst), before);
            shell.goes_to(&two);
        }

        #[test]
        fn cd_changes_it_while_a_job_prints_without_a_pause() {
            let (_tmp, one, two) = folders();
            let shell = Shell::open();
            shell.type_in(
                "sh -c 'i=0; while [ $i -lt 1500 ]; do echo x; sleep 0.01; i=$((i+1)); done' &\n",
            );
            shell.goes_to(&one);
            shell.goes_to(&two);
        }

        #[test]
        fn a_program_can_tell_another_one_until_it_ends() {
            let (_tmp, one, _) = folders();
            let shell = Shell::open();
            shell.goes_to(&one);
            // Nothing has the terminal but the shell.
            shell.wait("the shell is busy", |e| match &e.backend {
                SessionBackend::Pty(pty) => {
                    pty.look_at_shell().is_some_and(|l| l.program.is_none())
                }
                _ => false,
            });
            assert!(!shell.with(|e| e.told_folder("far.example", "/srv")));

            shell.type_in("cat\n");
            shell.wait("cat never got the terminal", |e| {
                e.told_folder("far.example", "/srv")
            });
            let folder = shell.with(|e| e.folder.get().cloned()).unwrap();
            assert_eq!(folder.host.as_deref(), Some("far.example"));
            shell.type_in("still there\n");
            std::thread::sleep(Duration::from_millis(500));
            shell.shows("/srv");

            shell.type_in("\x04");
            shell.shows(&one);
        }

        /// As in `ssh host; make`, where the shell is not back for a long time.
        #[test]
        fn the_folder_of_a_program_goes_with_it_when_another_one_follows() {
            let (_tmp, one, _) = folders();
            let shell = Shell::open();
            shell.goes_to(&one);
            shell.type_in("cat; sh -c 'echo x; sleep 60'\n");
            shell.wait("cat never got the terminal", |e| {
                e.told_folder("far.example", "/srv")
            });
            shell.type_in("\x04");
            shell.shows(&one);
        }
    }

    #[test]
    fn test_translate_line_ending_raw() {
        let data = b"\r\n\r";
        assert_eq!(translate_line_ending(data, LineEnding::Raw), data.to_vec());
    }

    #[test]
    fn test_translate_line_ending_cr_to_lf() {
        let data = b"hello\rworld\r";
        let result = translate_line_ending(data, LineEnding::CrToLf);
        assert_eq!(result, b"hello\nworld\n");
    }

    #[test]
    fn test_translate_line_ending_lf_to_crlf() {
        let data = b"hello\nworld\n";
        let result = translate_line_ending(data, LineEnding::LfToCrLf);
        assert_eq!(result, b"hello\r\nworld\r\n");
    }

    // ── save_activity_report (gh #230) ──────────────────────────────────

    fn activity_row(ts: u64, client: &str, action: &str, ok: bool) -> ActivityReportRow {
        ActivityReportRow {
            timestamp: ts,
            action: action.into(),
            client: client.into(),
            detail: Some("14 B".into()),
            ok,
            session_label: None,
        }
    }

    #[test]
    fn test_save_activity_report_plain_lists_every_row() {
        let dir = std::env::temp_dir().join(format!("act-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("activity.log");

        save_activity_report(
            path.to_string_lossy().to_string(),
            "/dev/ttyUSB0".into(),
            vec![
                activity_row(1_700_000_000_000, "bothwire (pid 7)", "send", true),
                activity_row(
                    1_700_000_001_000,
                    "bothwire-mcp (pid 9)",
                    "send_break",
                    false,
                ),
            ],
            false,
        )
        .unwrap();

        let out = std::fs::read_to_string(&path).unwrap();
        assert!(out.contains("Scope:   /dev/ttyUSB0"), "{out}");
        assert!(out.contains("Entries: 2"), "{out}");
        assert!(out.contains("bothwire (pid 7)"), "{out}");
        assert!(out.contains("send_break"), "{out}");
        // A failed row is marked, or the export loses what the panel shows.
        assert!(
            out.lines()
                .any(|l| l.contains('!') && l.contains("send_break")),
            "{out}"
        );
        // HTML not requested, so not written.
        assert!(!path.with_extension("html").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_activity_report_html_escapes_and_marks_failures() {
        let dir = std::env::temp_dir().join(format!("act-html-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("activity.log");

        let mut row = activity_row(
            1_700_000_000_000,
            "<script>alert(1)</script>",
            "send",
            false,
        );
        row.session_label = Some("/dev/tty<&>".into());
        save_activity_report(
            path.to_string_lossy().to_string(),
            "all sessions & more".into(),
            vec![row],
            true,
        )
        .unwrap();

        let html = std::fs::read_to_string(path.with_extension("html")).unwrap();
        assert!(
            html.contains("&lt;script&gt;"),
            "client not escaped: {html}"
        );
        assert!(
            !html.contains("<script>alert"),
            "raw script tag survived: {html}"
        );
        assert!(
            html.contains("all sessions &amp; more"),
            "title not escaped"
        );
        assert!(
            html.contains("/dev/tty&lt;&amp;&gt;"),
            "session label not escaped"
        );
        assert!(
            html.contains("class=\"failed\""),
            "failure not marked: {html}"
        );
        // Print stylesheet, like the other exports.
        assert!(html.contains("@media print"), "{html}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// UTC, with the Z said out loud — an exported file gets shared, and a bare
    /// local time with no offset is ambiguous off this machine.
    #[test]
    fn test_activity_timestamp_is_utc_and_says_so() {
        assert_eq!(format_activity_timestamp(0), "00:00:00Z");
        assert_eq!(format_activity_timestamp(1_787_056_496_000), "12:34:56Z");
    }

    // ── save_batch_report ───────────────────────────────────────────────
    fn batch_tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "bothwire-batch-report-{}-{}.txt",
            name,
            uuid::Uuid::new_v4()
        ))
    }

    #[test]
    fn test_save_batch_report_plain_only_contains_summary_and_rows() {
        let path = batch_tmp("plain");
        let summary = BatchReportSummary {
            passed: 2,
            failed: 1,
            total_ran: 3,
            duration_ms: Some(8700),
            finished_at: Some("2026-04-21T09:00:00Z".into()),
            folder_path: Some("/tmp/scripts".into()),
        };
        let rows = vec![
            BatchReportRow {
                file: "01_init.py".into(),
                status: "passed".into(),
                exit_code: Some(0),
                duration_ms: Some(1200),
            },
            BatchReportRow {
                file: "02_stress.py".into(),
                status: "failed".into(),
                exit_code: Some(1),
                duration_ms: Some(8500),
            },
        ];
        let messages = vec![ScriptLogMessage {
            level: "info".into(),
            text: "starting".into(),
            ts_ms: 0,
        }];

        save_batch_report(
            path.to_string_lossy().to_string(),
            summary,
            rows,
            messages,
            false,
        )
        .unwrap();

        let got = std::fs::read_to_string(&path).unwrap();
        assert!(got.contains("Bothwire Batch Report"));
        assert!(got.contains("2 passed, 1 failed, 3 total"));
        assert!(got.contains("01_init.py"));
        assert!(got.contains("[PASS]"));
        assert!(got.contains("02_stress.py"));
        assert!(got.contains("[FAIL]"));
        assert!(got.contains("Folder:   /tmp/scripts"));
        assert!(got.contains("Duration: 8.7s"));
        assert!(got.contains("[info] starting"));
        // No html sibling when include_html is false.
        assert!(!path.with_extension("html").exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_save_batch_report_html_includes_table_and_escapes() {
        let path = batch_tmp("html");
        let summary = BatchReportSummary {
            passed: 1,
            failed: 0,
            total_ran: 1,
            duration_ms: None,
            finished_at: None,
            folder_path: Some("/tmp/<scripts>".into()),
        };
        let rows = vec![BatchReportRow {
            file: "<bad>&go.py".into(),
            status: "passed".into(),
            exit_code: Some(0),
            duration_ms: Some(500),
        }];
        let messages = vec![ScriptLogMessage {
            level: "fail".into(),
            text: "boom <xml>".into(),
            ts_ms: 0,
        }];

        save_batch_report(
            path.to_string_lossy().to_string(),
            summary,
            rows,
            messages,
            true,
        )
        .unwrap();

        let html_path = path.with_extension("html");
        assert!(html_path.exists(), "html sibling should have been written");
        let html = std::fs::read_to_string(&html_path).unwrap();
        assert!(html.contains("<h1>Bothwire Batch Report</h1>"));
        // Path escaped.
        assert!(html.contains("/tmp/&lt;scripts&gt;"));
        // Row file escaped.
        assert!(html.contains("&lt;bad&gt;&amp;go.py"));
        // Log entry escaped.
        assert!(html.contains("boom &lt;xml&gt;"));
        assert!(html.contains("<table>"));
        assert!(html.contains("class=\"pass\""));

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&html_path);
    }

    #[test]
    fn test_save_batch_report_skipped_and_missing_fields() {
        let path = batch_tmp("skip");
        let summary = BatchReportSummary {
            passed: 1,
            failed: 0,
            total_ran: 2,
            duration_ms: None,
            finished_at: None,
            folder_path: None,
        };
        let rows = vec![
            BatchReportRow {
                file: "a.py".into(),
                status: "passed".into(),
                exit_code: Some(0),
                duration_ms: Some(200),
            },
            BatchReportRow {
                file: "b.py".into(),
                status: "skipped".into(),
                exit_code: None,
                duration_ms: None,
            },
        ];
        save_batch_report(
            path.to_string_lossy().to_string(),
            summary,
            rows,
            vec![],
            false,
        )
        .unwrap();
        let got = std::fs::read_to_string(&path).unwrap();
        assert!(got.contains("[SKIP]"));
        assert!(got.contains("b.py"));
        assert!(!got.contains("Folder:"));
        assert!(!got.contains("Duration:"));
        let _ = std::fs::remove_file(&path);
    }

    // =======================================================================
    // Modbus IPC end-to-end tests
    //
    // `#[tauri::command]` functions need a `State<AppState>` and `AppHandle`
    // that we can't construct outside a Tauri harness, so these tests
    // exercise the helpers the commands delegate to (`with_modbus_client_map`,
    // `run_poll_tick`) plus the raw state map. Every code path that carries
    // real logic is covered; the command functions themselves become ~one-
    // line wrappers that Tauri's macro layer compiles for us.
    // =======================================================================

    mod modbus_ipc {
        use super::*;
        use modbus::client::{ModbusClient, TransportKind};
        use modbus::ipc::{ModbusSessionEntry, PollTarget};
        use modbus::test_support::MockTransport;
        use modbus::transport::{ModbusResponse, ModbusTransportError};

        fn inject_session(
            map: &ModbusSessionsMap,
            id: &str,
            responses: Vec<Result<ModbusResponse, ModbusTransportError>>,
        ) {
            let mock = MockTransport::new(responses);
            let client = ModbusClient::new(Box::new(mock), TransportKind::Rtu);
            let entry = ModbusSessionEntry {
                id: id.to_string(),
                name: format!("test-{}", id),
                config: ModbusClientConfig::default(),
                client,
            };
            map.lock().unwrap().insert(id.to_string(), entry);
        }

        // ---- with_modbus_client_map ---------------------------------------

        #[test]
        fn test_with_modbus_client_map_success() {
            let (state, _tmp) = make_test_state();
            inject_session(
                &state.modbus_clients,
                "s1",
                vec![Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x03,
                    data: vec![0x02, 0x00, 0x2A],
                })],
            );
            let regs = with_modbus_client_map(&state.modbus_clients, "s1", |client| {
                client
                    .read_holding_registers(0x01, 0x0000, 1)
                    .map_err(modbus_err_to_string)
            })
            .unwrap();
            assert_eq!(regs.len(), 1);
            assert_eq!(regs[0].raw_value, 42);
            assert_eq!(regs[0].address, 0);
        }

        #[test]
        fn test_with_modbus_client_map_not_found() {
            let (state, _tmp) = make_test_state();
            let err =
                with_modbus_client_map::<()>(&state.modbus_clients, "nonexistent", |_| Ok(()))
                    .unwrap_err();
            assert!(
                err.contains("not found"),
                "expected 'not found' in: {}",
                err
            );
            assert!(err.contains("nonexistent"));
        }

        #[test]
        fn test_with_modbus_client_map_surfaces_exception() {
            let (state, _tmp) = make_test_state();
            inject_session(
                &state.modbus_clients,
                "s1",
                vec![Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x83, // exception
                    data: vec![0x02],    // Illegal Data Address
                })],
            );
            let err = with_modbus_client_map(&state.modbus_clients, "s1", |client| {
                client
                    .read_holding_registers(0x01, 0, 1)
                    .map_err(modbus_err_to_string)
            })
            .unwrap_err();
            assert!(
                err.contains("Illegal Data Address"),
                "expected exception message, got: {}",
                err
            );
        }

        #[test]
        fn test_with_modbus_client_map_write_round_trip() {
            let (state, _tmp) = make_test_state();
            inject_session(
                &state.modbus_clients,
                "s1",
                vec![Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x06,
                    data: vec![0x00, 0x05, 0x12, 0x34],
                })],
            );
            let result = with_modbus_client_map(&state.modbus_clients, "s1", |client| {
                client
                    .write_single_register(0x01, 0x0005, 0x1234)
                    .map_err(modbus_err_to_string)
            });
            assert!(result.is_ok());
        }

        #[test]
        fn test_sessions_list_reflects_map() {
            let (state, _tmp) = make_test_state();
            assert_eq!(state.modbus_clients.lock().unwrap().len(), 0);
            inject_session(&state.modbus_clients, "a", vec![]);
            inject_session(&state.modbus_clients, "b", vec![]);
            let map = state.modbus_clients.lock().unwrap();
            assert_eq!(map.len(), 2);
            let mut ids: Vec<&String> = map.keys().collect();
            ids.sort();
            assert_eq!(ids, vec!["a", "b"]);
        }

        #[test]
        fn test_disconnect_removes_from_map_and_stops_polling() {
            let (state, _tmp) = make_test_state();
            inject_session(&state.modbus_clients, "s1", vec![]);
            let client_arc = state
                .modbus_clients
                .lock()
                .unwrap()
                .get("s1")
                .unwrap()
                .client
                .clone();
            // Start polling so we can verify stop_polling ran.
            client_arc.start_polling(Duration::from_millis(50), |_| {});
            assert!(client_arc.is_polling());
            // Mirror modbus_disconnect's logic.
            let entry = state.modbus_clients.lock().unwrap().remove("s1");
            assert!(entry.is_some());
            entry.unwrap().client.stop_polling();
            std::thread::sleep(Duration::from_millis(80));
            assert!(!client_arc.is_polling());
            assert!(state.modbus_clients.lock().unwrap().is_empty());
        }

        // ---- run_poll_tick --------------------------------------------------

        fn mk_client_for_tick(
            responses: Vec<Result<ModbusResponse, ModbusTransportError>>,
        ) -> Arc<ModbusClient> {
            ModbusClient::new(Box::new(MockTransport::new(responses)), TransportKind::Rtu)
        }

        #[test]
        fn test_run_poll_tick_holding_registers_emits_data() {
            let client = mk_client_for_tick(vec![Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x03,
                data: vec![0x02, 0x00, 0x7B],
            })]);
            let target = PollTarget {
                unit_id: 0x01,
                function_code: 0x03,
                start_address: 100,
                quantity: 1,
                data_type: None,
                word_order: None,
                label: None,
            };
            match run_poll_tick(&client, &[target]) {
                PollTickOutcome::Data { registers, coils } => {
                    assert_eq!(registers.len(), 1);
                    assert_eq!(registers[0].raw_value, 123);
                    assert_eq!(registers[0].address, 100);
                    assert!(coils.is_empty());
                }
                PollTickOutcome::Error(e) => panic!("unexpected error: {}", e),
            }
        }

        #[test]
        fn test_run_poll_tick_coils_emits_data() {
            let client = mk_client_for_tick(vec![Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x01,
                data: vec![0x01, 0b0000_0101],
            })]);
            let target = PollTarget {
                unit_id: 0x01,
                function_code: 0x01,
                start_address: 0,
                quantity: 4,
                data_type: None,
                word_order: None,
                label: None,
            };
            match run_poll_tick(&client, &[target]) {
                PollTickOutcome::Data { registers, coils } => {
                    assert!(registers.is_empty());
                    assert_eq!(coils, vec![true, false, true, false]);
                }
                PollTickOutcome::Error(e) => panic!("unexpected error: {}", e),
            }
        }

        #[test]
        fn test_run_poll_tick_mixed_targets_accumulates() {
            let client = mk_client_for_tick(vec![
                // First target: 2 registers
                Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x03,
                    data: vec![0x04, 0x00, 0x01, 0x00, 0x02],
                }),
                // Second target: 3 coils
                Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x02,
                    data: vec![0x01, 0b0000_0111],
                }),
            ]);
            let targets = vec![
                PollTarget {
                    unit_id: 0x01,
                    function_code: 0x03,
                    start_address: 10,
                    quantity: 2,
                    data_type: None,
                    word_order: None,
                    label: None,
                },
                PollTarget {
                    unit_id: 0x01,
                    function_code: 0x02,
                    start_address: 0,
                    quantity: 3,
                    data_type: None,
                    word_order: None,
                    label: None,
                },
            ];
            match run_poll_tick(&client, &targets) {
                PollTickOutcome::Data { registers, coils } => {
                    assert_eq!(registers.len(), 2);
                    assert_eq!(registers[0].raw_value, 1);
                    assert_eq!(registers[1].raw_value, 2);
                    assert_eq!(coils, vec![true, true, true]);
                }
                PollTickOutcome::Error(e) => panic!("unexpected error: {}", e),
            }
        }

        #[test]
        fn test_run_poll_tick_timeout_emits_error() {
            let client = mk_client_for_tick(vec![Err(ModbusTransportError::Timeout)]);
            let target = PollTarget {
                unit_id: 0x01,
                function_code: 0x03,
                start_address: 0,
                quantity: 1,
                data_type: None,
                word_order: None,
                label: None,
            };
            client.set_retries(0);
            client.set_timeout(Duration::from_millis(10));
            match run_poll_tick(&client, &[target]) {
                PollTickOutcome::Error(msg) => {
                    assert!(
                        msg.contains("timeout") || msg.contains("Timeout"),
                        "expected timeout in message, got: {}",
                        msg
                    );
                }
                PollTickOutcome::Data { .. } => panic!("expected error, got data"),
            }
        }

        #[test]
        fn test_run_poll_tick_exception_emits_error() {
            let client = mk_client_for_tick(vec![Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x83,
                data: vec![0x01],
            })]);
            let target = PollTarget {
                unit_id: 0x01,
                function_code: 0x03,
                start_address: 0,
                quantity: 1,
                data_type: None,
                word_order: None,
                label: None,
            };
            match run_poll_tick(&client, &[target]) {
                PollTickOutcome::Error(msg) => {
                    assert!(
                        msg.contains("Illegal Function"),
                        "expected exception name, got: {}",
                        msg
                    );
                }
                PollTickOutcome::Data { .. } => {
                    panic!("expected error, got data")
                }
            }
        }

        #[test]
        fn test_run_poll_tick_halts_on_first_error() {
            // If target 1 fails, target 2 should never fire. Second response
            // stays in the queue unconsumed — we can't directly inspect it,
            // but we can assert the outcome is Error (not Data with partial
            // results) and that the error references target 1's context.
            let client = mk_client_for_tick(vec![
                Err(ModbusTransportError::Timeout),
                Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x03,
                    data: vec![0x02, 0x00, 0x0A],
                }),
            ]);
            client.set_retries(0);
            client.set_timeout(Duration::from_millis(10));
            let targets = vec![
                PollTarget {
                    unit_id: 0x01,
                    function_code: 0x03,
                    start_address: 0,
                    quantity: 1,
                    data_type: None,
                    word_order: None,
                    label: None,
                },
                PollTarget {
                    unit_id: 0x01,
                    function_code: 0x03,
                    start_address: 10,
                    quantity: 1,
                    data_type: None,
                    word_order: None,
                    label: None,
                },
            ];
            match run_poll_tick(&client, &targets) {
                PollTickOutcome::Error(_) => {}
                PollTickOutcome::Data { .. } => {
                    panic!("tick should have halted on first error")
                }
            }
        }

        #[test]
        fn test_run_poll_tick_unknown_function_code() {
            let client = mk_client_for_tick(vec![]);
            let target = PollTarget {
                unit_id: 0x01,
                function_code: 0x05, // valid FC, but not a read — tick rejects
                start_address: 0,
                quantity: 1,
                data_type: None,
                word_order: None,
                label: None,
            };
            match run_poll_tick(&client, &[target]) {
                PollTickOutcome::Error(msg) => {
                    assert!(
                        msg.contains("Unsupported poll function code"),
                        "got: {}",
                        msg
                    );
                }
                PollTickOutcome::Data { .. } => panic!("expected error"),
            }
        }

        #[test]
        fn test_run_poll_tick_empty_targets() {
            let client = mk_client_for_tick(vec![]);
            match run_poll_tick(&client, &[]) {
                PollTickOutcome::Data { registers, coils } => {
                    assert!(registers.is_empty());
                    assert!(coils.is_empty());
                }
                PollTickOutcome::Error(e) => panic!("unexpected error: {}", e),
            }
        }

        // ---- Event payload serialization ----------------------------------

        #[test]
        fn test_data_changed_event_serialization() {
            let ev = ModbusDataChangedEvent {
                session_id: "sess-123".into(),
                registers: vec![RegisterValue {
                    address: 40001,
                    raw_value: 0x1234,
                    timestamp: 1000,
                }],
                coils: vec![true, false],
            };
            let json = serde_json::to_string(&ev).unwrap();
            assert!(json.contains("\"sessionId\":\"sess-123\""));
            assert!(json.contains("\"raw_value\":4660"));
            assert!(json.contains("\"coils\":[true,false]"));
        }

        #[test]
        fn test_poll_error_event_serialization() {
            let ev = ModbusPollErrorEvent {
                session_id: "sess-123".into(),
                error: "Response timeout".into(),
            };
            let json = serde_json::to_string(&ev).unwrap();
            assert!(json.contains("\"sessionId\":\"sess-123\""));
            assert!(json.contains("\"error\":\"Response timeout\""));
        }
    }

    // =======================================================================
    // Modbus server (simulator) command-layer tests
    //
    // The `#[tauri::command]` functions need a `State<AppState>` we can't build
    // outside a Tauri harness, so these exercise the `*_in_map` helpers the
    // commands delegate to. Servers bind to 127.0.0.1:0 (kernel-assigned port)
    // so tests don't collide. A real `ModbusClient` over TCP drives them so the
    // observer/frame-log path is covered end-to-end.
    // =======================================================================

    // =======================================================================
    // Modbus connections as first-class sessions (gh #191)
    //
    // Covers the cross-registry serial-port conflict check and the flattened
    // session summaries that `list_sessions` (Tauri + control socket) reports.
    // =======================================================================

    mod modbus_as_sessions {
        use super::*;
        use modbus::client::{ModbusClient, TransportKind};
        use modbus::ipc::{ModbusServerConfig, ModbusSessionEntry};
        use modbus::test_support::MockTransport;

        fn serial_client_config(port: &str, baud: u32) -> ModbusClientConfig {
            ModbusClientConfig {
                transport_type: ModbusTransportType::SerialRtu,
                serial_port: port.to_string(),
                serial_config: SerialConfig {
                    baud_rate: baud,
                    ..SerialConfig::default()
                },
                unit_id: 7,
                ..ModbusClientConfig::default()
            }
        }

        fn tcp_client_config(host: &str, port: u16) -> ModbusClientConfig {
            ModbusClientConfig {
                transport_type: ModbusTransportType::Tcp,
                tcp_host: host.to_string(),
                tcp_port: port,
                ..ModbusClientConfig::default()
            }
        }

        fn inject_modbus(
            map: &ModbusSessionsMap,
            id: &str,
            name: &str,
            config: ModbusClientConfig,
        ) {
            let client =
                ModbusClient::new(Box::new(MockTransport::new(vec![])), TransportKind::Rtu);
            map.lock().unwrap().insert(
                id.to_string(),
                ModbusSessionEntry {
                    id: id.to_string(),
                    name: name.to_string(),
                    config,
                    client,
                },
            );
        }

        // ---- port conflicts ------------------------------------------------

        #[test]
        fn test_port_conflict_error_none_when_port_free() {
            let holders = vec![PortHolder {
                kind: "session",
                id: "abc".into(),
                name: "/dev/ttyUSB0".into(),
                port: "/dev/ttyUSB0".into(),
            }];
            assert!(port_conflict_error("/dev/ttyUSB1", &holders).is_none());
            assert!(port_conflict_error("/dev/ttyUSB0", &[]).is_none());
        }

        #[test]
        fn test_port_conflict_error_names_the_holder() {
            let holders = vec![PortHolder {
                kind: "Modbus session",
                id: "mb-1".into(),
                name: "PLC #7".into(),
                port: "/dev/ttyUSB0".into(),
            }];
            let err = port_conflict_error("/dev/ttyUSB0", &holders).expect("expected a conflict");
            assert!(err.contains("/dev/ttyUSB0"), "{}", err);
            assert!(err.contains("Modbus session"), "{}", err);
            assert!(err.contains("PLC #7"), "{}", err);
            assert!(err.contains("mb-1"), "{}", err);
        }

        #[test]
        fn test_modbus_port_holders_only_reports_serial_transports() {
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            inject_modbus(
                &clients,
                "rtu",
                "RTU dev",
                serial_client_config("/dev/ttyUSB0", 19200),
            );
            inject_modbus(
                &clients,
                "ascii",
                "ASCII dev",
                ModbusClientConfig {
                    transport_type: ModbusTransportType::SerialAscii,
                    serial_port: "/dev/ttyUSB1".into(),
                    ..ModbusClientConfig::default()
                },
            );
            inject_modbus(
                &clients,
                "tcp",
                "TCP dev",
                tcp_client_config("10.0.0.5", 502),
            );
            // A serial transport with no port set holds nothing.
            inject_modbus(&clients, "empty", "Unset", serial_client_config("", 9600));

            let mut ports: Vec<String> = modbus_port_holders(&clients)
                .into_iter()
                .map(|h| h.port)
                .collect();
            ports.sort();
            assert_eq!(ports, vec!["/dev/ttyUSB0", "/dev/ttyUSB1"]);
        }

        #[test]
        fn test_ensure_port_available_rejects_port_held_by_modbus() {
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            inject_modbus(
                &clients,
                "mb-1",
                "PLC #7",
                serial_client_config("/dev/ttyUSB0", 19200),
            );

            let err = ensure_port_available("/dev/ttyUSB0", &sessions, &clients).unwrap_err();
            assert!(err.contains("already open in Bothwire"), "{}", err);
            assert!(err.contains("PLC #7"), "{}", err);

            // A different port is still free.
            assert!(ensure_port_available("/dev/ttyUSB1", &sessions, &clients).is_ok());
        }

        #[test]
        fn test_ensure_port_available_ok_with_empty_registries() {
            let sessions: SessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            assert!(ensure_port_available("/dev/ttyUSB0", &sessions, &clients).is_ok());
        }

        // ---- session summaries ---------------------------------------------

        #[test]
        fn test_summaries_describe_serial_client() {
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let servers: ModbusServersMap = Arc::new(Mutex::new(HashMap::new()));
            inject_modbus(
                &clients,
                "mb-1",
                "PLC #7",
                serial_client_config("/dev/ttyUSB0", 19200),
            );

            let summaries = modbus_session_summaries(&clients, &servers);
            assert_eq!(summaries.len(), 1);
            let s = &summaries[0];
            assert_eq!(s.id, "mb-1");
            assert_eq!(s.session_type, "modbus");
            assert_eq!(s.name, "PLC #7");
            assert_eq!(s.endpoint, "/dev/ttyUSB0");
            assert_eq!(s.transport, "RTU");
            assert_eq!(s.baud, 19200);
            assert_eq!(s.unit_id, Some(7));
        }

        #[test]
        fn test_summaries_describe_tcp_client() {
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let servers: ModbusServersMap = Arc::new(Mutex::new(HashMap::new()));
            inject_modbus(
                &clients,
                "mb-tcp",
                "Gateway",
                tcp_client_config("10.0.0.5", 5020),
            );

            let summaries = modbus_session_summaries(&clients, &servers);
            assert_eq!(summaries[0].endpoint, "10.0.0.5:5020");
            assert_eq!(summaries[0].transport, "TCP");
            assert_eq!(summaries[0].baud, 0);
        }

        #[test]
        fn test_summaries_include_running_servers() {
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let servers: ModbusServersMap = Arc::new(Mutex::new(HashMap::new()));
            let info = start_server_in_map(
                &servers,
                ModbusServerConfig {
                    bind_host: "127.0.0.1".into(),
                    bind_port: 0,
                },
                Some("Sim".into()),
            )
            .unwrap();

            let summaries = modbus_session_summaries(&clients, &servers);
            assert_eq!(summaries.len(), 1);
            let s = &summaries[0];
            assert_eq!(s.id, info.id);
            assert_eq!(s.session_type, "modbus-server");
            assert_eq!(s.name, "Sim");
            assert_eq!(s.transport, "TCP Server");
            assert_eq!(s.endpoint, info.bind_address);
            assert_eq!(s.unit_id, None);
            assert!(s.connected);

            stop_server_in_map(&servers, &info.id).unwrap();
        }

        /// `modbus_session_rows` is what both `list_sessions` and the
        /// `sessions-changed` broadcast render, so the mapping onto the generic
        /// session shape has to hold (gh #191).
        #[test]
        fn test_modbus_session_rows_map_onto_the_generic_session_shape() {
            let clients: ModbusSessionsMap = Arc::new(Mutex::new(HashMap::new()));
            let servers: ModbusServersMap = Arc::new(Mutex::new(HashMap::new()));
            inject_modbus(&clients, "mb-1", "PLC", tcp_client_config("10.0.0.5", 502));

            let rows = modbus_session_rows(&clients, &servers);
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            assert_eq!(row.id, "mb-1");
            assert_eq!(row.session_type, "modbus");
            // The endpoint lands in `port` — that is the field the sidebar and
            // the CLI print for a regular session.
            assert_eq!(row.port, "10.0.0.5:502");
            assert_eq!(row.transport.as_deref(), Some("TCP"));
            // No ScriptServer, so nothing can be attached to it.
            assert_eq!(row.client_count, 0);
        }

        #[test]
        fn test_transport_labels() {
            assert_eq!(
                modbus_transport_label(ModbusTransportType::SerialRtu),
                "RTU"
            );
            assert_eq!(
                modbus_transport_label(ModbusTransportType::SerialAscii),
                "ASCII"
            );
            assert_eq!(modbus_transport_label(ModbusTransportType::Tcp), "TCP");
            assert_eq!(
                modbus_transport_label(ModbusTransportType::TcpTunnel),
                "TCP Tunnel"
            );
        }

        #[test]
        fn test_session_info_response_omits_transport_for_regular_sessions() {
            let regular = SessionInfoResponse {
                id: "s1".into(),
                session_type: "serial".into(),
                name: "/dev/ttyUSB0".into(),
                port: "/dev/ttyUSB0".into(),
                baud: 115200,
                connected: true,
                transport: None,
                client_count: 0,
                folder: None,
            };
            let json = serde_json::to_value(&regular).unwrap();
            assert!(json.get("transport").is_none());

            let modbus = SessionInfoResponse {
                transport: Some("RTU".into()),
                ..regular
            };
            let json = serde_json::to_value(&modbus).unwrap();
            assert_eq!(json["transport"], "RTU");
            assert_eq!(json["sessionType"], "serial");
        }
    }

    mod modbus_server_ipc {
        use super::*;
        use modbus::client::{FrameDirection, ModbusClient, TransportKind};
        use modbus::ipc::{ModbusRegisterKind, ModbusServerConfig};
        use modbus::tcp_transport::ModbusTCPTransport;

        fn loopback_config() -> ModbusServerConfig {
            ModbusServerConfig {
                bind_host: "127.0.0.1".to_string(),
                bind_port: 0,
            }
        }

        fn fresh_servers() -> ModbusServersMap {
            Arc::new(Mutex::new(HashMap::new()))
        }

        fn connect_client(addr: &str) -> Arc<ModbusClient> {
            let parts: Vec<&str> = addr.rsplitn(2, ':').collect();
            let port: u16 = parts[0].parse().unwrap();
            let host = parts[1].to_string();
            let transport = ModbusTCPTransport::new(host, port);
            transport.connect(Duration::from_secs(2)).unwrap();
            let c = ModbusClient::new(Box::new(transport), TransportKind::Tcp);
            c.set_timeout(Duration::from_secs(2));
            c.set_retries(0);
            c
        }

        #[test]
        fn test_start_binds_and_status_reports_running() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            assert!(info.running);
            assert!(info.bind_address.starts_with("127.0.0.1:"));
            assert!(!info.bind_address.ends_with(":0")); // kernel picked a real port
            assert_eq!(info.connection_count, 0);
            assert_eq!(info.request_count, 0);

            let status = server_status_from_map(&servers);
            assert_eq!(status.len(), 1);
            assert_eq!(status[0].id, info.id);
        }

        #[test]
        fn test_custom_name_is_used() {
            let servers = fresh_servers();
            let info =
                start_server_in_map(&servers, loopback_config(), Some("My PLC".into())).unwrap();
            assert_eq!(info.name, "My PLC");
        }

        #[test]
        fn test_stop_removes_server() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            stop_server_in_map(&servers, &info.id).unwrap();
            assert!(server_status_from_map(&servers).is_empty());
            // Stopping again is a not-found error.
            let err = stop_server_in_map(&servers, &info.id).unwrap_err();
            assert!(err.contains("not found"));
        }

        #[test]
        fn test_set_and_get_holding_registers_round_trip() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            set_registers_in_map(
                &servers,
                &info.id,
                ModbusRegisterKind::Holding,
                100,
                &[0x1234, 0x5678, 0xABCD],
            )
            .unwrap();
            let got = get_registers_in_map(&servers, &info.id, ModbusRegisterKind::Holding, 100, 3)
                .unwrap();
            assert_eq!(got, vec![0x1234, 0x5678, 0xABCD]);
        }

        #[test]
        fn test_set_and_get_coils_as_zero_one() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            set_registers_in_map(
                &servers,
                &info.id,
                ModbusRegisterKind::Coil,
                0,
                &[1, 0, 5, 0], // any non-zero => true
            )
            .unwrap();
            let got =
                get_registers_in_map(&servers, &info.id, ModbusRegisterKind::Coil, 0, 4).unwrap();
            assert_eq!(got, vec![1, 0, 1, 0]);
        }

        #[test]
        fn test_set_and_get_input_and_discrete() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            set_registers_in_map(&servers, &info.id, ModbusRegisterKind::Input, 5, &[11, 22])
                .unwrap();
            set_registers_in_map(&servers, &info.id, ModbusRegisterKind::Discrete, 5, &[0, 7])
                .unwrap();
            assert_eq!(
                get_registers_in_map(&servers, &info.id, ModbusRegisterKind::Input, 5, 2).unwrap(),
                vec![11, 22]
            );
            assert_eq!(
                get_registers_in_map(&servers, &info.id, ModbusRegisterKind::Discrete, 5, 2)
                    .unwrap(),
                vec![0, 1]
            );
        }

        #[test]
        fn test_set_out_of_range_errors() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            let err = set_registers_in_map(
                &servers,
                &info.id,
                ModbusRegisterKind::Holding,
                0xFFFF,
                &[1, 2, 3],
            )
            .unwrap_err();
            assert!(err.contains("out of bounds"), "got: {}", err);
        }

        #[test]
        fn test_operations_on_missing_server_error() {
            let servers = fresh_servers();
            assert!(
                get_registers_in_map(&servers, "nope", ModbusRegisterKind::Holding, 0, 1)
                    .unwrap_err()
                    .contains("not found")
            );
            assert!(
                set_registers_in_map(&servers, "nope", ModbusRegisterKind::Holding, 0, &[1])
                    .unwrap_err()
                    .contains("not found")
            );
            assert!(server_frame_log_from_map(&servers, "nope")
                .unwrap_err()
                .contains("not found"));
            assert!(clear_server_frame_log_in_map(&servers, "nope")
                .unwrap_err()
                .contains("not found"));
        }

        #[test]
        fn test_client_read_sees_seeded_values_and_frame_log_records_traffic() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            set_registers_in_map(
                &servers,
                &info.id,
                ModbusRegisterKind::Holding,
                10,
                &[0xDEAD, 0xBEEF],
            )
            .unwrap();

            let client = connect_client(&info.bind_address);
            let regs = client.read_holding_registers(1, 10, 2).unwrap();
            let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
            assert_eq!(raws, vec![0xDEAD, 0xBEEF]);

            drop(client);
            std::thread::sleep(Duration::from_millis(60));

            let log = server_frame_log_from_map(&servers, &info.id).unwrap();
            // At least one request (Rx) and one response (Tx).
            assert!(log.iter().any(|e| e.direction == FrameDirection::Rx));
            assert!(log.iter().any(|e| e.direction == FrameDirection::Tx));
            assert!(log.iter().any(|e| e.summary.contains("Request")));
            assert!(log.iter().any(|e| e.summary.contains("Response")));

            // Counters advanced.
            let status = server_status_from_map(&servers);
            assert!(status[0].request_count >= 1);
            assert!(status[0].connection_count >= 1);

            // Clearing empties the log.
            clear_server_frame_log_in_map(&servers, &info.id).unwrap();
            assert!(server_frame_log_from_map(&servers, &info.id)
                .unwrap()
                .is_empty());
        }

        #[test]
        fn test_client_write_visible_via_get_registers() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            let client = connect_client(&info.bind_address);
            client.write_single_register(1, 50, 0xCAFE).unwrap();

            let got = get_registers_in_map(&servers, &info.id, ModbusRegisterKind::Holding, 50, 1)
                .unwrap();
            assert_eq!(got, vec![0xCAFE]);
        }

        #[test]
        fn test_server_info_serializes_camel_case() {
            let servers = fresh_servers();
            let info = start_server_in_map(&servers, loopback_config(), None).unwrap();
            let json = serde_json::to_string(&info).unwrap();
            assert!(json.contains("\"bindAddress\""));
            assert!(json.contains("\"connectionCount\""));
            assert!(json.contains("\"requestCount\""));
            assert!(json.contains("\"running\":true"));
        }

        #[test]
        fn test_register_kind_deserializes_camel_case() {
            let k: ModbusRegisterKind = serde_json::from_str("\"holding\"").unwrap();
            assert_eq!(k, ModbusRegisterKind::Holding);
            let k: ModbusRegisterKind = serde_json::from_str("\"discrete\"").unwrap();
            assert_eq!(k, ModbusRegisterKind::Discrete);
        }
    }
}
