//! Python scripting bridge — Unix domain socket server.
//!
//! Listens on `/tmp/bothwire-{session-id}.sock`, accepts multiple concurrent
//! clients (one handler thread each, like `app_control_server.rs`), reads
//! newline-delimited JSON commands, and dispatches them. This implements
//! the same wire protocol as the Swift `ScriptServer.swift` so the existing
//! Python `bothwire` client works unchanged.
//!
//! Concurrency: `ScriptDeps` is entirely `Arc`-shared, so a per-client thread
//! needs no extra synchronization beyond the locks already guarding each field.
//! Serving clients concurrently means a long `wait_for` on one connection no
//! longer blocks a status probe (`session_info`, `health`) on another — the
//! property the MCP's per-session liveness pre-flight relies on (gh #171).

use crate::client_queue::{ClientWriter, EventQueue, Unwritten};
use crate::decoders::{DecodedMessage, DecoderEngine, Direction};
use crate::hex_store::{HexEntry, HexStore};
use crate::logger::{LogFormat, SessionLogger};
pub use crate::receive_buffer::ReceiveBuffer;
use crate::receive_buffer::{WaitFrom, Waited};
use crate::serial::{SerialConfig, SerialSession};
use crate::session::SessionWriter;

use crate::ipc::{self, LocalListener, LocalReader, LocalWriter};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// RX observer callback type.
pub type RxObserver = Box<dyn Fn(&[u8]) + Send + Sync>;

/// Multi-observer registry for RX bytes. Separate from `SerialSession` so the
/// single reader callback in `run_direct` can tap it without any multi-
/// observer plumbing in `SerialSession` itself (matches the minimum-invasive
/// design note in CLAUDE.md).
#[derive(Default)]
pub struct RxObservers {
    observers: Mutex<HashMap<Uuid, RxObserver>>,
}

impl RxObservers {
    pub fn new() -> Self {
        Self {
            observers: Mutex::new(HashMap::new()),
        }
    }

    /// Register an observer; returns the token used to remove it later.
    pub fn register(&self, cb: RxObserver) -> Uuid {
        let token = Uuid::new_v4();
        self.observers.lock().unwrap().insert(token, cb);
        token
    }

    pub fn remove(&self, token: &Uuid) {
        self.observers.lock().unwrap().remove(token);
    }

    /// Fan out raw RX bytes to all registered observers.
    pub fn dispatch(&self, data: &[u8]) {
        let guard = self.observers.lock().unwrap();
        if guard.is_empty() {
            return;
        }
        for cb in guard.values() {
            cb(data);
        }
    }

    /// Total observers currently registered (for tests).
    pub fn len(&self) -> usize {
        self.observers.lock().unwrap().len()
    }

    /// Whether any observers are registered (for tests).
    pub fn is_empty(&self) -> bool {
        self.observers.lock().unwrap().is_empty()
    }
}

/// How many trailing bytes of `bytes` are an incomplete — but so far valid —
/// UTF-8 sequence, to hold back until the next read completes it. Only the
/// last three bytes can be one (a sequence is at most four long), and std's own
/// validation decides, so a byte that can never start a valid sequence is not
/// held.
pub(crate) fn incomplete_utf8_tail(bytes: &[u8]) -> usize {
    let lo = bytes.len().saturating_sub(3);
    for i in (lo..bytes.len()).rev() {
        if bytes[i] & 0xC0 != 0x80 {
            return match std::str::from_utf8(&bytes[i..]) {
                Err(e) if e.valid_up_to() == 0 && e.error_len().is_none() => bytes.len() - i,
                _ => 0,
            };
        }
    }
    0
}

/// Decode one read's bytes for display, carrying a character split across
/// reads to the next call instead of decoding each half as U+FFFD.
///
/// `partial` is the caller's per-stream carry: the incomplete tail held back
/// from the last read is decoded together with `data`, and this read's own
/// incomplete tail (see [`incomplete_utf8_tail`]) is kept in its place.
/// Bytes that can't be UTF-8 still become U+FFFD.
pub(crate) fn decode_utf8_carrying(partial: &mut Vec<u8>, data: &[u8]) -> String {
    let mut bytes = std::mem::take(partial);
    bytes.extend_from_slice(data);
    let keep = incomplete_utf8_tail(&bytes);
    let (done, rest) = bytes.split_at(bytes.len() - keep);
    let text = String::from_utf8_lossy(done).into_owned();
    *partial = rest.to_vec();
    text
}

/// Shared references the ScriptServer needs for command dispatch.
/// How a session ends itself when a client asks it to (gh #220).
///
/// The owner supplies this: `bothwire direct` clears its run flag so the process
/// exits cleanly; the app closes the session in its registry. Returning an
/// error is a legitimate answer — a context with no way to shut down (tests,
/// embedders) should say so rather than pretend.
pub type ShutdownHook = dyn Fn() -> Result<(), String> + Send + Sync;

/// A `shutdown` hook for contexts that have no session lifecycle to end.
pub fn no_shutdown() -> Arc<ShutdownHook> {
    Arc::new(|| Err("This session does not support remote shutdown".to_string()))
}

pub struct ScriptDeps {
    pub session: Arc<Mutex<Option<SerialSession>>>,
    pub hex_store: Arc<Mutex<HexStore>>,
    pub decoder_engine: Arc<Mutex<DecoderEngine>>,
    pub receive_buffer: Arc<ReceiveBuffer>,
    pub logger: Arc<Mutex<SessionLogger>>,
    /// RX byte dispatcher — the reader callback in `run_direct` /
    /// session setup should call `rx_observers.dispatch(data)` alongside
    /// the hex/decoder/buffer/logger calls so streaming subscribers see
    /// raw RX bytes. Defaults to an empty dispatcher; subscribe handlers
    /// register into it.
    pub rx_observers: Arc<RxObservers>,
    /// The clients subscribed to `script-log`. Each gets the finished event
    /// of every `log` command.
    pub script_log_observers: Arc<RxObservers>,
    /// Called whenever the script sends a `log` or `breakpoint` command so
    /// the owner's UI can surface it. Default is a no-op (see `null_sink`)
    /// for tests that don't need events.
    pub event_sink: Arc<EventSink>,
    /// Gate the script blocks on when it hits a breakpoint. The owner's UI
    /// releases it via `BreakpointGate::release`.
    pub breakpoint_gate: Arc<BreakpointGate>,
    /// Gate consulted at every command-dispatch entry. The owner's UI flips
    /// it via `StepGate::pause`/`resume`/`step` to pause script execution.
    pub step_gate: Arc<StepGate>,
    /// The run_id of the currently-active script on this session, if any.
    /// Set by the GUI's `script_run` command before spawn; cleared on exit.
    /// Included in emitted events so the frontend can filter by run.
    pub current_run_id: Arc<Mutex<Option<String>>>,
    /// Ends this session on request (gh #220). Exposed as the `shutdown`
    /// command so a client can close a session *gracefully* — the only
    /// alternative was signalling the process by pid, which is a blunt
    /// instrument and impossible for a GUI-owned session.
    pub shutdown: Arc<ShutdownHook>,
    /// PID of the process hosting this session, reported in `session_info` as
    /// `pid` + `host: "direct"` so an external supervisor (the MCP) can adopt
    /// and stop a headless `bothwire direct` session it did not itself spawn
    /// (gh #172). `None` for GUI-hosted sessions — whose process must never be
    /// killed via `serial_close` — which report `host: "gui"` and no pid.
    pub host_pid: Option<u32>,
    /// Who is attached and what they've done (gh #221). Supersedes the bare
    /// count below for display purposes; `attached_clients` stays because the
    /// count is what `session_info` has always reported and what the driven
    /// indicator keys off.
    pub activity: Arc<crate::activity::ActivityLog>,
    /// How many socket clients are attached right now (gh #182).
    ///
    /// A script, the `bothwire` CLI, or an MCP tool call all show up here. The
    /// GUI surfaces it so a user can see their session is being driven from
    /// somewhere else — otherwise you can be typing into a port that something
    /// else is simultaneously writing to, with no indication. A count rather
    /// than a flag because the server is concurrent (gh #171): the indicator
    /// must stay lit until the *last* client detaches.
    pub attached_clients: Arc<AtomicUsize>,
}

/// Apply `delta` to the attached-client count and broadcast the new value as
/// `session-clients-changed` (gh #182).
///
/// Saturating on the way down so a stray extra decrement can't wrap to
/// `usize::MAX` and leave the indicator stuck on forever.
fn emit_client_count(deps: &ScriptDeps, session_id: &str, delta: i32) {
    let count = if delta >= 0 {
        deps.attached_clients
            .fetch_add(delta as usize, Ordering::SeqCst)
            + delta as usize
    } else {
        let dec = (-delta) as usize;
        let prev = deps.attached_clients.load(Ordering::SeqCst);
        let next = prev.saturating_sub(dec);
        deps.attached_clients.store(next, Ordering::SeqCst);
        next
    };
    (deps.event_sink)(
        "session-clients-changed",
        serde_json::json!({
            "sessionId": session_id,
            "clientCount": count,
        }),
    );
}

/// Callback invoked for script-initiated events (log messages, breakpoints).
/// The owner wires this to `AppHandle::emit` in the GUI, or to stderr in
/// `bothwire direct`.
pub type EventSink = dyn Fn(&str, serde_json::Value) + Send + Sync;

/// A no-op EventSink for contexts that don't forward events.
pub fn null_sink() -> Arc<EventSink> {
    Arc::new(|_, _| {})
}

/// Condvar-backed gate that a script thread blocks on when hit via
/// `BreakpointGate::block`. Released by the owner's UI via
/// `BreakpointGate::release`.
pub struct BreakpointGate {
    state: Mutex<BreakpointState>,
    cv: Condvar,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BreakpointState {
    /// Script is running normally.
    Running,
    /// Script has hit a breakpoint and is waiting to be released.
    Blocked,
    /// Script has been aborted — release immediately, let the script exit.
    Aborted,
}

impl BreakpointGate {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BreakpointState::Running),
            cv: Condvar::new(),
        }
    }

    /// Block the current thread until `release` or `abort` is called.
    /// Returns `true` if the caller should continue, `false` if the run
    /// should abort. If the gate is already in the Aborted state, returns
    /// false immediately without blocking — this means once `abort()` has
    /// been called, every subsequent breakpoint on this run exits fast.
    pub fn block(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        if *s == BreakpointState::Aborted {
            return false;
        }
        *s = BreakpointState::Blocked;
        while *s == BreakpointState::Blocked {
            s = self.cv.wait(s).unwrap();
        }
        let aborted = *s == BreakpointState::Aborted;
        if !aborted {
            *s = BreakpointState::Running;
        }
        !aborted
    }

    /// Release a currently-blocked breakpoint. No-op if not blocked.
    pub fn release(&self) {
        let mut s = self.state.lock().unwrap();
        if *s == BreakpointState::Blocked {
            *s = BreakpointState::Running;
            self.cv.notify_all();
        }
    }

    /// Signal that the run is aborting — any current block returns false,
    /// and subsequent blocks return false immediately.
    pub fn abort(&self) {
        let mut s = self.state.lock().unwrap();
        *s = BreakpointState::Aborted;
        self.cv.notify_all();
    }

    /// Reset the gate to the Running state, typically called between runs so
    /// a prior Aborted state doesn't linger.
    pub fn reset(&self) {
        let mut s = self.state.lock().unwrap();
        *s = BreakpointState::Running;
    }

    pub fn is_blocked(&self) -> bool {
        *self.state.lock().unwrap() == BreakpointState::Blocked
    }
}

impl Default for BreakpointGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Gate that lets the UI pause/resume/step script execution at command
/// boundaries. Unlike `BreakpointGate` (which is called from inside a
/// single `breakpoint` command), `StepGate::wait_if_paused` is called at
/// the top of every command dispatch, so any `pause()` causes the next
/// command to block until `resume()` or `step()`.
pub struct StepGate {
    state: Mutex<StepState>,
    cv: Condvar,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum StepState {
    /// Script is running normally — `wait_if_paused` passes through.
    Running,
    /// Script is paused — `wait_if_paused` blocks until released.
    Paused,
    /// One command will be released, then the gate re-enters Paused.
    Stepping,
    /// Run is aborting — `wait_if_paused` returns WaitResult::Aborted.
    Aborted,
}

/// Result of `StepGate::wait_if_paused`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaitResult {
    /// Continue dispatching the command.
    Continue,
    /// Abort the run — caller should return an aborted response.
    Aborted,
}

impl StepGate {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(StepState::Running),
            cv: Condvar::new(),
        }
    }

    /// Called at the start of every gated command. Blocks while paused,
    /// returns `Continue` once released, or `Aborted` if the run is
    /// shutting down.
    pub fn wait_if_paused(&self) -> WaitResult {
        let mut s = self.state.lock().unwrap();
        if *s == StepState::Aborted {
            return WaitResult::Aborted;
        }
        while *s == StepState::Paused {
            s = self.cv.wait(s).unwrap();
        }
        if *s == StepState::Aborted {
            return WaitResult::Aborted;
        }
        if *s == StepState::Stepping {
            // Step released exactly one command; re-enter Paused so the
            // next command blocks again.
            *s = StepState::Paused;
        }
        WaitResult::Continue
    }

    /// Request a pause. No effect if already paused or aborted.
    pub fn pause(&self) {
        let mut s = self.state.lock().unwrap();
        if *s == StepState::Running {
            *s = StepState::Paused;
        }
    }

    /// Resume normal execution. No-op unless currently paused.
    pub fn resume(&self) {
        let mut s = self.state.lock().unwrap();
        if matches!(*s, StepState::Paused | StepState::Stepping) {
            *s = StepState::Running;
            self.cv.notify_all();
        }
    }

    /// Release one queued command, then re-pause. No-op unless paused.
    pub fn step(&self) {
        let mut s = self.state.lock().unwrap();
        if *s == StepState::Paused {
            *s = StepState::Stepping;
            self.cv.notify_all();
        }
    }

    /// Signal that the run is aborting — any current wait returns Aborted,
    /// and subsequent waits return Aborted immediately.
    pub fn abort(&self) {
        let mut s = self.state.lock().unwrap();
        *s = StepState::Aborted;
        self.cv.notify_all();
    }

    /// Reset to Running between runs so a prior Paused/Aborted state
    /// doesn't linger.
    pub fn reset(&self) {
        let mut s = self.state.lock().unwrap();
        *s = StepState::Running;
    }

    pub fn is_paused(&self) -> bool {
        matches!(
            *self.state.lock().unwrap(),
            StepState::Paused | StepState::Stepping
        )
    }
}

impl Default for StepGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-session Unix domain socket server for the Python scripting bridge.
pub struct ScriptServer {
    socket_path: String,
    /// Session this server belongs to — included in emitted events so the GUI
    /// can attribute them to the right row (gh #182).
    session_id: String,
    listener_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    clients: Clients,
}

/// The connections of a server, and whether they have yet to read something.
type Clients = Arc<Mutex<Vec<(Weak<LocalWriter>, Unwritten)>>>;

impl ScriptServer {
    /// Create a new ScriptServer (does NOT start listening yet).
    pub fn new(session_id: &str) -> Self {
        Self {
            socket_path: ipc::session_socket_path(session_id),
            session_id: session_id.to_string(),
            listener_handle: None,
            running: Arc::new(AtomicBool::new(false)),
            clients: Clients::default(),
        }
    }

    /// Create with a custom socket path (for testing).
    #[cfg(test)]
    pub fn with_path(path: &str) -> Self {
        Self {
            socket_path: path.to_string(),
            session_id: String::new(),
            listener_handle: None,
            running: Arc::new(AtomicBool::new(false)),
            clients: Clients::default(),
        }
    }

    /// The path of the Unix domain socket.
    pub fn socket_path(&self) -> &str {
        &self.socket_path
    }

    /// Whether the server is currently running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Start listening for connections. Spawns a background thread.
    pub fn start(&mut self, deps: Arc<ScriptDeps>) {
        if self.running.load(Ordering::Relaxed) {
            return;
        }

        // Clean up stale socket
        let _ = std::fs::remove_file(&self.socket_path);

        let listener = match LocalListener::bind(&self.socket_path) {
            Ok(l) => l,
            Err(e) => {
                log::error!("ScriptServer: failed to bind {}: {}", self.socket_path, e);
                return;
            }
        };

        // Set non-blocking so we can check the `running` flag periodically
        listener
            .set_nonblocking(true)
            .expect("set_nonblocking failed");

        self.running.store(true, Ordering::Relaxed);
        let running = self.running.clone();
        let socket_path = self.socket_path.clone();
        let session_id = self.session_id.clone();
        let clients = self.clients.clone();

        let handle = std::thread::spawn(move || {
            log::info!("ScriptServer: listening on {}", socket_path);

            while running.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok(stream) => {
                        log::info!("ScriptServer: client connected");
                        // Set blocking mode for the client stream
                        stream.set_nonblocking(false).ok();
                        // Set a read timeout so the handler periodically checks
                        // if it should stop
                        stream
                            .set_read_timeout(Some(Duration::from_millis(500)))
                            .ok();
                        // Split into reader / writer halves (try_clone on Unix,
                        // named-pipe split on Windows).
                        let (reader, writer) = match stream.into_split() {
                            Ok((reader, writer)) => (reader, Arc::new(writer)),
                            Err(e) => {
                                log::error!("ScriptServer: split error: {}", e);
                                continue;
                            }
                        };
                        let client = Arc::downgrade(&writer);
                        let out = ClientWriter::start(writer);
                        {
                            let mut clients = clients.lock().unwrap();
                            clients.retain(|(client, _)| client.strong_count() > 0);
                            clients.push((client, out.unwritten()));
                        }

                        // Spawn a per-client handler thread so multiple clients
                        // are served concurrently — a long `wait_for` on one
                        // connection must not block a status probe on another
                        // (gh #171). `ScriptDeps` is Arc-shared, so cloning the
                        // handle is all that's needed.
                        let client_deps = deps.clone();
                        let client_running = running.clone();
                        let client_session = session_id.clone();
                        std::thread::spawn(move || {
                            // Attach/detach is announced from inside the
                            // handler (gh #182), on the first command that
                            // isn't a `ping` — a discovery probe must not
                            // light the GUI's "driven by an outside client"
                            // indicator every poll (gh #186). A guard does the
                            // decrement, so every exit path — clean
                            // disconnect, read error, early return — is
                            // covered.
                            handle_client(
                                reader,
                                out,
                                &client_deps,
                                &client_running,
                                &client_session,
                            );
                            log::info!("ScriptServer: client disconnected");
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        // No pending connection — sleep and retry
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => {
                        log::error!("ScriptServer: accept error: {}", e);
                        break;
                    }
                }
            }

            // Clean up socket file
            let _ = std::fs::remove_file(&socket_path);
            log::info!("ScriptServer: stopped");
            std::thread::spawn(move || let_go_of(&clients, &running));
        });

        self.listener_handle = Some(handle);
    }

    /// Stop the server and clean up.
    pub fn stop(&mut self) {
        if !self.running.load(Ordering::Relaxed) {
            return;
        }
        self.running.store(false, Ordering::Relaxed);

        if let Some(handle) = self.listener_handle.take() {
            let _ = handle.join();
        }

        // Ensure socket file is removed
        let _ = std::fs::remove_file(&self.socket_path);
    }

    /// Stop the server, and wait until the clients have what is left for them, for
    /// at most [`CLOSE_GRACE`]. For a process that ends with its session: what
    /// still waits then would be lost.
    pub fn finish(&mut self) {
        self.stop();
        let end = Instant::now() + CLOSE_GRACE;
        let unwritten = || self.clients.lock().unwrap().iter().any(|(_, u)| u.any());
        while Instant::now() < end && unwritten() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ScriptServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How long a client has to read what is left for it when the session closes. The
/// answer to the one that asked for that comes only after the port is closed.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// Ends the connections of a session that has closed. Most end by themselves. The
/// others belong to clients that do not read (gh #456) and, on Windows, to those
/// that do not write, because a read has no timeout there.
fn let_go_of(clients: &Clients, running: &AtomicBool) {
    let mut end = Instant::now() + CLOSE_GRACE;
    let connected = |(c, _): &(Weak<LocalWriter>, _)| c.strong_count() > 0;
    while Instant::now() < end && clients.lock().unwrap().iter().any(connected) {
        // Set only when the listener failed: the session itself goes on.
        if running.load(Ordering::Relaxed) {
            end = Instant::now() + CLOSE_GRACE;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for client in clients
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(c, _)| c.upgrade())
    {
        let _ = client.shutdown();
    }
}

/// Per-client state: tokens of registered observers so they can be torn
/// down on disconnect or when `unsubscribe` is received.
#[derive(Default)]
struct ClientSubscriptions {
    hex_token: Option<Uuid>,
    decoder_token: Option<Uuid>,
    rx_token: Option<Uuid>,
    script_log_token: Option<Uuid>,
}

/// Handle a single connected client — read lines, dispatch commands, write responses.
/// Holds this client's contribution to `attached_clients`.
///
/// Counting is *lazy*: a connection that only ever sends `ping` is a liveness
/// probe, not a driver, and must not show up as one (gh #186). The first real
/// command marks the client attached; `Drop` releases it however the loop ends.
struct AttachedClientGuard<'a> {
    deps: &'a Arc<ScriptDeps>,
    session_id: &'a str,
    counted: bool,
    /// This connection's id in the roster, once counted (gh #221).
    client_id: u64,
}

impl AttachedClientGuard<'_> {
    fn mark_attached(&mut self) {
        if !self.counted {
            self.client_id = self.deps.activity.attach(crate::activity::now_ms());
            emit_client_count(self.deps, self.session_id, 1);
            self.counted = true;
        }
    }
}

impl Drop for AttachedClientGuard<'_> {
    fn drop(&mut self) {
        if self.counted {
            self.deps
                .activity
                .detach(self.client_id, crate::activity::now_ms());
            emit_client_count(self.deps, self.session_id, -1);
        }
    }
}

fn handle_client(
    reader: LocalReader,
    out: ClientWriter,
    deps: &Arc<ScriptDeps>,
    running: &Arc<AtomicBool>,
    session_id: &str,
) {
    let mut attached = AttachedClientGuard {
        deps,
        session_id,
        counted: false,
        client_id: 0,
    };
    let reader = BufReader::new(reader);
    let subs: Arc<Mutex<ClientSubscriptions>> =
        Arc::new(Mutex::new(ClientSubscriptions::default()));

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
            Err(_) => break, // Client disconnected or error
        };

        if line.is_empty() {
            continue;
        }

        // Parse once for dispatch so subscribe/unsubscribe can access out/subs.
        let parsed: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                if out.answer(error_response("Invalid JSON command")).is_err() {
                    break;
                }
                continue;
            }
        };
        let cmd = match parsed.get("cmd").and_then(|v| v.as_str()) {
            Some(c) => c.to_string(),
            None => {
                if out.answer(error_response("Missing 'cmd' field")).is_err() {
                    break;
                }
                continue;
            }
        };

        // Anything but a probe means a real client is driving this session.
        if !is_probe_command(&cmd) {
            attached.mark_attached();
        }

        let response = match cmd.as_str() {
            "ping" => handle_ping(deps),
            "client_hello" => handle_client_hello(&parsed, deps, attached.client_id, session_id),
            "activity_log" => handle_activity_log(&parsed, deps),
            "subscribe" => handle_subscribe(&parsed, deps, &out.events(), &subs),
            "unsubscribe" => {
                teardown_subscriptions(&subs, deps);
                ok_response()
            }
            _ => dispatch_command(&line, deps),
        };

        // Record what changed, attributed to this connection (gh #221). Reads
        // are excluded by `describe_command` — a discovery sweep every 5 s
        // would otherwise bury the writes that matter.
        if let Some(detail) = crate::activity::describe_command(&cmd, &parsed) {
            let ok = serde_json::from_str::<serde_json::Value>(&response)
                .ok()
                .and_then(|v| v.get("ok").and_then(|o| o.as_bool()))
                .unwrap_or(false);
            let detail = if ok {
                detail
            } else {
                // On failure the reason is more useful than the request size.
                serde_json::from_str::<serde_json::Value>(&response)
                    .ok()
                    .and_then(|v| {
                        v.get("error")
                            .and_then(|e| e.as_str())
                            .map(|e| e.to_string())
                    })
                    .or(detail)
            };
            deps.activity.record_command(
                attached.client_id,
                crate::activity::now_ms(),
                &cmd,
                detail,
                ok,
            );
            emit_activity(deps, session_id);
        }

        if out.answer(response).is_err() {
            break;
        }
        // The Python client of v0.1.0 ignores the error, and would go on to what
        // the breakpoint was to guard (gh #433).
        if cmd == "breakpoint" && deps.host_pid.is_some() {
            break;
        }
    }

    // Client disconnected — tear down any subscriptions.
    teardown_subscriptions(&subs, deps);
}

/// Commands a connection can issue without becoming a *client*.
///
/// These are the pure observations: liveness (`ping`) and reading the activity
/// log itself. Discovery polls them on an interval, and if that counted, the
/// GUI's "driven by an outside client" indicator (gh #182) would be lit
/// permanently and mean nothing (gh #186, gh #221).
fn is_probe_command(cmd: &str) -> bool {
    matches!(cmd, "ping" | "activity_log")
}

/// Commands that bypass the pause gate: read-only introspection plus `log`.
/// These never mutate the device or block on serial I/O, so answering them
/// while a run is paused (or while another client holds a long `wait_for`) is
/// safe and lets an external liveness probe distinguish "paused/busy but alive"
/// from "wedged" (gh #171).
fn is_pause_exempt(cmd: &str) -> bool {
    matches!(
        cmd,
        "log"
            | "ping"
            | "client_hello"
            | "activity_log"
            | "session_info"
            | "modem_status"
            | "read"
            | "hex_dump"
            | "decoder_list"
            | "config_get"
    )
}

/// Parse a JSON command line and dispatch to the appropriate handler.
fn dispatch_command(json_str: &str, deps: &ScriptDeps) -> String {
    let parsed: serde_json::Value = match serde_json::from_str(json_str) {
        Ok(v) => v,
        Err(_) => return error_response("Invalid JSON command"),
    };

    let cmd = match parsed.get("cmd").and_then(|v| v.as_str()) {
        Some(c) => c,
        None => return error_response("Missing 'cmd' field"),
    };

    // Pause gate: mutating / blocking commands block here if the UI has paused
    // the run. Read-only introspection commands (`is_pause_exempt`) bypass it so
    // a paused *or* busy session still answers a liveness probe — the property
    // the MCP's per-session pre-flight relies on to tell "paused/busy but alive"
    // apart from "wedged" (gh #171). `log` bypasses so progress/info lines still
    // reach the panel while paused.
    if !is_pause_exempt(cmd) && deps.step_gate.wait_if_paused() == WaitResult::Aborted {
        return serde_json::json!({
            "ok": false,
            "error": "Script aborted",
            "aborted": true,
        })
        .to_string();
    }

    match cmd {
        "send" => handle_send(&parsed, deps),
        "send_hex" => handle_send_hex(&parsed, deps),
        "send_break" => handle_send_break(deps),
        "wait_for" => handle_wait_for(&parsed, deps),
        "wait_for_regex" => handle_wait_for_regex(&parsed, deps),
        "get_buffer" => handle_get_buffer(&parsed, deps),
        "read" => handle_read(&parsed, deps),
        "session_info" => handle_session_info(deps),
        "shutdown" => handle_shutdown(deps),
        "modem_status" => handle_modem_status(deps),
        "set_dtr" => handle_set_dtr(&parsed, deps),
        "set_rts" => handle_set_rts(&parsed, deps),
        "hex_dump" => handle_hex_dump(&parsed, deps),
        "hex_clear" => handle_hex_clear(deps),
        "decoder_list" => handle_decoder_list(deps),
        "decoder_enable" => handle_decoder_enable(&parsed, deps),
        "decoder_disable" => handle_decoder_disable(&parsed, deps),
        "decoder_messages" => handle_decoder_messages(&parsed, deps),
        "config_get" => handle_config_get(deps),
        "config_update" => handle_config_update(&parsed, deps),
        "sleep" => handle_sleep(&parsed),
        "log" => handle_log(&parsed, deps),
        "breakpoint" => handle_breakpoint(&parsed, deps),
        "log_start" => handle_log_start(&parsed, deps),
        "log_stop" => handle_log_stop(&parsed, deps),
        _ => error_response(&format!("Unknown command: {}", cmd)),
    }
}

// ── Subscribe / Unsubscribe ───────────────────────────────────────────

/// Format "now" as an ISO-8601 string with millisecond precision (UTC).
/// Matches Swift's `ISO8601DateFormatter` with `.withFractionalSeconds`.
fn iso8601_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let ms = now.subsec_millis();
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).unwrap_or_default();
    format!("{}.{:03}Z", dt.format("%Y-%m-%dT%H:%M:%S"), ms)
}

/// Format a millisecond-precision epoch timestamp as ISO-8601.
fn iso8601_from_millis(ms_since_epoch: u64) -> String {
    let secs = (ms_since_epoch / 1000) as i64;
    let ms = (ms_since_epoch % 1000) as u32;
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).unwrap_or_default();
    format!("{}.{:03}Z", dt.format("%Y-%m-%dT%H:%M:%S"), ms)
}

fn push_hex_event(events: &EventQueue, entry: &HexEntry) {
    let event = serde_json::json!({
        "event": "hex",
        "data": {
            "offset": entry.offset,
            "hex": entry.hex_string(),
            "ascii": entry.ascii_string(),
            "direction": entry.direction,
            "timestamp": iso8601_now(),
        }
    });
    events.push(event.to_string());
}

fn push_decoder_event(events: &EventQueue, msg: &DecodedMessage) {
    let fields: Vec<serde_json::Value> = msg
        .fields
        .iter()
        .map(|f| serde_json::json!({"name": f.name, "value": f.value}))
        .collect();
    let direction = match msg.direction {
        Direction::Tx => "tx",
        Direction::Rx => "rx",
    };
    let event = serde_json::json!({
        "event": "decoder",
        "data": {
            "timestamp": iso8601_from_millis(msg.timestamp),
            "direction": direction,
            "decoder": msg.decoder_name,
            "summary": msg.summary,
            "fields": fields,
        }
    });
    events.push(event.to_string());
}

fn push_rx_event(events: &EventQueue, data: &[u8]) {
    let hex_str: String = data.iter().map(|b| format!("{:02X}", b)).collect();
    let text = String::from_utf8_lossy(data).to_string();
    let event = serde_json::json!({
        "event": "rx",
        "data": {
            "bytes": hex_str,
            "text": text,
            "length": data.len(),
            "timestamp": iso8601_now(),
        }
    });
    events.push(event.to_string());
}

fn handle_subscribe(
    parsed: &serde_json::Value,
    deps: &Arc<ScriptDeps>,
    events: &EventQueue,
    subs: &Arc<Mutex<ClientSubscriptions>>,
) -> String {
    let channels_val = match parsed.get("channels") {
        Some(v) => v,
        None => return error_response("Missing or empty 'channels' array"),
    };
    let channels = match channels_val.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return error_response("Missing or empty 'channels' array"),
    };

    let valid: std::collections::HashSet<&str> = ["hex", "decoder", "rx", "script-log"]
        .iter()
        .copied()
        .collect();
    let mut requested: Vec<String> = Vec::new();
    for v in channels {
        match v.as_str() {
            Some(s) if valid.contains(s) => {
                if !requested.iter().any(|r| r == s) {
                    requested.push(s.to_string());
                }
            }
            Some(s) => {
                return error_response(&format!(
                    "Invalid channels: {}. Valid: hex, decoder, rx, script-log",
                    s
                ));
            }
            None => return error_response("'channels' must be an array of strings"),
        }
    }

    // Tear down any previous subscription first.
    teardown_subscriptions(subs, deps);

    // Register new observers.
    if requested.iter().any(|s| s == "hex") {
        let events = events.clone();
        let cb: crate::hex_store::LinesFlushedObserver = Box::new(move |entries: &[HexEntry]| {
            for e in entries {
                push_hex_event(&events, e);
            }
        });
        let token = Uuid::new_v4();
        if let Ok(mut hs) = deps.hex_store.lock() {
            hs.lines_flushed_observers.insert(token, cb);
        }
        subs.lock().unwrap().hex_token = Some(token);
    }

    if requested.iter().any(|s| s == "decoder") {
        let events = events.clone();
        let cb: crate::decoders::MessagesDecodedObserver =
            Box::new(move |messages: &[DecodedMessage]| {
                for m in messages {
                    push_decoder_event(&events, m);
                }
            });
        let token = Uuid::new_v4();
        if let Ok(mut eng) = deps.decoder_engine.lock() {
            eng.messages_decoded_observers.insert(token, cb);
        }
        subs.lock().unwrap().decoder_token = Some(token);
    }

    if requested.iter().any(|s| s == "rx") {
        let events = events.clone();
        let token = deps.rx_observers.register(Box::new(move |data: &[u8]| {
            push_rx_event(&events, data);
        }));
        subs.lock().unwrap().rx_token = Some(token);
    }

    if requested.iter().any(|s| s == "script-log") {
        let events = events.clone();
        let token = deps
            .script_log_observers
            .register(Box::new(move |event: &[u8]| {
                events.push(String::from_utf8_lossy(event).into_owned());
            }));
        subs.lock().unwrap().script_log_token = Some(token);
    }

    let mut sorted = requested.clone();
    sorted.sort();
    serde_json::json!({"ok": true, "subscribed": sorted}).to_string()
}

fn teardown_subscriptions(subs: &Arc<Mutex<ClientSubscriptions>>, deps: &ScriptDeps) {
    let (hex_t, dec_t, rx_t, log_t) = {
        let mut s = subs.lock().unwrap();
        (
            s.hex_token.take(),
            s.decoder_token.take(),
            s.rx_token.take(),
            s.script_log_token.take(),
        )
    };
    if let Some(t) = hex_t {
        if let Ok(mut hs) = deps.hex_store.lock() {
            hs.lines_flushed_observers.remove(&t);
        }
    }
    if let Some(t) = dec_t {
        if let Ok(mut eng) = deps.decoder_engine.lock() {
            eng.messages_decoded_observers.remove(&t);
        }
    }
    if let Some(t) = rx_t {
        deps.rx_observers.remove(&t);
    }
    if let Some(t) = log_t {
        deps.script_log_observers.remove(&t);
    }
}

// ── Command Handlers ──────────────────────────────────────────────────

fn handle_send(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let data = match parsed.get("data").and_then(|v| v.as_str()) {
        Some(d) => d,
        None => return error_response("Missing or invalid 'data' field"),
    };
    write_and_record(data.as_bytes(), false, deps)
}

/// Write `bytes` to the session's port, and record in the hex store and decode exactly
/// the bytes that went out.
///
/// The session lock is held only long enough to take a writer: a write can
/// wait seconds for flow control (gh #330), and everything else that needs the
/// session (status polls, modem lines, the GUI) must not wait with it. On a
/// failure part-way, the bytes the driver did take are still recorded, since
/// they did go out, and the error says how many.
///
/// `typed` is for bytes that come from a terminal, which also answers the device
/// by itself.
fn write_and_record(bytes: &[u8], typed: bool, deps: &ScriptDeps) -> String {
    let writer = match deps.session.lock().unwrap().as_ref() {
        Some(s) => SessionWriter::Serial(s.writer()),
        None => return error_response("No serial connection"),
    };
    // What is buffered now can't be the reply to this send (gh #328). `cursor`
    // is where that reply starts, for `read` and `wait_for`.
    let cursor = if typed {
        deps.receive_buffer.note_typed(bytes)
    } else {
        deps.receive_buffer.note_send()
    };
    match writer.write_and_record_tx(&deps.hex_store, &deps.decoder_engine, bytes) {
        Ok(()) => serde_json::json!({"ok": true, "cursor": cursor}).to_string(),
        Err(e) => error_response(&e),
    }
}

/// Parse `send_hex`'s whitespace-separated bytes: each token is one or two
/// hex digits, optionally `0x`-prefixed (as the GUI's hex send and macros
/// accept). The first token that isn't is an error naming it and its
/// position, so a typo can't go out as a different, shorter frame (gh #333).
fn parse_hex_bytes(hex: &str) -> Result<Vec<u8>, String> {
    hex.split_whitespace()
        .enumerate()
        .map(|(i, token)| {
            let digits = token
                .strip_prefix("0x")
                .or_else(|| token.strip_prefix("0X"))
                .unwrap_or(token);
            let is_byte =
                (1..=2).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_hexdigit());
            if is_byte {
                Ok(u8::from_str_radix(digits, 16).expect("checked hex digits"))
            } else {
                let shown: String = token.chars().take(32).collect();
                let more = if shown.len() < token.len() { "…" } else { "" };
                Err(format!(
                    "Invalid hex token {:?} at position {}: each token must be one byte \
                     as one or two hex digits (e.g. 41 or 0x41); nothing was sent",
                    format!("{shown}{more}"),
                    i + 1
                ))
            }
        })
        .collect()
}

fn handle_send_hex(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let hex_str = match parsed.get("data").and_then(|v| v.as_str()) {
        Some(d) => d,
        None => return error_response("Missing 'data' field"),
    };

    let bytes = match parse_hex_bytes(hex_str) {
        Ok(b) => b,
        Err(e) => return error_response(&e),
    };

    if bytes.is_empty() {
        return error_response("Invalid hex data");
    }

    let typed = parsed["typed"] == true;
    write_and_record(&bytes, typed, deps)
}

fn handle_send_break(deps: &ScriptDeps) -> String {
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };
    match session.send_break() {
        Ok(()) => ok_response(),
        Err(e) => error_response(&e),
    }
}

/// Longest a single command may wait. Only a bound that keeps the deadline
/// arithmetic from overflowing; callers set their own.
const MAX_WAIT_SECS: f64 = 86_400.0 * 365.0;

/// A `wait_for`/`wait_for_regex` command's options.
struct WaitRequest<'a> {
    pattern: &'a str,
    timeout: Duration,
    /// Where a match may start. By default anywhere in the buffer, as always;
    /// the Python client relies on that. `new_only` limits it to data past the
    /// session's last send and last match, so a stale prompt can't end the
    /// wait (gh #328), and with `not_before` also to data from that position on,
    /// for a caller that has read up to there (gh #414); `since_send` to data
    /// past the last send (gh #408);
    /// `cursor` to data from that position on.
    from: WaitFrom,
    /// `"buffer": false` leaves the buffer snapshot out of the answer, for a
    /// caller that reads what it wants with `read` (gh #363).
    snapshot: bool,
}

fn wait_request<'a>(
    parsed: &'a serde_json::Value,
    buffer: &ReceiveBuffer,
) -> Result<WaitRequest<'a>, String> {
    let pattern = parsed
        .get("pattern")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'pattern' field")?;
    let timeout = parsed
        .get("timeout")
        .and_then(|v| v.as_f64())
        .unwrap_or(10.0);
    // `from_secs_f64` panics on a negative value, which took the client's
    // connection down with it.
    let timeout = Duration::try_from_secs_f64(timeout.min(MAX_WAIT_SECS))
        .map_err(|_| format!("Invalid timeout: {timeout}"))?;
    let flag = |name: &str| parsed.get(name).and_then(|v| v.as_bool());
    let from = match optional_u64(parsed, "cursor")? {
        Some(cursor) => WaitFrom::At(cursor),
        None if flag("new_only").unwrap_or(false) => WaitFrom::Unconsumed {
            not_before: optional_u64(parsed, "not_before")?.unwrap_or(0),
        },
        // Settled now: what arrives during the wait counts, even if someone
        // else sends meanwhile.
        None if flag("since_send").unwrap_or(false) => WaitFrom::At(buffer.last_send()),
        None => WaitFrom::Start,
    };
    Ok(WaitRequest {
        pattern,
        timeout,
        from,
        snapshot: flag("buffer").unwrap_or(true),
    })
}

/// An optional non-negative integer field; present with another type is an
/// error, so a mistyped cursor can't silently read as "from the start".
fn optional_u64(parsed: &serde_json::Value, name: &str) -> Result<Option<u64>, String> {
    match parsed.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("'{name}' must be a non-negative integer")),
    }
}

/// The answer to a wait. `cursor` is where the match was allowed to start:
/// pass it to `read` for the data the wait covered.
fn wait_response(waited: Waited) -> String {
    let mut resp = match waited.matched {
        Some(matched) => serde_json::json!({"ok": true, "match": matched}),
        None => serde_json::json!({"ok": false, "error": "timeout"}),
    };
    resp["cursor"] = waited.from.into();
    if let Some(text) = waited.text {
        resp["buffer"] = text.into();
    }
    resp.to_string()
}

fn handle_wait_for(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    match wait_request(parsed, &deps.receive_buffer) {
        Ok(w) => wait_response(
            deps.receive_buffer
                .wait_literal(w.pattern, w.from, w.timeout, w.snapshot),
        ),
        Err(e) => error_response(&e),
    }
}

fn handle_wait_for_regex(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let waited = wait_request(parsed, &deps.receive_buffer).and_then(|w| {
        deps.receive_buffer
            .wait_regex(w.pattern, w.from, w.timeout, w.snapshot)
    });
    match waited {
        Ok(waited) => wait_response(waited),
        Err(e) => error_response(&e),
    }
}

fn handle_get_buffer(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let clear = parsed
        .get("clear")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let (contents, lost) = deps.receive_buffer.get_with_lost(clear);
    serde_json::json!({"ok": true, "buffer": contents, "bytes_lost": lost}).to_string()
}

/// Bytes `read` returns when the caller doesn't say, and at most.
pub const READ_DEFAULT_BYTES: usize = 4 * 1024;
pub const READ_MAX_BYTES: usize = 16 * 1024;

/// `read` — a bounded piece of the received bytes, exactly as they arrived
/// (gh #363).
///
/// JSON: `{"cmd":"read","cursor":<u64>,"max_bytes":<n>,"text":<bool>}`, all
/// optional. `cursor` is an absolute position from an earlier answer; without
/// it the read starts at the oldest byte held. The answer's `next_cursor`
/// continues where this one stopped, and `end_cursor` skips to live data. More
/// is waiting while the two differ. `bytes_lost` counts bytes the ring no
/// longer held. `text` keeps a cut from splitting a UTF-8 character.
/// `max_bytes: 0` just asks where the end is.
fn handle_read(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let read = || -> Result<_, String> {
        let cursor = optional_u64(parsed, "cursor")?;
        let max = optional_u64(parsed, "max_bytes")?.map_or(READ_DEFAULT_BYTES, |m| {
            m.min(READ_MAX_BYTES as u64) as usize
        });
        let text = parsed
            .get("text")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        deps.receive_buffer.read(cursor, max, text)
    };
    match read() {
        Ok(chunk) => {
            use std::fmt::Write as _;
            let mut hex = String::with_capacity(chunk.bytes.len() * 2);
            for b in &chunk.bytes {
                let _ = write!(hex, "{b:02X}");
            }
            serde_json::json!({
                "ok": true,
                "data_hex": hex,
                "cursor": chunk.start,
                "next_cursor": chunk.next(),
                "end_cursor": chunk.end,
                "bytes_lost": chunk.lost,
            })
            .to_string()
        }
        Err(e) => error_response(&e),
    }
}

fn handle_session_info(deps: &ScriptDeps) -> String {
    // `clients` counts *other* attached clients: a `session_info` caller is
    // itself counted as a driver, so a lone one would otherwise read 1 (gh #182).
    session_snapshot(deps, 1)
}

/// `client_hello` — let a connection say who it is (gh #221).
///
/// Optional by design: the CLI, the MCP and the Python client send it, but a
/// third-party script that predates the protocol keeps working and simply shows
/// up as `client <n>`. Rejecting anonymous clients would break them for nothing.
fn handle_client_hello(
    parsed: &serde_json::Value,
    deps: &ScriptDeps,
    client_id: u64,
    session_id: &str,
) -> String {
    let str_field = |key: &str| {
        parsed
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };
    let info = deps.activity.introduce(
        client_id,
        str_field("name"),
        str_field("kind"),
        parsed.get("pid").and_then(|v| v.as_u64()).map(|p| p as u32),
        crate::activity::now_ms(),
    );
    match info {
        Some(info) => {
            // The roster changed, so anyone rendering "who is attached" needs
            // to hear about it — the count didn't move, only the names.
            emit_client_count(deps, session_id, 0);
            emit_activity(deps, session_id);
            serde_json::json!({"ok": true, "client": info}).to_string()
        }
        // Only a `ping`-only connection is unregistered, and a prober has no
        // business introducing itself.
        None => error_response("This connection is not registered as a client"),
    }
}

/// `activity_log` — recent attach/detach and write commands for this session.
fn handle_activity_log(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let limit = parsed
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(100)
        .min(crate::activity::ACTIVITY_CAPACITY as u64) as usize;
    serde_json::json!({
        "ok": true,
        "entries": deps.activity.entries(limit),
        "clients": deps.activity.clients(),
    })
    .to_string()
}

/// Tell the owner's UI that this session's activity log moved.
pub(crate) fn emit_activity(deps: &ScriptDeps, session_id: &str) {
    (deps.event_sink)(
        "session-activity",
        serde_json::json!({
            "sessionId": session_id,
            "entries": deps.activity.entries(20),
            "clients": deps.activity.clients(),
        }),
    );
}

/// `ping` — the same snapshot as `session_info`, from a connection that does
/// **not** count as a driving client (gh #186).
///
/// Session discovery polls every live socket; doing that with `session_info`
/// made every session read as "driven by an outside client" forever, which is
/// exactly the signal gh #182 added. So discovery uses `ping`, whose caller is
/// not in `attached_clients` and therefore isn't subtracted from the count
/// either.
fn handle_ping(deps: &ScriptDeps) -> String {
    session_snapshot(deps, 0)
}

/// Shared body of `session_info` / `ping`.
///
/// `self_clients` is how many of `attached_clients` the caller accounts for —
/// 1 for a counted client asking about itself, 0 for a probe.
fn session_snapshot(deps: &ScriptDeps, self_clients: usize) -> String {
    // `host` / `pid` let an external supervisor (the MCP) adopt a headless
    // `bothwire direct` session it didn't spawn, and never mistake a GUI session
    // for a killable one (gh #172).
    let (host, pid) = match deps.host_pid {
        Some(pid) => ("direct", Some(pid)),
        None => ("gui", None),
    };
    let clients = deps
        .attached_clients
        .load(Ordering::SeqCst)
        .saturating_sub(self_clients);
    // Whether a script run owns this session right now. Surfaced so a UI can
    // warn before writing into a session that's mid-test (gh #220) — the
    // information existed but never left the process.
    let run_active = deps.current_run_id.lock().unwrap().is_some();
    let guard = deps.session.lock().unwrap();
    let (connected, port, baud, bytes_sent, bytes_received) = match guard.as_ref() {
        Some(session) => {
            let status = session.status();
            (
                status.connected,
                status.port,
                Some(session.config().baud_rate),
                status.bytes_sent,
                status.bytes_received,
            )
        }
        None => (false, String::new(), None, 0, 0),
    };
    serde_json::json!({
        "ok": true,
        "connected": connected,
        "port": port,
        // The rate in use, which `config_update` can change (gh #363).
        "baud": baud,
        "bytes_sent": bytes_sent,
        "bytes_received": bytes_received,
        "host": host,
        "pid": pid,
        "clients": clients,
        // Who, not just how many (gh #221). Anonymous connections appear as
        // `client <n>` rather than being omitted.
        "client_list": deps.activity.clients(),
        "run_active": run_active,
    })
    .to_string()
}

/// `shutdown` — ask the owner to end this session.
///
/// Deliberately *not* pause-exempt: a paused run holds the session for a
/// reason, and ending it out from under a debugging session would be worse
/// than making the caller resume first.
fn handle_shutdown(deps: &ScriptDeps) -> String {
    match (deps.shutdown)() {
        Ok(()) => serde_json::json!({"ok": true, "shutdown": true}).to_string(),
        Err(e) => error_response(&e),
    }
}

fn handle_modem_status(deps: &ScriptDeps) -> String {
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };
    match session.modem_status() {
        Ok(status) => serde_json::json!({
            "ok": true,
            "cts": status.cts,
            "dsr": status.dsr,
            "dcd": status.dcd,
            "ri": status.ri,
        })
        .to_string(),
        Err(e) => error_response(&e),
    }
}

fn handle_set_dtr(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let enabled = parsed
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };
    match session.set_dtr(enabled) {
        Ok(()) => ok_response(),
        Err(e) => error_response(&e),
    }
}

fn handle_set_rts(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let enabled = parsed
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };
    match session.set_rts(enabled) {
        Ok(()) => ok_response(),
        Err(e) => error_response(&e),
    }
}

/// Bytes per hex row; a bounded `hex_dump` counts every row as this many.
const HEX_ROW_BYTES: usize = 16;

/// Rows of one direction this close in time are one entry in a bounded
/// `hex_dump`.
const HEX_MERGE_SECS: f64 = 0.1;

/// `hex_dump` — the hex view's rows, both directions.
///
/// Plain, it returns all of them, formatted as the view shows them. With
/// `cursor` or `max_bytes` it returns a bounded piece (gh #363): rows from
/// `cursor` on, at most `max_bytes` worth, with consecutive rows of one
/// direction joined and no column padding. `cursor` counts rows, so it is not
/// interchangeable with `read`'s.
fn handle_hex_dump(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let (cursor, max_bytes) = match (
        optional_u64(parsed, "cursor"),
        optional_u64(parsed, "max_bytes"),
    ) {
        (Ok(c), Ok(m)) => (c, m),
        (Err(e), _) | (_, Err(e)) => return error_response(&e),
    };
    let mut hs = deps.hex_store.lock().unwrap();
    hs.flush_pending();
    if cursor.is_some() || max_bytes.is_some() {
        return hex_dump_piece(&hs, cursor, max_bytes);
    }

    let entries: Vec<serde_json::Value> = hs
        .entries()
        .iter()
        .map(|e| {
            serde_json::json!({
                "offset": e.offset,
                "hex": e.hex_string(),
                "ascii": e.ascii_string(),
                "direction": e.direction,
                "timestamp": e.timestamp,
            })
        })
        .collect();

    serde_json::json!({
        "ok": true,
        "entries": entries,
        "rx_bytes": hs.rx_bytes(),
        "tx_bytes": hs.tx_bytes(),
    })
    .to_string()
}

fn hex_dump_piece(hs: &HexStore, cursor: Option<u64>, max_bytes: Option<u64>) -> String {
    let max = max_bytes
        .map_or(READ_DEFAULT_BYTES, |m| {
            m.min(READ_MAX_BYTES as u64) as usize
        })
        .max(HEX_ROW_BYTES);
    let end = hs.next_row();
    let oldest = end - hs.entry_count() as u64;
    if let Some(c) = cursor.filter(|c| *c > end) {
        return error_response(&format!(
            "cursor {c} is past the end of this session's hex rows ({end}); \
             it belongs to another session or tool"
        ));
    }
    let start = cursor.unwrap_or(oldest).max(oldest);
    let rows = hs.entries().iter().skip((start - oldest) as usize);

    // One entry per run of rows: same direction, contiguous, close in time.
    let mut runs: Vec<HexEntry> = Vec::new();
    let mut taken = 0;
    for row in rows.take(max / HEX_ROW_BYTES) {
        taken += 1;
        match runs.last_mut() {
            Some(run)
                if run.direction == row.direction
                    && run.offset + run.bytes.len() == row.offset
                    && row.timestamp - run.timestamp < HEX_MERGE_SECS =>
            {
                run.bytes.extend_from_slice(&row.bytes)
            }
            _ => runs.push(row.clone()),
        }
    }
    let entries: Vec<serde_json::Value> = runs
        .iter()
        .map(|e| {
            let hex: Vec<String> = e.bytes.iter().map(|b| format!("{b:02X}")).collect();
            let ascii: String = e
                .bytes
                .iter()
                .map(|&b| match b {
                    0x20..=0x7E => b as char,
                    _ => '.',
                })
                .collect();
            serde_json::json!({
                "direction": e.direction,
                "offset": e.offset,
                "timestamp": e.timestamp,
                "hex": hex.join(" "),
                "ascii": ascii,
            })
        })
        .collect();
    serde_json::json!({
        "ok": true,
        "entries": entries,
        "cursor": start,
        "next_cursor": start + taken,
        "end_cursor": end,
        "rows_lost": cursor.map_or(0, |c| start - c),
        "rx_bytes": hs.rx_bytes(),
        "tx_bytes": hs.tx_bytes(),
    })
    .to_string()
}

fn handle_hex_clear(deps: &ScriptDeps) -> String {
    let mut hs = deps.hex_store.lock().unwrap();
    hs.clear();
    ok_response()
}

fn handle_decoder_list(deps: &ScriptDeps) -> String {
    let engine = deps.decoder_engine.lock().unwrap();
    let decoders: Vec<serde_json::Value> = engine
        .list()
        .iter()
        .map(|d| {
            serde_json::json!({
                "id": d.id,
                "name": d.name,
                "enabled": d.enabled,
            })
        })
        .collect();
    serde_json::json!({"ok": true, "decoders": decoders}).to_string()
}

fn handle_decoder_enable(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let id = match parsed.get("id").and_then(|v| v.as_str()) {
        Some(i) => i,
        None => return error_response("Missing 'id' field"),
    };
    let mut engine = deps.decoder_engine.lock().unwrap();
    if engine.enable(id) {
        ok_response()
    } else {
        error_response(&format!("Unknown decoder: {}", id))
    }
}

fn handle_decoder_disable(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let id = match parsed.get("id").and_then(|v| v.as_str()) {
        Some(i) => i,
        None => return error_response("Missing 'id' field"),
    };
    let mut engine = deps.decoder_engine.lock().unwrap();
    if engine.disable(id) {
        ok_response()
    } else {
        error_response(&format!("Unknown decoder: {}", id))
    }
}

fn handle_decoder_messages(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let since = parsed.get("since").and_then(|v| v.as_u64());
    let limit = parsed
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|l| l as usize);

    // `limit` keeps the oldest; `newest` keeps that many from the other end.
    let newest = parsed
        .get("newest")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);

    let engine = deps.decoder_engine.lock().unwrap();
    let mut msgs = engine.messages(since, limit);
    if let Some(n) = newest {
        msgs.drain(..msgs.len().saturating_sub(n));
    }
    let total = engine.messages(None, None).len();

    let messages: Vec<serde_json::Value> = msgs
        .iter()
        .map(|m| {
            let fields: Vec<serde_json::Value> = m
                .fields
                .iter()
                .map(|f| serde_json::json!({"name": f.name, "value": f.value}))
                .collect();
            serde_json::json!({
                "timestamp": m.timestamp,
                "direction": m.direction,
                "decoder": m.decoder_name,
                "summary": m.summary,
                "fields": fields,
            })
        })
        .collect();

    serde_json::json!({"ok": true, "messages": messages, "total": total}).to_string()
}

// Map the Rust `flow_control` string to the pair of CTS/XON booleans the
// Swift wire protocol uses. Rust can only represent one at a time.
fn flow_control_to_bools(flow_control: &str) -> (bool, bool) {
    match flow_control.to_lowercase().as_str() {
        "hardware" | "rtscts" => (true, false),
        "software" | "xonxoff" => (false, true),
        _ => (false, false),
    }
}

// Map a pair of CTS/XON booleans back to a Rust `flow_control` string.
// If both are requested, hardware wins (matches Swift's `.rtsCts` preference).
fn bools_to_flow_control(cts: bool, xon: bool) -> &'static str {
    match (cts, xon) {
        (true, _) => "hardware",
        (false, true) => "software",
        (false, false) => "none",
    }
}

// Convert the Rust parity string ("none"/"odd"/"even") to Swift's capitalised
// form ("None"/"Odd"/"Even"). Falls through unchanged if already capitalised.
fn parity_to_wire(parity: &str) -> &'static str {
    match parity.to_lowercase().as_str() {
        "odd" => "Odd",
        "even" => "Even",
        _ => "None",
    }
}

// Parse Swift-wire parity ("None"/"Odd"/"Even") back to Rust's lowercase form.
fn parity_from_wire(parity: &str) -> Option<&'static str> {
    match parity {
        "None" | "none" => Some("none"),
        "Odd" | "odd" => Some("odd"),
        "Even" | "even" => Some("even"),
        _ => None,
    }
}

// Parse Swift-wire stop bits ("1" / "1.5" / "2") to the Rust u8.
// 1.5 is not supported on Linux/POSIX and is coerced to 2 to match Swift
// fallback behaviour on unsupported hardware.
fn stop_bits_from_wire(s: &str) -> Option<u8> {
    match s {
        "1" => Some(1),
        "1.5" | "2" => Some(2),
        _ => None,
    }
}

fn handle_config_get(deps: &ScriptDeps) -> String {
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };
    let cfg = session.config();
    let (cts, xon) = flow_control_to_bools(&cfg.flow_control);
    serde_json::json!({
        "ok": true,
        "config": {
            "baud_rate": cfg.baud_rate,
            "data_bits": cfg.data_bits,
            "stop_bits": cfg.stop_bits.to_string(),
            "parity": parity_to_wire(&cfg.parity),
            "flow_control_cts": cts,
            "flow_control_xon": xon,
        }
    })
    .to_string()
}

fn handle_config_update(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };

    // Start from current config and apply overrides from the JSON payload.
    let mut new_cfg: SerialConfig = session.config();

    if let Some(b) = parsed.get("baud_rate").and_then(|v| v.as_u64()) {
        new_cfg.baud_rate = b as u32;
    }
    if let Some(db) = parsed.get("data_bits").and_then(|v| v.as_u64()) {
        new_cfg.data_bits = db as u8;
    }
    if let Some(sb) = parsed.get("stop_bits").and_then(|v| v.as_str()) {
        match stop_bits_from_wire(sb) {
            Some(n) => new_cfg.stop_bits = n,
            None => return error_response(&format!("Invalid stop_bits: {}", sb)),
        }
    }
    if let Some(p) = parsed.get("parity").and_then(|v| v.as_str()) {
        match parity_from_wire(p) {
            Some(rust_form) => new_cfg.parity = rust_form.into(),
            None => return error_response(&format!("Invalid parity: {}", p)),
        }
    }

    // Flow control: Swift sends two booleans. Treat an omitted field as "keep
    // the current value". If either field is present the combined result is
    // applied via `bools_to_flow_control` (hardware > software > none).
    let cur_cts = parsed
        .get("flow_control_cts")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            let (c, _) = flow_control_to_bools(&new_cfg.flow_control);
            c
        });
    let cur_xon = parsed
        .get("flow_control_xon")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            let (_, x) = flow_control_to_bools(&new_cfg.flow_control);
            x
        });
    new_cfg.flow_control = bools_to_flow_control(cur_cts, cur_xon).to_string();

    match session.reconfigure(&new_cfg) {
        Ok(()) => ok_response(),
        Err(e) => error_response(&e),
    }
}

fn handle_sleep(parsed: &serde_json::Value) -> String {
    let seconds = parsed
        .get("seconds")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5);
    std::thread::sleep(Duration::from_secs_f64(seconds));
    ok_response()
}

fn handle_log(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let message = parsed.get("message").and_then(|v| v.as_str()).unwrap_or("");
    let level = parsed
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("info");
    log::info!("[script:{}] {}", level, message);
    let run_id = deps
        .current_run_id
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();
    (deps.event_sink)(
        "script-log",
        serde_json::json!({
            "runId": run_id,
            "level": level,
            "text": message,
            "tsMs": now_ms(),
        }),
    );
    let event = serde_json::json!({
        "event": "script-log",
        "data": {"level": level, "text": message, "timestamp": iso8601_now()},
    });
    deps.script_log_observers
        .dispatch(event.to_string().as_bytes());
    ok_response()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Pause the script until the owner's UI releases the breakpoint. The script
/// blocks here until `BreakpointGate::release` (Continue) or `::abort`
/// (Stop) is called. A session without the app has nobody to do that, so there
/// it is an error (gh #433).
fn handle_breakpoint(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    if deps.host_pid.is_some() {
        return error_response(
            "Breakpoints need the Bothwire app, because only its Continue button can end one. \
             Open the port in the app, or remove the breakpoint.",
        );
    }
    let message = parsed
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("Breakpoint");

    let run_id = deps
        .current_run_id
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();

    // Surface the breakpoint in the log pane.
    (deps.event_sink)(
        "script-log",
        serde_json::json!({
            "runId": run_id,
            "level": "warning",
            "text": format!("⏸ Breakpoint: {}", message),
            "tsMs": now_ms(),
        }),
    );
    // Flip the run state so the UI shows a Continue button.
    (deps.event_sink)(
        "script-state",
        serde_json::json!({
            "runId": run_id,
            "state": "paused",
            "breakpointMessage": message,
        }),
    );

    let continued = deps.breakpoint_gate.block();

    // Returning state lets the UI flip back to "running" immediately so the
    // Continue button disappears.
    (deps.event_sink)(
        "script-state",
        serde_json::json!({
            "runId": run_id,
            "state": if continued { "running" } else { "stopped" },
        }),
    );

    if !continued {
        // Signal the client that the breakpoint was aborted so the Python
        // client can raise an exception and exit cleanly.
        return serde_json::json!({
            "ok": false,
            "error": "Breakpoint aborted",
            "aborted": true,
        })
        .to_string();
    }
    ok_response()
}

fn handle_log_start(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let path = match parsed.get("path").and_then(|v| v.as_str()) {
        Some(p) => p,
        None => return error_response("Missing or invalid 'path' field"),
    };
    let timestamped = parsed
        .get("timestamped")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let format = if timestamped {
        LogFormat::Timestamped
    } else {
        LogFormat::Raw
    };
    let mut logger = deps.logger.lock().unwrap();
    match logger.start(path, format) {
        Ok(()) => ok_response(),
        Err(e) => error_response(&e),
    }
}

fn handle_log_stop(_parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let mut logger = deps.logger.lock().unwrap();
    logger.stop();
    ok_response()
}

// ── JSON Helpers ──────────────────────────────────────────────────────

fn ok_response() -> String {
    r#"{"ok":true}"#.to_string()
}

fn error_response(message: &str) -> String {
    serde_json::json!({"ok": false, "error": message}).to_string()
}

// ── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::LocalStream;
    use std::io::Write;

    // ── ReceiveBuffer Tests ───────────────────────────────────────────

    #[test]
    fn test_receive_buffer_feed_and_get() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"Hello ");
        buf.feed(b"World");
        assert_eq!(buf.get(false), "Hello World");
        // Non-clearing get should preserve contents
        assert_eq!(buf.get(false), "Hello World");
    }

    /// A multi-byte character split across reads must decode whole (gh #315):
    /// a device writing one byte at a time made `°` arrive as two U+FFFD.
    #[test]
    fn test_receive_buffer_joins_utf8_split_across_feeds() {
        let buf = ReceiveBuffer::new();
        let text = "23.5°C → µs 😀";
        for b in text.as_bytes() {
            buf.feed(std::slice::from_ref(b));
        }
        assert_eq!(buf.get(false), text);
        assert!(buf
            .wait_for("°C → µs 😀", Duration::from_millis(10))
            .is_ok());
    }

    /// Bytes that can't be UTF-8 still become U+FFFD and aren't held back, and
    /// a held lead byte that the next read doesn't complete is replaced then.
    #[test]
    fn test_receive_buffer_invalid_utf8_is_still_replaced() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"a\xff");
        assert_eq!(buf.get(false), "a\u{FFFD}");
        buf.feed(b"\xc2");
        assert_eq!(
            buf.get(false),
            "a\u{FFFD}",
            "a lone lead byte waits for more"
        );
        buf.feed(b"b");
        assert_eq!(buf.get(false), "a\u{FFFD}\u{FFFD}b");
        // Every ASCII byte survives, binary or not.
        buf.get(true);
        buf.feed(b"\x00\r\n\x11\x13\x1b\x80\x7f");
        assert_eq!(buf.get(false), "\0\r\n\u{11}\u{13}\u{1b}\u{FFFD}\u{7f}");
    }

    #[test]
    fn test_incomplete_utf8_tail() {
        assert_eq!(incomplete_utf8_tail(b""), 0);
        assert_eq!(incomplete_utf8_tail(b"abc"), 0);
        assert_eq!(incomplete_utf8_tail("°".as_bytes()), 0);
        assert_eq!(incomplete_utf8_tail(&"°".as_bytes()[..1]), 1);
        assert_eq!(incomplete_utf8_tail(&"→".as_bytes()[..2]), 2);
        assert_eq!(incomplete_utf8_tail(&"😀".as_bytes()[..3]), 3);
        assert_eq!(incomplete_utf8_tail("😀".as_bytes()), 0);
        // Never a valid start: not held.
        assert_eq!(incomplete_utf8_tail(b"\xff"), 0);
        assert_eq!(incomplete_utf8_tail(b"\xe0\x80"), 0); // overlong
        assert_eq!(incomplete_utf8_tail(b"\x80\x80"), 0);
    }

    #[test]
    fn test_receive_buffer_clear() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"test data");
        let contents = buf.get(true);
        assert_eq!(contents, "test data");
        // After clear, buffer should be empty
        assert_eq!(buf.get(false), "");
    }

    #[test]
    fn test_receive_buffer_wait_for_immediate() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"Expected OK response");
        let result = buf.wait_for("OK", Duration::from_millis(100));
        assert!(result.is_ok());
        assert!(result.unwrap().contains("OK"));
    }

    #[test]
    fn test_receive_buffer_wait_for_timeout() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"no match here");
        let result = buf.wait_for("OK", Duration::from_millis(200));
        assert!(result.is_err());
        assert_eq!(result.unwrap_err(), "no match here");
    }

    #[test]
    fn test_receive_buffer_wait_for_regex_immediate() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"value=42 done");
        let result = buf.wait_for_regex(r"value=\d+", Duration::from_millis(100));
        assert!(result.is_ok());
        let (matched, buffer) = result.unwrap();
        assert_eq!(matched, "value=42");
        assert!(buffer.contains("done"));
    }

    #[test]
    fn test_receive_buffer_wait_for_regex_timeout() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"no digits here");
        let result = buf.wait_for_regex(r"\d+", Duration::from_millis(200));
        assert!(result.is_err());
    }

    #[test]
    fn test_receive_buffer_wait_for_regex_invalid() {
        let buf = ReceiveBuffer::new();
        let result = buf.wait_for_regex(r"[invalid", Duration::from_millis(100));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid regex"));
    }

    #[test]
    fn test_receive_buffer_wait_for_delayed_data() {
        let buf = Arc::new(ReceiveBuffer::new());
        let buf_clone = buf.clone();

        // Feed data after a short delay
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            buf_clone.feed(b"OK\r\n");
        });

        let result = buf.wait_for("OK", Duration::from_secs(2));
        assert!(result.is_ok());
    }

    #[test]
    fn test_receive_buffer_new_only_skips_the_prompt_before_a_send() {
        // gh #328: the previous command's prompt is in the buffer. After a
        // send, a `new_only` wait must hold out for the next prompt — and
        // still hand back everything, the old prompt included.
        let buf = Arc::new(ReceiveBuffer::new());
        buf.feed(b"version\r\nfw 1.0\r\nuart:~$ ");
        buf.note_send();
        buf.feed(b"sensor get 2\r\n"); // the echo
        let stale = buf.wait_for_new("uart:~$ ", Duration::from_millis(150), true);
        assert!(stale.is_err(), "matched the stale prompt: {stale:?}");

        let feeder = buf.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            feeder.feed(b"sensor 2: temp=21.5\r\nuart:~$ ");
        });
        let got = buf
            .wait_for_new("uart:~$ ", Duration::from_secs(2), true)
            .unwrap();
        assert!(got.starts_with("version"), "older data dropped: {got:?}");
        assert!(got.contains("sensor 2: temp="), "{got:?}");

        // Without `new_only`, the old behaviour: anything buffered counts.
        assert!(buf.wait_for("fw 1.0", Duration::from_millis(10)).is_ok());
    }

    #[test]
    fn test_receive_buffer_new_only_sees_a_reply_that_beat_the_wait() {
        // A fast device answers before the wait is even issued. The reply is
        // past the send, so it counts — the window opens at the send, not at
        // the wait.
        let buf = ReceiveBuffer::new();
        buf.feed(b"uart:~$ ");
        buf.note_send();
        buf.feed(b"token\r\ntoken: abc\r\nuart:~$ ");
        assert!(buf
            .wait_for_new("token: ", Duration::from_millis(10), true)
            .is_ok());
        // The match consumed through "token: ": the prompt after it is still
        // ahead of the cursor, the token line is not.
        assert!(buf
            .wait_for_new("uart:~$ ", Duration::from_millis(10), true)
            .is_ok());
        assert!(buf
            .wait_for_new("uart:~$ ", Duration::from_millis(10), true)
            .is_err());
        assert!(buf
            .wait_for_new("token: ", Duration::from_millis(10), true)
            .is_err());
    }

    #[test]
    fn test_receive_buffer_cursor_survives_a_clear() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"OK\r\n");
        buf.note_send();
        buf.clear();
        // Everything after a clear is newer than the send before it.
        buf.feed(b"OK\r\n");
        assert!(buf
            .wait_for_new("OK", Duration::from_millis(10), true)
            .is_ok());
        assert!(buf
            .wait_for_new("OK", Duration::from_millis(10), true)
            .is_err());
        assert_eq!(buf.get(false), "OK\r\n");
    }

    #[test]
    fn test_receive_buffer_wait_for_regex_new_only() {
        let buf = ReceiveBuffer::new();
        buf.feed(b"value=1\n");
        buf.note_send();
        assert!(buf
            .wait_for_regex_new(r"value=\d+", Duration::from_millis(100), true)
            .is_err());
        buf.feed(b"value=2\n");
        let (m, all) = buf
            .wait_for_regex_new(r"value=\d+", Duration::from_millis(100), true)
            .unwrap();
        assert_eq!(m, "value=2");
        assert_eq!(all, "value=1\nvalue=2\n");
        // `^` still means the start of the buffer (or of a line, with (?m)),
        // not the cursor.
        buf.feed(b"value=3\n");
        assert!(buf
            .wait_for_regex_new(r"^value", Duration::from_millis(10), true)
            .is_err());
        assert!(buf
            .wait_for_regex_new(r"(?m)^value=3", Duration::from_millis(10), true)
            .is_ok());
    }

    // ── Server Lifecycle Tests ────────────────────────────────────────

    #[test]
    fn test_server_socket_lifecycle() {
        let socket_path = ipc::socket_path(&format!("test-lifecycle-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);

        assert!(!server.is_running());
        assert!(!ipc::socket_available(&socket_path));

        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        });

        server.start(deps);
        assert!(server.is_running());
        // Socket should be reachable
        std::thread::sleep(Duration::from_millis(200));
        assert!(ipc::socket_available(&socket_path));

        server.stop();
        assert!(!server.is_running());
        // Socket should be gone
        std::thread::sleep(Duration::from_millis(200));
        assert!(!ipc::socket_available(&socket_path));
    }

    // ── Command Dispatch Tests ────────────────────────────────────────

    fn make_deps() -> ScriptDeps {
        ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Replace the event_sink on a ScriptDeps with a recording closure and
    /// return an Arc to the captured events for assertions.
    fn capture_events(deps: &mut ScriptDeps) -> Arc<Mutex<Vec<(String, serde_json::Value)>>> {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_cb = captured.clone();
        deps.event_sink = Arc::new(move |name, payload| {
            captured_cb
                .lock()
                .unwrap()
                .push((name.to_string(), payload));
        });
        captured
    }

    // ── Attached-client indicator (gh #182) ──────────────────────────────

    #[test]
    fn test_client_count_emits_on_attach_and_detach() {
        let mut deps = make_deps();
        let captured = capture_events(&mut deps);

        emit_client_count(&deps, "sid-1", 1);
        emit_client_count(&deps, "sid-1", -1);

        let events = captured.lock().unwrap();
        let counts: Vec<_> = events
            .iter()
            .filter(|(name, _)| name == "session-clients-changed")
            .map(|(_, p)| p["clientCount"].as_u64().unwrap())
            .collect();
        assert_eq!(counts, vec![1, 0]);
        assert_eq!(events[0].1["sessionId"], "sid-1");
    }

    /// The server is concurrent (gh #171), so the indicator must stay lit
    /// until the *last* client detaches — a boolean would have been wrong.
    #[test]
    fn test_client_count_tracks_concurrent_clients() {
        let mut deps = make_deps();
        let captured = capture_events(&mut deps);

        emit_client_count(&deps, "sid-1", 1);
        emit_client_count(&deps, "sid-1", 1);
        emit_client_count(&deps, "sid-1", -1);
        assert_eq!(deps.attached_clients.load(Ordering::SeqCst), 1);

        emit_client_count(&deps, "sid-1", -1);
        assert_eq!(deps.attached_clients.load(Ordering::SeqCst), 0);

        let events = captured.lock().unwrap();
        let counts: Vec<_> = events
            .iter()
            .map(|(_, p)| p["clientCount"].as_u64().unwrap())
            .collect();
        assert_eq!(counts, vec![1, 2, 1, 0]);
    }

    /// An unbalanced decrement must not wrap to usize::MAX and pin the
    /// indicator on forever.
    #[test]
    fn test_client_count_saturates_at_zero() {
        let deps = make_deps();
        emit_client_count(&deps, "sid-1", -1);
        assert_eq!(deps.attached_clients.load(Ordering::SeqCst), 0);
    }

    /// `session_info` reports *other* clients: the caller holds a connection
    /// of its own, so a lone probe must read 0, not 1.
    #[test]
    fn test_session_info_excludes_the_calling_client() {
        let deps = make_deps();
        deps.attached_clients.store(1, Ordering::SeqCst);
        let resp = dispatch_command(r#"{"cmd": "session_info"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["clients"], 0);

        deps.attached_clients.store(3, Ordering::SeqCst);
        let resp = dispatch_command(r#"{"cmd": "session_info"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["clients"], 2);
    }

    #[test]
    fn test_log_command_emits_script_log_event() {
        let mut deps = make_deps();
        *deps.current_run_id.lock().unwrap() = Some("run-123".into());
        let captured = capture_events(&mut deps);

        let resp = dispatch_command(
            r#"{"cmd": "log", "message": "hello", "level": "pass"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);

        let events = captured.lock().unwrap().clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "script-log");
        assert_eq!(events[0].1["runId"], "run-123");
        assert_eq!(events[0].1["level"], "pass");
        assert_eq!(events[0].1["text"], "hello");
    }

    #[test]
    fn test_breakpoint_blocks_until_release() {
        let mut deps = make_deps();
        *deps.current_run_id.lock().unwrap() = Some("run-bp".into());
        let captured = capture_events(&mut deps);
        let gate = deps.breakpoint_gate.clone();

        let deps_arc = Arc::new(deps);
        let deps_for_thread = deps_arc.clone();
        let handle = std::thread::spawn(move || {
            dispatch_command(
                r#"{"cmd": "breakpoint", "message": "check state"}"#,
                &deps_for_thread,
            )
        });

        // Wait until the gate is actually blocked.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !gate.is_blocked() {
            if std::time::Instant::now() > deadline {
                panic!("breakpoint never blocked");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        // Release → dispatch_command returns ok.
        gate.release();
        let resp = handle.join().unwrap();
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true, "resp was: {}", resp);

        // Events: script-log (warning), script-state paused, script-state running.
        let events = captured.lock().unwrap().clone();
        let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"script-log"), "events: {:?}", names);
        let states: Vec<&str> = events
            .iter()
            .filter(|(n, _)| n == "script-state")
            .map(|(_, p)| p["state"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(states, vec!["paused", "running"]);
    }

    #[test]
    fn test_breakpoint_abort_returns_error() {
        let mut deps = make_deps();
        *deps.current_run_id.lock().unwrap() = Some("run-bp-abort".into());
        let _captured = capture_events(&mut deps);
        let gate = deps.breakpoint_gate.clone();

        let deps_arc = Arc::new(deps);
        let deps_for_thread = deps_arc.clone();
        let handle = std::thread::spawn(move || {
            dispatch_command(r#"{"cmd": "breakpoint", "message": "x"}"#, &deps_for_thread)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !gate.is_blocked() {
            if std::time::Instant::now() > deadline {
                panic!("breakpoint never blocked");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        gate.abort();
        let resp = handle.join().unwrap();
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["aborted"], true);
    }

    /// gh #433: `bothwire direct` has no Continue button, so the script waited for
    /// ever. A client that ignores the error must not get past the breakpoint.
    #[test]
    fn test_breakpoint_without_the_app_is_an_error_and_ends_the_connection() {
        let socket_path = ipc::socket_path(&format!("test-bp-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);
        let mut deps = make_deps();
        deps.host_pid = Some(1);
        server.start(Arc::new(deps));
        std::thread::sleep(Duration::from_millis(200));

        let stream = LocalStream::connect(&socket_path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (reader, mut writer) = stream.into_split().expect("split");
        writer
            .write_all(b"{\"cmd\":\"breakpoint\",\"message\":\"About to erase\"}\n")
            .unwrap();
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        reader.read_line(&mut line).expect("an answer");
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"]
            .as_str()
            .unwrap()
            .contains("need the Bothwire app"));

        // An end or a reset, but not a timeout: that would be an open connection.
        line.clear();
        if let Err(e) = reader.read_line(&mut line) {
            use std::io::ErrorKind::{TimedOut, WouldBlock};
            assert!(!matches!(e.kind(), TimedOut | WouldBlock), "still open");
        }
        assert_eq!(line, "");
        drop(reader);
        drop(writer);
        server.stop();
    }

    #[test]
    fn test_breakpoint_gate_reset_clears_aborted_state() {
        let gate = BreakpointGate::new();
        gate.abort();
        // While aborted, block returns false immediately.
        assert!(!gate.block());
        // After reset, the gate is Running again — subsequent block would
        // wait, so test that in a thread.
        gate.reset();
        let gate_arc = Arc::new(gate);
        let gate_for_thread = gate_arc.clone();
        let h = std::thread::spawn(move || gate_for_thread.block());
        std::thread::sleep(std::time::Duration::from_millis(50));
        gate_arc.release();
        assert!(h.join().unwrap());
    }

    #[test]
    fn test_step_gate_running_passes_through() {
        let gate = StepGate::new();
        assert_eq!(gate.wait_if_paused(), WaitResult::Continue);
        assert!(!gate.is_paused());
    }

    #[test]
    fn test_step_gate_pause_blocks_then_resume_releases() {
        let gate = Arc::new(StepGate::new());
        gate.pause();
        assert!(gate.is_paused());
        let g2 = gate.clone();
        let h = std::thread::spawn(move || g2.wait_if_paused());
        std::thread::sleep(std::time::Duration::from_millis(50));
        gate.resume();
        assert_eq!(h.join().unwrap(), WaitResult::Continue);
        assert!(!gate.is_paused());
    }

    #[test]
    fn test_step_gate_step_releases_one_then_re_pauses() {
        let gate = Arc::new(StepGate::new());
        gate.pause();
        let g2 = gate.clone();
        let h = std::thread::spawn(move || g2.wait_if_paused());
        std::thread::sleep(std::time::Duration::from_millis(50));
        gate.step();
        assert_eq!(h.join().unwrap(), WaitResult::Continue);
        // After step, gate is paused again so the next wait blocks.
        assert!(gate.is_paused());
        let g3 = gate.clone();
        let h2 = std::thread::spawn(move || g3.wait_if_paused());
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!h2.is_finished(), "second wait should still be blocked");
        gate.resume();
        assert_eq!(h2.join().unwrap(), WaitResult::Continue);
    }

    #[test]
    fn test_step_gate_abort_unblocks_and_returns_aborted() {
        let gate = Arc::new(StepGate::new());
        gate.pause();
        let g2 = gate.clone();
        let h = std::thread::spawn(move || g2.wait_if_paused());
        std::thread::sleep(std::time::Duration::from_millis(50));
        gate.abort();
        assert_eq!(h.join().unwrap(), WaitResult::Aborted);
        // Subsequent waits also return Aborted immediately.
        assert_eq!(gate.wait_if_paused(), WaitResult::Aborted);
    }

    #[test]
    fn test_step_gate_reset_clears_aborted_state() {
        let gate = StepGate::new();
        gate.abort();
        assert_eq!(gate.wait_if_paused(), WaitResult::Aborted);
        gate.reset();
        assert_eq!(gate.wait_if_paused(), WaitResult::Continue);
    }

    #[test]
    fn test_step_gate_pause_ignored_when_aborted() {
        let gate = StepGate::new();
        gate.abort();
        gate.pause();
        // Still aborted — pause should not override abort.
        assert_eq!(gate.wait_if_paused(), WaitResult::Aborted);
    }

    #[test]
    fn test_json_command_parsing_invalid() {
        let deps = make_deps();
        let resp = dispatch_command("not json", &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Invalid JSON"));
    }

    #[test]
    fn test_json_command_missing_cmd() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"data": "hello"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("cmd"));
    }

    #[test]
    fn test_json_command_unknown_cmd() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "nonexistent"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Unknown command"));
    }

    #[test]
    fn test_session_info_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "session_info"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["connected"], false);
        assert_eq!(v["bytes_sent"], 0);
        assert_eq!(v["bytes_received"], 0);
    }

    /// The `host`/`pid` contract the MCP's adopt-and-stop path depends on
    /// (gh #172): a headless `bothwire direct` session advertises its own pid so
    /// an external supervisor can kill it; a GUI session reports `host: "gui"`
    /// and **no** pid, so `serial_close` can never take the app down.
    /// Covers the disconnected branch of `handle_session_info` — the connected
    /// branch is pinned by `test_session_info_host_and_pid_when_connected`.
    #[test]
    fn test_session_info_advertises_host_and_pid() {
        // GUI-hosted: no pid to adopt.
        let gui = make_deps();
        let v: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd": "session_info"}"#, &gui)).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["host"], "gui");
        assert_eq!(v["pid"], serde_json::Value::Null);

        // Headless: reports the hosting process's pid.
        let mut direct = make_deps();
        direct.host_pid = Some(4242);
        let v: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd": "session_info"}"#, &direct)).unwrap();
        assert_eq!(v["host"], "direct");
        assert_eq!(v["pid"], 4242);
    }

    /// Same contract, but through the *connected* branch — a real open port,
    /// which is the branch a live session actually takes. Linux-only:
    /// `serialport` can't open macOS PTYs, and Windows has no `openpty`.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_session_info_host_and_pid_when_connected() {
        use std::ffi::CStr;
        use std::os::fd::FromRawFd;

        // Minimal openpty wrapper — mirrors the helper in serial.rs's tests.
        let (_master, slave_path) = unsafe {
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
        };

        let session = SerialSession::open(&slave_path, &SerialConfig::default())
            .expect("open PTY as a serial port");

        let mut deps = make_deps();
        deps.session = Arc::new(Mutex::new(Some(session)));
        deps.host_pid = Some(std::process::id());

        let v: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd": "session_info"}"#, &deps)).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["connected"], true, "the connected branch must be taken");
        assert_eq!(v["port"], slave_path);
        assert_eq!(v["host"], "direct");
        assert_eq!(v["pid"], std::process::id());

        // A GUI-hosted session on the same open port stays unkillable.
        deps.host_pid = None;
        let v: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd": "session_info"}"#, &deps)).unwrap();
        assert_eq!(v["connected"], true);
        assert_eq!(v["host"], "gui");
        assert_eq!(v["pid"], serde_json::Value::Null);

        let open = deps.session.lock().unwrap().take();
        if let Some(s) = open {
            s.close();
        }
    }

    #[test]
    fn test_send_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "send", "data": "hello"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("No serial"));
    }

    #[test]
    fn test_get_buffer_empty() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "get_buffer"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["buffer"], "");
    }

    #[test]
    fn test_get_buffer_with_data() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"test data here");
        let resp = dispatch_command(r#"{"cmd": "get_buffer"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["buffer"], "test data here");
    }

    #[test]
    fn test_get_buffer_with_clear() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"data");
        let resp = dispatch_command(r#"{"cmd": "get_buffer", "clear": true}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["buffer"], "data");

        // Should be empty now
        let resp2 = dispatch_command(r#"{"cmd": "get_buffer"}"#, &deps);
        let v2: serde_json::Value = serde_json::from_str(&resp2).unwrap();
        assert_eq!(v2["buffer"], "");
    }

    #[test]
    fn test_sleep_command() {
        let deps = make_deps();
        let start = Instant::now();
        let resp = dispatch_command(r#"{"cmd": "sleep", "seconds": 0.1}"#, &deps);
        let elapsed = start.elapsed();
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(elapsed >= Duration::from_millis(80)); // allow some slack
    }

    #[test]
    fn test_log_command() {
        let deps = make_deps();
        let resp = dispatch_command(
            r#"{"cmd": "log", "message": "test msg", "level": "info"}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn test_hex_dump_empty() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "hex_dump"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["entries"].as_array().unwrap().len(), 0);
        assert_eq!(v["rx_bytes"], 0);
        assert_eq!(v["tx_bytes"], 0);
    }

    #[test]
    fn test_hex_clear_command() {
        let deps = make_deps();
        deps.hex_store.lock().unwrap().append_rx(&[1, 2, 3]);
        let resp = dispatch_command(r#"{"cmd": "hex_clear"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(deps.hex_store.lock().unwrap().rx_bytes(), 0);
    }

    #[test]
    fn test_decoder_list_command() {
        let deps = ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        };
        let resp = dispatch_command(r#"{"cmd": "decoder_list"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        let decoders = v["decoders"].as_array().unwrap();
        assert!(decoders.len() >= 3); // at least AT, NMEA, Modbus RTU
    }

    #[test]
    fn test_decoder_enable_disable() {
        let deps = ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        };

        // Enable
        let resp = dispatch_command(r#"{"cmd": "decoder_enable", "id": "at-commands"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);

        // Verify enabled
        let list_resp = dispatch_command(r#"{"cmd": "decoder_list"}"#, &deps);
        let lv: serde_json::Value = serde_json::from_str(&list_resp).unwrap();
        let at_decoder = lv["decoders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == "at-commands")
            .unwrap();
        assert_eq!(at_decoder["enabled"], true);

        // Disable
        let resp = dispatch_command(r#"{"cmd": "decoder_disable", "id": "at-commands"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn test_decoder_messages_command() {
        let deps = ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        };

        // Enable AT decoder and process data
        deps.decoder_engine.lock().unwrap().enable("at-commands");
        deps.decoder_engine
            .lock()
            .unwrap()
            .process(b"OK\r\n", Direction::Rx);

        let resp = dispatch_command(r#"{"cmd": "decoder_messages"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(!v["messages"].as_array().unwrap().is_empty());
        assert!(v["total"].as_u64().unwrap() >= 1);
    }

    #[test]
    fn test_modem_status_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "modem_status"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("No serial"));
    }

    #[test]
    fn test_set_dtr_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "set_dtr", "enabled": true}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_set_rts_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "set_rts", "enabled": false}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_send_break_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "send_break"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_send_hex_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "send_hex", "data": "FF 01"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    /// A token that isn't one hex byte rejects the whole send, naming the
    /// token and where it is, instead of being skipped (gh #333).
    #[test]
    fn test_parse_hex_bytes_rejects_any_bad_token() {
        assert_eq!(parse_hex_bytes("41 42"), Ok(vec![0x41, 0x42]));
        assert_eq!(
            parse_hex_bytes(" 0x41\t0Xff 7 "),
            Ok(vec![0x41, 0xFF, 0x07])
        );
        assert_eq!(parse_hex_bytes(""), Ok(vec![]));

        let err = parse_hex_bytes("41 ZZ 42").unwrap_err();
        assert!(
            err.contains("\"ZZ\"") && err.contains("position 2"),
            "{err}"
        );
        for (input, token, pos) in [
            ("41 1FF", "1FF", 2),    // too wide for a byte
            ("414243", "414243", 1), // unseparated
            ("+4", "+4", 1),         // from_str_radix would take the sign
            ("0x", "0x", 1),
            ("41 4G", "4G", 2),
            ("41 é", "é", 2),
        ] {
            let err = parse_hex_bytes(input).unwrap_err();
            assert!(
                err.contains(&format!("{token:?}")) && err.contains(&format!("position {pos}")),
                "{input:?}: {err}"
            );
        }
    }

    #[test]
    fn test_send_hex_bad_token_is_an_error_not_a_skip() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "send_hex", "data": "41 ZZ 42"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        let err = v["error"].as_str().unwrap();
        assert!(
            err.contains("\"ZZ\"") && err.contains("position 2"),
            "{err}"
        );
    }

    #[test]
    fn test_send_hex_invalid_data() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "send_hex", "data": "ZZ GG"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Invalid hex"));
    }

    #[test]
    fn test_wait_for_command() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"response OK done");
        let resp = dispatch_command(
            r#"{"cmd": "wait_for", "pattern": "OK", "timeout": 0.5}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["match"], "OK");
        assert!(v["buffer"].as_str().unwrap().contains("OK"));
    }

    #[test]
    fn test_wait_for_timeout_command() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"no match");
        let resp = dispatch_command(
            r#"{"cmd": "wait_for", "pattern": "OK", "timeout": 0.2}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"], "timeout");
        assert_eq!(v["buffer"], "no match");
    }

    /// Dispatch a command built from JSON and parse the answer.
    fn ask(deps: &ScriptDeps, req: serde_json::Value) -> serde_json::Value {
        serde_json::from_str(&dispatch_command(&req.to_string(), deps)).unwrap()
    }

    #[test]
    fn test_read_command_returns_exact_bytes_in_capped_pieces() {
        let deps = make_deps();
        let all: Vec<u8> = (0..=255).collect();
        deps.receive_buffer.feed(&all);
        let first = ask(&deps, serde_json::json!({"cmd": "read", "max_bytes": 200}));
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(first["cursor"], 0);
        assert_eq!(first["next_cursor"], 200);
        assert_eq!(first["end_cursor"], 256);
        assert_eq!(first["bytes_lost"], 0);
        let rest = ask(&deps, serde_json::json!({"cmd": "read", "cursor": 200}));
        let hex = format!(
            "{}{}",
            first["data_hex"].as_str().unwrap(),
            rest["data_hex"].as_str().unwrap()
        );
        let want: String = all.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(hex, want);
        assert_eq!(rest["next_cursor"], rest["end_cursor"]);

        // The cap holds whatever is asked for, and by default.
        deps.receive_buffer.feed(&vec![b'x'; 3 * READ_MAX_BYTES]);
        for (req, cap) in [
            (serde_json::json!({"cmd": "read"}), READ_DEFAULT_BYTES),
            (
                serde_json::json!({"cmd": "read", "max_bytes": u64::MAX}),
                READ_MAX_BYTES,
            ),
        ] {
            let v = ask(&deps, req);
            assert_eq!(v["data_hex"].as_str().unwrap().len(), 2 * cap);
        }
        // Where the end is, without any data.
        let end = ask(&deps, serde_json::json!({"cmd": "read", "max_bytes": 0}));
        assert_eq!(end["data_hex"], "");
        assert_eq!(end["end_cursor"], 256 + 3 * READ_MAX_BYTES as u64);

        for bad in [serde_json::json!("12"), serde_json::json!(-1)] {
            let v = ask(&deps, serde_json::json!({"cmd": "read", "cursor": bad}));
            assert!(v["error"].as_str().unwrap().contains("'cursor'"), "{v}");
        }
        let v = ask(
            &deps,
            serde_json::json!({"cmd": "read", "cursor": 1u64 << 40}),
        );
        assert!(v["error"].as_str().unwrap().contains("past the end"), "{v}");
    }

    #[test]
    fn test_wait_for_from_a_cursor_without_the_snapshot() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"OK\r\nOK\r\n");
        for cmd in ["wait_for", "wait_for_regex"] {
            let wait = |cursor: u64| {
                ask(
                    &deps,
                    serde_json::json!({
                        "cmd": cmd, "pattern": "OK", "timeout": 0,
                        "cursor": cursor, "buffer": false,
                    }),
                )
            };
            let v = wait(4);
            assert_eq!(v["ok"], true, "{cmd}: {v}");
            assert_eq!(v["cursor"], 4, "{cmd}: {v}");
            assert!(v.get("buffer").is_none(), "{cmd}: {v}");
            let v = wait(5);
            assert_eq!(v["error"], "timeout", "{cmd}: {v}");
            assert!(v.get("buffer").is_none(), "{cmd}: {v}");
        }
    }

    /// Both used to panic in `Duration`, which dropped the client.
    #[test]
    fn test_wait_for_answers_an_unusable_timeout() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"OK");
        let wait = |timeout: f64| {
            ask(
                &deps,
                serde_json::json!({"cmd": "wait_for", "pattern": "OK", "timeout": timeout}),
            )
        };
        assert!(wait(-1.0)["error"].as_str().unwrap().contains("-1"));
        assert_eq!(wait(1e300)["ok"], true);
    }

    #[test]
    fn test_hex_dump_in_bounded_pieces() {
        let deps = make_deps();
        let sent = b"hexdump 64\r\n";
        let received: Vec<u8> = (0..=255).collect();
        {
            let mut hs = deps.hex_store.lock().unwrap();
            hs.append_tx(sent);
            hs.flush_pending();
            hs.append_rx(&received);
        }
        let mut cursor = 0;
        let mut rx: Vec<String> = Vec::new();
        let mut tx: Vec<String> = Vec::new();
        loop {
            let v = ask(
                &deps,
                serde_json::json!({"cmd": "hex_dump", "cursor": cursor, "max_bytes": 64}),
            );
            assert_eq!(v["ok"], true, "{v}");
            let mut bytes = 0;
            for e in v["entries"].as_array().unwrap() {
                let row = e["hex"].as_str().unwrap().split(' ').map(String::from);
                let side = if e["direction"] == "RX" {
                    &mut rx
                } else {
                    &mut tx
                };
                assert_eq!(e["offset"], side.len(), "{v}");
                let before = side.len();
                side.extend(row);
                bytes += side.len() - before;
                assert_eq!(e["ascii"].as_str().unwrap().len(), side.len() - before);
            }
            assert!(bytes <= 64, "{bytes} bytes: {v}");
            cursor = v["next_cursor"].as_u64().unwrap();
            if v["next_cursor"] == v["end_cursor"] {
                break;
            }
        }
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>();
        assert_eq!(rx, hex(&received));
        assert_eq!(tx, hex(sent));

        // A cursor outlives a clear: only what came after it is new.
        ask(&deps, serde_json::json!({"cmd": "hex_clear"}));
        deps.hex_store.lock().unwrap().append_rx(b"after");
        let v = ask(
            &deps,
            serde_json::json!({"cmd": "hex_dump", "cursor": cursor}),
        );
        assert_eq!(v["entries"].as_array().unwrap().len(), 1, "{v}");
        assert_eq!(v["entries"][0]["ascii"], "after", "{v}");
        assert_eq!(v["rows_lost"], 0, "{v}");
        // The old form is unchanged: the CLI and scripts parse it.
        let v = ask(&deps, serde_json::json!({"cmd": "hex_dump"}));
        assert_eq!(v["entries"][0]["ascii"], "|after           |", "{v}");
    }

    // ── Config Command Tests ──────────────────────────────────────────

    #[test]
    fn test_handle_config_get_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "config_get"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("No serial"));
    }

    #[test]
    fn test_handle_config_update_no_connection() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "config_update", "baud_rate": 9600}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("No serial"));
    }

    #[test]
    fn test_flow_control_to_bools() {
        assert_eq!(flow_control_to_bools("none"), (false, false));
        assert_eq!(flow_control_to_bools("hardware"), (true, false));
        assert_eq!(flow_control_to_bools("RtsCts"), (true, false));
        assert_eq!(flow_control_to_bools("software"), (false, true));
        assert_eq!(flow_control_to_bools("XonXoff"), (false, true));
        assert_eq!(flow_control_to_bools("unknown"), (false, false));
    }

    #[test]
    fn test_bools_to_flow_control() {
        assert_eq!(bools_to_flow_control(false, false), "none");
        assert_eq!(bools_to_flow_control(true, false), "hardware");
        assert_eq!(bools_to_flow_control(false, true), "software");
        // Both true -> prefer hardware (matches Swift .rtsCts preference)
        assert_eq!(bools_to_flow_control(true, true), "hardware");
    }

    #[test]
    fn test_parity_wire_roundtrip() {
        assert_eq!(parity_to_wire("none"), "None");
        assert_eq!(parity_to_wire("odd"), "Odd");
        assert_eq!(parity_to_wire("even"), "Even");
        assert_eq!(parity_from_wire("None"), Some("none"));
        assert_eq!(parity_from_wire("Odd"), Some("odd"));
        assert_eq!(parity_from_wire("Even"), Some("even"));
        assert_eq!(parity_from_wire("garbage"), None);
    }

    #[test]
    fn test_stop_bits_from_wire() {
        assert_eq!(stop_bits_from_wire("1"), Some(1));
        assert_eq!(stop_bits_from_wire("2"), Some(2));
        // 1.5 coerces to 2 (not natively supported on POSIX)
        assert_eq!(stop_bits_from_wire("1.5"), Some(2));
        assert_eq!(stop_bits_from_wire("3"), None);
    }

    #[test]
    fn test_wait_for_regex_command() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"temp=23.5C");
        let resp = dispatch_command(
            r#"{"cmd": "wait_for_regex", "pattern": "temp=\\d+\\.\\d+", "timeout": 0.5}"#,
            &deps,
        );
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["match"], "temp=23.5");
    }

    #[test]
    fn test_wait_for_new_only_command_skips_matches_before_the_send() {
        // gh #328, over the socket protocol: a send moves the cursor, and
        // `wait_for`/`wait_for_regex` with `new_only` ignore matches before
        // it but still return the whole buffer. Without `new_only` they
        // match anywhere, as the CLI and the Python client expect.
        let deps = make_deps();
        deps.receive_buffer.feed(b"OK\r\n");
        deps.receive_buffer.note_send(); // as `send` does before writing
        for cmd in ["wait_for", "wait_for_regex"] {
            let req =
                serde_json::json!({"cmd": cmd, "pattern": "OK", "timeout": 0.1, "new_only": true});
            let v: serde_json::Value =
                serde_json::from_str(&dispatch_command(&req.to_string(), &deps)).unwrap();
            assert_eq!(v["error"], "timeout", "{cmd}: {v}");
            assert_eq!(v["buffer"], "OK\r\n", "{cmd}: {v}");

            let req = serde_json::json!({"cmd": cmd, "pattern": "OK", "timeout": 0.1});
            let v: serde_json::Value =
                serde_json::from_str(&dispatch_command(&req.to_string(), &deps)).unwrap();
            assert_eq!(v["ok"], true, "{cmd} without new_only: {v}");
        }
        deps.receive_buffer.feed(b"OK\r\n");
        let req = serde_json::json!({"cmd": "wait_for", "pattern": "OK", "timeout": 0.5, "new_only": true});
        let v: serde_json::Value =
            serde_json::from_str(&dispatch_command(&req.to_string(), &deps)).unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["buffer"], "OK\r\nOK\r\n", "{v}");
    }

    #[test]
    fn test_wait_for_new_only_can_start_later_but_not_earlier() {
        for cmd in ["wait_for", "wait_for_regex"] {
            let deps = make_deps();
            deps.receive_buffer.feed(b"OK\r\n");
            deps.receive_buffer.note_send();
            deps.receive_buffer.feed(b"OK\r\n");
            // A match moves where the next wait starts, so it comes last.
            for (not_before, from, matched) in [(5, 5, false), (0, 4, true)] {
                let args = serde_json::json!({
                    "pattern": "OK", "timeout": 0, "new_only": true, "not_before": not_before,
                });
                let v = run(&deps, cmd, args);
                assert_eq!(v["ok"], matched, "{cmd} {not_before}: {v}");
                assert_eq!(v["cursor"], from, "{cmd} {not_before}: {v}");
            }
        }
    }

    /// Run `cmd` with `args` added, and return the answer.
    fn run(deps: &ScriptDeps, cmd: &str, args: serde_json::Value) -> serde_json::Value {
        let mut req = args;
        req["cmd"] = cmd.into();
        serde_json::from_str(&dispatch_command(&req.to_string(), deps)).unwrap()
    }

    const WAITS: [&str; 2] = ["wait_for", "wait_for_regex"];

    fn since_send() -> serde_json::Value {
        serde_json::json!({"pattern": "OK", "timeout": 0.1, "since_send": true})
    }

    #[test]
    fn test_wait_since_send_ignores_an_old_answer() {
        // gh #408: the device answered once and then hung.
        let deps = make_deps();
        let (session, _) = crate::test_port::session(|_| {});
        *deps.session.lock().unwrap() = Some(session);
        deps.receive_buffer.feed(b"OK\r\n");
        for (send, data) in [("send", "AT\r"), ("send_hex", "41 54 0D")] {
            assert_eq!(
                run(&deps, send, serde_json::json!({"data": data}))["ok"],
                true
            );
            for wait in WAITS {
                let v = run(&deps, wait, since_send());
                assert_eq!(v["error"], "timeout", "{wait} after {send}: {v}");
            }
        }
    }

    #[test]
    fn test_a_client_send_counts_even_if_it_looks_like_a_terminals_answer() {
        // Someone asked for it, so what came before is old.
        let deps = make_deps();
        let (session, _) = crate::test_port::session(|_| {});
        *deps.session.lock().unwrap() = Some(session);
        for data in ["\x1b[24;80R", "\x1b[6n", "\x1bPhello\r", "\x1b]0;x\x07"] {
            let hex: Vec<_> = data.bytes().map(|b| format!("{b:02X}")).collect();
            for (send, data) in [("send", data), ("send_hex", &hex.join(" "))] {
                deps.receive_buffer.feed(b"OK\r\n");
                run(&deps, send, serde_json::json!({"data": data}));
                for option in ["since_send", "new_only"] {
                    let mut args = serde_json::json!({"pattern": "OK", "timeout": 0});
                    args[option] = true.into();
                    let v = run(&deps, "wait_for", args);
                    assert_eq!(v["error"], "timeout", "{option} after {send} {data:?}: {v}");
                }
            }
        }
    }

    #[test]
    fn test_a_terminals_answer_passed_on_by_direct_is_not_a_send() {
        let deps = make_deps();
        let (session, _) = crate::test_port::session(|_| {});
        *deps.session.lock().unwrap() = Some(session);
        deps.receive_buffer.feed(b"OK\r\n# \x1b[6n");
        for (hex, found) in [("1B 5B 32 34 3B 33 52", true), ("41", false)] {
            run(
                &deps,
                "send_hex",
                serde_json::json!({"data": hex, "typed": true}),
            );
            let v = run(&deps, "wait_for", since_send());
            assert_eq!(v["ok"] == true, found, "{hex}: {v}");
        }
    }

    #[test]
    fn test_wait_since_send_counts_an_answer_that_was_quicker_than_the_wait() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"OK\r\n");
        let buffer = deps.receive_buffer.clone();
        // Answers inside the write, before it returns.
        let (session, _) = crate::test_port::session(move |_| buffer.feed(b"temp 21\r\nOK\r\n"));
        *deps.session.lock().unwrap() = Some(session);
        let sent = run(&deps, "send", serde_json::json!({"data": "read\r"}));
        for wait in WAITS {
            // Twice: a match uses nothing up, so a second look finds it too.
            for _ in 0..2 {
                let v = run(&deps, wait, since_send());
                assert_eq!(v["ok"], true, "{wait}: {v}");
                assert_eq!(v["cursor"], sent["cursor"], "{wait}: {v}");
            }
        }
    }

    #[test]
    fn test_wait_since_send_before_any_send_looks_at_the_whole_buffer() {
        let deps = make_deps();
        deps.receive_buffer.feed(b"boot OK\r\n");
        for wait in WAITS {
            let v = run(&deps, wait, since_send());
            assert_eq!(v["ok"], true, "{wait}: {v}");
        }
    }

    #[test]
    fn test_wait_since_send_keeps_what_arrived_before_another_send() {
        // Someone types in the app while a client is waiting.
        let deps = Arc::new(make_deps());
        let waiting = deps.clone();
        let wait = std::thread::spawn(move || {
            let mut args = since_send();
            args["timeout"] = 5.into();
            args["pattern"] = "DONE".into();
            run(&waiting, "wait_for", args)
        });
        std::thread::sleep(Duration::from_millis(200));
        deps.receive_buffer.feed(b"DONE");
        deps.receive_buffer.note_send();
        assert_eq!(wait.join().unwrap()["ok"], true);
    }

    #[test]
    fn test_an_escaped_byte_reaches_the_port_and_the_records_unchanged() {
        // gh #409, from the command `bothwire send` and `serial_send` build.
        let deps = make_deps();
        let (session, sent) = crate::test_port::session(|_| {});
        *deps.session.lock().unwrap() = Some(session);
        let high: String = (0x80..=0xFF).map(|b| format!("\\x{b:02X}")).collect();
        let mut expected = Vec::new();
        for (text, bytes) in [
            (high.as_str(), (0x80..=0xFF).collect::<Vec<u8>>()),
            ("é\\xC6\\r", b"\xC3\xA9\xC6\r".to_vec()),
            ("é", b"\xC3\xA9".to_vec()),
        ] {
            let command = crate::escapes::send_command(text).to_string();
            let v: serde_json::Value =
                serde_json::from_str(&dispatch_command(&command, &deps)).unwrap();
            assert_eq!(v["ok"], true, "{v}");
            expected.extend(bytes);
        }
        assert_eq!(*sent.lock().unwrap(), expected);
        let info = run(&deps, "session_info", serde_json::json!({}));
        assert_eq!(info["bytes_sent"], expected.len());
        let mut hex = deps.hex_store.lock().unwrap();
        hex.flush_pending();
        let shown: Vec<u8> = hex.entries().iter().flat_map(|e| e.bytes.clone()).collect();
        assert_eq!(shown, expected);
    }

    // ── log_start / log_stop Tests ────────────────────────────────────

    #[test]
    fn test_log_start_requires_path() {
        let deps = make_deps();
        let resp = dispatch_command(r#"{"cmd": "log_start"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("path"));
    }

    #[test]
    fn test_log_start_and_stop_raw() {
        let deps = make_deps();
        let log_path = std::env::temp_dir()
            .join(format!(
                "bothwire-test-log-start-{}-{}.log",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .to_string_lossy()
            .to_string();

        // Build via serde_json so the path is correctly escaped — Windows temp
        // paths contain backslashes that would break a hand-built JSON string.
        let cmd = serde_json::json!({"cmd": "log_start", "path": log_path}).to_string();
        let resp = dispatch_command(&cmd, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(deps.logger.lock().unwrap().is_active());

        // Feed a byte through the logger directly (the server path fills this
        // in from the serial reader in real use).
        deps.logger.lock().unwrap().log(b"hello");

        let resp2 = dispatch_command(r#"{"cmd": "log_stop"}"#, &deps);
        let v2: serde_json::Value = serde_json::from_str(&resp2).unwrap();
        assert_eq!(v2["ok"], true);
        assert!(!deps.logger.lock().unwrap().is_active());

        let contents = std::fs::read(&log_path).unwrap();
        assert_eq!(contents, b"hello");
        let _ = std::fs::remove_file(&log_path);
    }

    #[test]
    fn test_log_start_timestamped_flag() {
        let deps = make_deps();
        let log_path = std::env::temp_dir()
            .join(format!(
                "bothwire-test-log-ts-{}-{}.log",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .to_string_lossy()
            .to_string();

        let cmd = serde_json::json!({"cmd": "log_start", "path": log_path, "timestamped": true})
            .to_string();
        let resp = dispatch_command(&cmd, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);

        let resp2 = dispatch_command(r#"{"cmd": "log_stop"}"#, &deps);
        let v2: serde_json::Value = serde_json::from_str(&resp2).unwrap();
        assert_eq!(v2["ok"], true);

        // Timestamped format writes header + footer
        let contents = std::fs::read_to_string(&log_path).unwrap();
        assert!(contents.contains("--- Session log started at"));
        assert!(contents.contains("--- Session log ended at"));
        let _ = std::fs::remove_file(&log_path);
    }

    #[test]
    fn test_log_stop_idempotent_without_start() {
        let deps = make_deps();
        // Calling stop when not started should not be an error.
        let resp = dispatch_command(r#"{"cmd": "log_stop"}"#, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert!(!deps.logger.lock().unwrap().is_active());

        // Calling twice in a row is likewise fine.
        let resp2 = dispatch_command(r#"{"cmd": "log_stop"}"#, &deps);
        let v2: serde_json::Value = serde_json::from_str(&resp2).unwrap();
        assert_eq!(v2["ok"], true);
    }

    #[test]
    fn test_log_start_invalid_path() {
        let deps = make_deps();
        // A path inside a non-existent parent dir should fail start().
        let cmd = r#"{"cmd": "log_start", "path": "/this/surely/does/not/exist/bothwire.log"}"#;
        let resp = dispatch_command(cmd, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(!deps.logger.lock().unwrap().is_active());
    }

    // ── Python Client Compatibility Test ──────────────────────────────

    #[test]
    fn test_python_client_compatibility() {
        let socket_path = ipc::socket_path(&format!("test-compat-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);

        let receive_buffer = Arc::new(ReceiveBuffer::new());
        receive_buffer.feed(b"some serial data");

        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer,
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        });

        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        // Connect like the Python client does
        let stream = LocalStream::connect(&socket_path).expect("connect to socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (reader_half, mut writer) = stream.into_split().expect("split");
        let mut reader = BufReader::new(reader_half);

        // Test session_info — the most common first command
        let cmd = r#"{"cmd": "session_info"}"#;
        writer.write_all(format!("{}\n", cmd).as_bytes()).unwrap();

        let mut response = String::new();
        reader.read_line(&mut response).unwrap();

        let v: serde_json::Value = serde_json::from_str(response.trim()).unwrap();
        assert_eq!(v["ok"], true);
        // The Python client checks these fields:
        assert!(v.get("connected").is_some());
        assert!(v.get("bytes_sent").is_some());
        assert!(v.get("bytes_received").is_some());

        // Test get_buffer — verify Python client expected format
        let cmd2 = r#"{"cmd": "get_buffer", "clear": false}"#;
        writer.write_all(format!("{}\n", cmd2).as_bytes()).unwrap();

        let mut response2 = String::new();
        reader.read_line(&mut response2).unwrap();

        let v2: serde_json::Value = serde_json::from_str(response2.trim()).unwrap();
        assert_eq!(v2["ok"], true);
        assert_eq!(v2["buffer"], "some serial data");

        // Test log command
        let cmd3 = r#"{"cmd": "log", "message": "test", "level": "info"}"#;
        writer.write_all(format!("{}\n", cmd3).as_bytes()).unwrap();

        let mut response3 = String::new();
        reader.read_line(&mut response3).unwrap();

        let v3: serde_json::Value = serde_json::from_str(response3.trim()).unwrap();
        assert_eq!(v3["ok"], true);

        // Clean up — disconnect the client (both halves) before stopping so
        // the server's inline reader returns. Windows named pipes have no read
        // timeout to poll the stop flag, so an open client would otherwise wedge
        // server.stop() on the listener-thread join.
        drop(reader);
        drop(writer);
        server.stop();
    }

    /// gh #457: `send()` used to return as if the text had gone out. Run as
    /// `bothwire script run` and `batch` do it, which go by the exit code.
    #[test]
    fn test_a_python_script_ends_when_the_session_refuses_a_command() {
        if crate::scripts::resolve_python().is_none() {
            eprintln!("skipping: no Python interpreter on PATH");
            return;
        }
        let socket_path = ipc::socket_path(&format!("test-refuse-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);
        let deps = make_arc_deps();
        deps.receive_buffer.feed(b"partial");
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("refused.py");
        let package = concat!(env!("CARGO_MANIFEST_DIR"), "/../../python");
        std::fs::write(
            &script,
            format!(
                r#"
import sys
sys.dont_write_bytecode = True
sys.path.insert(0, {package:?})
from bothwire import Bothwire, BothwireError, TimeoutError
ser = Bothwire()
try:
    ser.wait_for("OK", timeout=0.1)
except TimeoutError as e:
    print("timeout:", e.buffer)
try:
    ser.wait_for_regex("(", timeout=0.1)
except BothwireError as e:
    print("regex:", type(e).__name__)
ser.send_bytes(b"AT")
print("went on")
"#
            ),
        )
        .unwrap();

        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let lines_cb = lines.clone();
        let exit_code = crate::scripts::execute_script(&script, &socket_path, move |ev| {
            use crate::scripts::ScriptEvent::{Stderr, Stdout};
            let (Stdout(line) | Stderr(line)) = ev;
            lines_cb.lock().unwrap().push(line);
        });
        server.stop();

        let lines = lines.lock().unwrap();
        let has = |text: &str| lines.iter().any(|l| l == text);
        assert_eq!(exit_code, 1, "{lines:?}");
        assert!(has("timeout: partial"), "{lines:?}");
        assert!(has("regex: BothwireError"), "{lines:?}");
        assert!(
            has("bothwire.client.BothwireError: No serial connection"),
            "{lines:?}"
        );
        assert!(!has("went on"), "{lines:?}");
    }

    // ── Concurrency / pause-gate tests (gh #171) ──────────────────────

    #[test]
    fn test_is_pause_exempt_covers_readonly_commands() {
        for cmd in [
            "log",
            "session_info",
            "modem_status",
            "read",
            "hex_dump",
            "decoder_list",
            "config_get",
        ] {
            assert!(is_pause_exempt(cmd), "{} should bypass the pause gate", cmd);
        }
        for cmd in [
            "send",
            "send_hex",
            "wait_for",
            "sleep",
            "set_dtr",
            "breakpoint",
        ] {
            assert!(!is_pause_exempt(cmd), "{} should be pause-gated", cmd);
        }
    }

    #[test]
    fn test_paused_session_still_answers_session_info() {
        // A paused run must still answer a read-only liveness probe (gh #171):
        // session_info bypasses the gate; a mutating command stays blocked.
        let deps = Arc::new(make_deps());
        deps.step_gate.pause();

        // session_info returns promptly even while paused.
        let deps_a = deps.clone();
        let probe =
            std::thread::spawn(move || dispatch_command(r#"{"cmd":"session_info"}"#, &deps_a));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !probe.is_finished() {
            if std::time::Instant::now() > deadline {
                panic!("session_info blocked on a paused gate");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let v: serde_json::Value = serde_json::from_str(&probe.join().unwrap()).unwrap();
        assert_eq!(v["ok"], true);

        // A mutating command (sleep) blocks until the run resumes.
        let deps_b = deps.clone();
        let gated =
            std::thread::spawn(move || dispatch_command(r#"{"cmd":"sleep","seconds":0}"#, &deps_b));
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            !gated.is_finished(),
            "a gated command must block while the run is paused"
        );
        deps.step_gate.resume();
        let vg: serde_json::Value = serde_json::from_str(&gated.join().unwrap()).unwrap();
        assert_eq!(vg["ok"], true);
    }

    #[test]
    fn test_concurrent_clients_probe_during_long_wait_for() {
        // A long `wait_for` on one connection must not block a status probe on
        // another — the per-client-thread fix (gh #171). On the old inline
        // handler, client B's session_info would queue behind A's 2 s wait_for.
        let socket_path = ipc::socket_path(&format!("test-concurrent-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);
        server.start(make_arc_deps());
        std::thread::sleep(Duration::from_millis(200));

        // Client A: a wait_for that never matches, blocking its handler ~2 s.
        let path_a = socket_path.clone();
        let client_a = std::thread::spawn(move || {
            let stream = LocalStream::connect(&path_a).expect("connect A");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (r, mut w) = stream.into_split().expect("split A");
            let mut reader = BufReader::new(r);
            w.write_all(b"{\"cmd\":\"wait_for\",\"pattern\":\"NEVERMATCH\",\"timeout\":2.0}\n")
                .unwrap();
            let mut resp = String::new();
            let _ = reader.read_line(&mut resp);
        });

        // Let A connect and enter its wait_for.
        std::thread::sleep(Duration::from_millis(300));

        // Client B: session_info must return well before A's wait_for finishes.
        let start = std::time::Instant::now();
        let stream = LocalStream::connect(&socket_path).expect("connect B");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (r, mut w) = stream.into_split().expect("split B");
        let mut reader = BufReader::new(r);
        w.write_all(b"{\"cmd\":\"session_info\"}\n").unwrap();
        let mut resp = String::new();
        reader.read_line(&mut resp).unwrap();
        let elapsed = start.elapsed();

        let v: serde_json::Value = serde_json::from_str(resp.trim()).unwrap();
        assert_eq!(v["ok"], true);
        assert!(
            elapsed < Duration::from_millis(1500),
            "session_info took {:?} — it was serialized behind the wait_for",
            elapsed
        );

        drop(reader);
        drop(w);
        let _ = client_a.join();
        server.stop();
    }

    // ── Subscribe / Unsubscribe Tests ─────────────────────────────────

    /// End-to-end over a real socket: a client that issues a real command is
    /// counted, and detaching releases it (gh #182). The unit tests above drive
    /// `emit_client_count` directly; this one proves the handler is wired to it.
    ///
    /// Counting is deliberately *lazy* (gh #186) — see the ping-only test
    /// below — so the command, not the connect, is what marks the attach.
    #[test]
    fn test_accept_loop_tracks_attached_clients() {
        let socket_path = ipc::socket_path(&format!("test-clients-{}", std::process::id()));
        let events: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = events.clone();

        let mut deps = make_arc_deps();
        {
            let d = Arc::get_mut(&mut deps).expect("sole owner before start");
            d.event_sink = Arc::new(move |name, payload| {
                if name == "session-clients-changed" {
                    events_cb
                        .lock()
                        .unwrap()
                        .push(payload["clientCount"].as_u64().unwrap());
                }
            });
        }
        let attached = deps.attached_clients.clone();

        let mut server = ScriptServer::with_path(&socket_path);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        {
            let mut stream = LocalStream::connect(&socket_path).expect("connect");
            stream
                .write_all(b"{\"cmd\":\"session_info\"}\n")
                .expect("write command");
            // Give the handler thread a moment to register the attach.
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(
                attached.load(Ordering::SeqCst),
                1,
                "a client issuing commands should be counted"
            );
            drop(stream);
        }
        // Poll rather than sleep-and-assert: a dropped client is noticed when
        // the peer's read returns, and on Windows a named pipe takes
        // noticeably longer to signal that than a Unix socket — a fixed 300 ms
        // made this flaky on Windows CI.
        let detached = (0..60).any(|_| {
            if attached.load(Ordering::SeqCst) == 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
            false
        });
        assert!(
            detached,
            "counter should return to zero after disconnect, was {}",
            attached.load(Ordering::SeqCst)
        );

        let seen = events.lock().unwrap().clone();
        assert_eq!(seen, vec![1, 0], "expected attach then detach events");

        server.stop();
        let _ = std::fs::remove_file(&socket_path);
    }

    /// A discovery probe must not read as a driving client (gh #186).
    ///
    /// Session discovery polls every live socket on an interval; if a probe
    /// counted, the GUI's "driven by an outside client" indicator (gh #182)
    /// would be lit permanently and mean nothing.
    #[test]
    fn test_ping_only_client_is_not_counted_as_a_driver() {
        let socket_path = ipc::socket_path(&format!("test-ping-{}", std::process::id()));
        let events: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = events.clone();

        let mut deps = make_arc_deps();
        {
            let d = Arc::get_mut(&mut deps).expect("sole owner before start");
            d.event_sink = Arc::new(move |name, payload| {
                if name == "session-clients-changed" {
                    events_cb
                        .lock()
                        .unwrap()
                        .push(payload["clientCount"].as_u64().unwrap());
                }
            });
        }
        let attached = deps.attached_clients.clone();

        let mut server = ScriptServer::with_path(&socket_path);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        {
            let mut stream = LocalStream::connect(&socket_path).expect("connect");
            stream
                .write_all(b"{\"cmd\":\"ping\"}\n")
                .expect("write ping");
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
            let (reader, _writer) = stream.into_split().expect("split");
            let mut line = String::new();
            BufReader::new(reader)
                .read_line(&mut line)
                .expect("read ping response");
            let resp: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(resp["ok"], true);
            // The probe answers with the same shape as `session_info`, and does
            // not count itself among the clients it reports.
            assert_eq!(resp["clients"], 0);
            assert_eq!(resp["host"], "gui");

            assert_eq!(
                attached.load(Ordering::SeqCst),
                0,
                "a ping-only client must not be counted"
            );
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            events.lock().unwrap().is_empty(),
            "a probe must not emit attach/detach events"
        );

        server.stop();
        let _ = std::fs::remove_file(&socket_path);
    }

    // ── Client identity + activity log (gh #221) ─────────────────────────

    /// The count told you *someone* was there; the roster tells you who.
    #[test]
    fn test_client_hello_names_the_connection_in_the_snapshot() {
        let socket_path = ipc::socket_path(&format!("test-hello-{}", std::process::id()));
        let deps = make_arc_deps();
        let activity = deps.activity.clone();

        let mut server = ScriptServer::with_path(&socket_path);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        let mut stream = LocalStream::connect(&socket_path).expect("connect");
        stream
            .write_all(
                b"{\"cmd\":\"client_hello\",\"name\":\"bothwire-mcp\",\"kind\":\"mcp\",\"pid\":8421}\n",
            )
            .unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
        let (reader, mut writer) = stream.into_split().expect("split");
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        reader.read_line(&mut line).expect("hello response");
        let resp: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["client"]["name"], "bothwire-mcp");

        // …and `session_info` now carries the roster, not just a number.
        writer.write_all(b"{\"cmd\":\"session_info\"}\n").unwrap();
        let mut info_line = String::new();
        reader.read_line(&mut info_line).expect("session_info");
        let info: serde_json::Value = serde_json::from_str(info_line.trim()).unwrap();
        assert_eq!(info["client_list"][0]["name"], "bothwire-mcp");
        assert_eq!(info["client_list"][0]["pid"], 8421);

        // The write is in the log, attributed.
        writer
            .write_all(b"{\"cmd\":\"send\",\"data\":\"AT\"}\n")
            .unwrap();
        let mut send_line = String::new();
        reader.read_line(&mut send_line).ok();
        let entries = activity.entries(20);
        let send = entries.iter().find(|e| e.action == "send").expect("logged");
        assert_eq!(send.client, "bothwire-mcp (pid 8421)");
        // No serial port in this fixture, so the send failed — and the log says
        // so, with the session's own reason rather than a byte count.
        assert!(!send.ok);
        assert_eq!(send.detail.as_deref(), Some("No serial connection"));

        server.stop();
        let _ = std::fs::remove_file(&socket_path);
    }

    /// Introducing yourself *is* declaring you're a client, so a connection
    /// that has only probed so far gets promoted rather than refused — a probe
    /// stays anonymous only for as long as it says nothing but `ping`.
    #[test]
    fn test_hello_after_a_ping_promotes_the_connection() {
        let socket_path = ipc::socket_path(&format!("test-hello-probe-{}", std::process::id()));
        let deps = make_arc_deps();
        let attached = deps.attached_clients.clone();
        let activity = deps.activity.clone();
        let mut server = ScriptServer::with_path(&socket_path);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        let mut stream = LocalStream::connect(&socket_path).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
        stream.write_all(b"{\"cmd\":\"ping\"}\n").unwrap();
        let (reader, mut writer) = stream.into_split().expect("split");
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            attached.load(Ordering::SeqCst),
            0,
            "a probe is not a client"
        );

        writer
            .write_all(b"{\"cmd\":\"client_hello\",\"name\":\"bothwire\",\"kind\":\"cli\"}\n")
            .unwrap();
        let mut hello = String::new();
        reader.read_line(&mut hello).unwrap();
        let resp: serde_json::Value = serde_json::from_str(hello.trim()).unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["client"]["name"], "bothwire");
        assert_eq!(attached.load(Ordering::SeqCst), 1, "now it is one");
        assert_eq!(activity.clients()[0].kind.as_deref(), Some("cli"));

        server.stop();
        let _ = std::fs::remove_file(&socket_path);
    }

    /// The log is fetchable, so a window opened later isn't blind.
    #[test]
    fn test_activity_log_command_returns_recent_entries() {
        let socket_path = ipc::socket_path(&format!("test-activity-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);
        server.start(make_arc_deps());
        std::thread::sleep(Duration::from_millis(200));

        let mut stream = LocalStream::connect(&socket_path).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
        stream.write_all(b"{\"cmd\":\"send_break\"}\n").unwrap();
        let (reader, mut writer) = stream.into_split().expect("split");
        let mut reader = BufReader::new(reader);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();

        writer.write_all(b"{\"cmd\":\"activity_log\"}\n").unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let resp: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        let actions: Vec<&str> = resp["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].as_str().unwrap())
            .collect();
        assert!(actions.contains(&"attach"), "{actions:?}");
        assert!(actions.contains(&"send_break"), "{actions:?}");
        assert!(!actions.contains(&"activity_log"), "reads aren't logged");

        server.stop();
        let _ = std::fs::remove_file(&socket_path);
    }

    /// Reading the log is an observation, not a use of the session — polling
    /// it must not light the "driven by an outside client" indicator either.
    #[test]
    fn test_probe_commands_do_not_count_as_clients() {
        assert!(is_probe_command("ping"));
        assert!(is_probe_command("activity_log"));
        assert!(!is_probe_command("client_hello"));
        assert!(!is_probe_command("send"));
        assert!(!is_probe_command("session_info"));
    }

    /// `ping` answers while a run is paused — it is the liveness probe, so it
    /// must never sit behind the pause gate (gh #171 semantics, gh #186 user).
    #[test]
    fn test_ping_is_pause_exempt() {
        assert!(is_pause_exempt("ping"));
    }

    // ── Graceful shutdown (gh #220) ──────────────────────────────────────

    /// The whole point: end a session by asking, not by signalling its pid.
    #[test]
    fn test_shutdown_invokes_the_owners_hook() {
        let called = Arc::new(AtomicBool::new(false));
        let flag = called.clone();
        let mut deps = make_deps();
        deps.shutdown = Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        });

        let resp: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd":"shutdown"}"#, &deps)).unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["shutdown"], true);
        assert!(called.load(Ordering::SeqCst), "the hook must actually run");
    }

    /// An owner that can't shut down says so, rather than reporting success and
    /// leaving the caller to wonder why the session is still there.
    #[test]
    fn test_shutdown_surfaces_the_owners_refusal() {
        let deps = make_deps(); // default hook: no_shutdown()
        let resp: serde_json::Value =
            serde_json::from_str(&dispatch_command(r#"{"cmd":"shutdown"}"#, &deps)).unwrap();
        assert_eq!(resp["ok"], false);
        assert!(
            resp["error"].as_str().unwrap().contains("does not support"),
            "{resp}"
        );
    }

    /// A paused run holds the session deliberately; ending it out from under a
    /// debugging session would be worse than making the caller resume first.
    #[test]
    fn test_shutdown_is_not_pause_exempt() {
        assert!(!is_pause_exempt("shutdown"));
    }

    fn make_arc_deps() -> Arc<ScriptDeps> {
        Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: no_shutdown(),
            host_pid: None,
            activity: Arc::new(crate::activity::ActivityLog::new()),
            attached_clients: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Connect a local-socket pair for in-process testing of subscribe
    /// handlers without needing a full ScriptServer. Returns the full-duplex
    /// client end (readable, supports `set_read_timeout`) and what the handlers
    /// write to.
    fn unix_pair() -> (LocalStream, ClientWriter) {
        let (client, server) = LocalStream::pair().expect("LocalStream::pair");
        let (_server_reader, server_writer) = server.into_split().expect("split");
        (client, ClientWriter::start(Arc::new(server_writer)))
    }

    #[test]
    fn test_subscribe_missing_channels() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value = serde_json::from_str(r#"{"cmd":"subscribe"}"#).unwrap();
        let resp = handle_subscribe(&parsed, &deps, &out.events(), &subs);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("channels"));
    }

    #[test]
    fn test_subscribe_empty_array() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":[]}"#).unwrap();
        let resp = handle_subscribe(&parsed, &deps, &out.events(), &subs);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn test_subscribe_invalid_channel() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["bogus"]}"#).unwrap();
        let resp = handle_subscribe(&parsed, &deps, &out.events(), &subs);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("Invalid"));
    }

    #[test]
    fn test_subscribe_all_channels_registers_observers() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["hex","decoder","rx"]}"#)
                .unwrap();
        let resp = handle_subscribe(&parsed, &deps, &out.events(), &subs);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);
        let subscribed = v["subscribed"].as_array().unwrap();
        // Returned in sorted order.
        assert_eq!(subscribed[0], "decoder");
        assert_eq!(subscribed[1], "hex");
        assert_eq!(subscribed[2], "rx");

        // Verify observers are registered.
        assert_eq!(
            deps.hex_store.lock().unwrap().lines_flushed_observers.len(),
            1
        );
        assert_eq!(
            deps.decoder_engine
                .lock()
                .unwrap()
                .messages_decoded_observers
                .len(),
            1
        );
        assert_eq!(deps.rx_observers.len(), 1);
    }

    #[test]
    fn test_unsubscribe_removes_observers() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["hex","decoder","rx"]}"#)
                .unwrap();
        let _ = handle_subscribe(&parsed, &deps, &out.events(), &subs);

        teardown_subscriptions(&subs, &deps);

        assert_eq!(
            deps.hex_store.lock().unwrap().lines_flushed_observers.len(),
            0
        );
        assert_eq!(
            deps.decoder_engine
                .lock()
                .unwrap()
                .messages_decoded_observers
                .len(),
            0
        );
        assert_eq!(deps.rx_observers.len(), 0);
    }

    #[test]
    fn test_subscribe_replaces_previous_subscription() {
        let deps = make_arc_deps();
        let (_client, out) = unix_pair();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        // Subscribe to all three
        let p1: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["hex","decoder","rx"]}"#)
                .unwrap();
        let _ = handle_subscribe(&p1, &deps, &out.events(), &subs);
        assert_eq!(
            deps.hex_store.lock().unwrap().lines_flushed_observers.len(),
            1
        );

        // Re-subscribe to just hex — should tear down the decoder/rx subscriptions.
        let p2: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["hex"]}"#).unwrap();
        let resp = handle_subscribe(&p2, &deps, &out.events(), &subs);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], true);

        assert_eq!(
            deps.hex_store.lock().unwrap().lines_flushed_observers.len(),
            1
        );
        assert_eq!(
            deps.decoder_engine
                .lock()
                .unwrap()
                .messages_decoded_observers
                .len(),
            0
        );
        assert_eq!(deps.rx_observers.len(), 0);
    }

    #[test]
    fn test_subscribed_client_receives_hex_event() {
        // Register a hex subscription then simulate RX data into the hex store
        // and verify an event line is written to the client side of the socket pair.
        let deps = make_arc_deps();
        let (client_side, out) = unix_pair();
        client_side
            .set_read_timeout(Some(Duration::from_secs(1)))
            .ok();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["hex"]}"#).unwrap();
        let _ = handle_subscribe(&parsed, &deps, &out.events(), &subs);

        // Simulate 16 bytes of RX data — this should produce one hex line and
        // dispatch to our observer, which writes to the server_side socket.
        deps.hex_store.lock().unwrap().append_rx(&[0x41u8; 16]);

        let mut reader = BufReader::new(client_side);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read event line");

        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["event"], "hex");
        assert_eq!(v["data"]["direction"], "RX");
        assert!(v["data"]["hex"].as_str().unwrap().contains("41"));
    }

    #[test]
    fn test_subscribed_client_receives_rx_event() {
        let deps = make_arc_deps();
        let (client_side, out) = unix_pair();
        client_side
            .set_read_timeout(Some(Duration::from_secs(1)))
            .ok();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["rx"]}"#).unwrap();
        let _ = handle_subscribe(&parsed, &deps, &out.events(), &subs);

        deps.rx_observers.dispatch(b"hello\r\n");

        let mut reader = BufReader::new(client_side);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read event line");

        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["event"], "rx");
        assert_eq!(v["data"]["text"], "hello\r\n");
        assert_eq!(v["data"]["length"], 7);
    }

    /// gh #433
    #[test]
    fn test_subscribed_client_receives_script_log_event() {
        let deps = make_arc_deps();
        let (client_side, out) = unix_pair();
        client_side
            .set_read_timeout(Some(Duration::from_secs(1)))
            .ok();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        let parsed = serde_json::json!({"cmd": "subscribe", "channels": ["script-log"]});
        let _ = handle_subscribe(&parsed, &deps, &out.events(), &subs);
        dispatch_command(r#"{"cmd":"log","message":"25 °C","level":"pass"}"#, &deps);

        let mut line = String::new();
        BufReader::new(client_side)
            .read_line(&mut line)
            .expect("read event line");
        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["event"], "script-log");
        assert_eq!(v["data"]["level"], "pass");
        assert_eq!(v["data"]["text"], "25 °C");

        teardown_subscriptions(&subs, &deps);
        assert!(deps.script_log_observers.is_empty());
    }

    #[test]
    fn test_subscribed_client_receives_decoder_event() {
        let deps = make_arc_deps();
        let (client_side, out) = unix_pair();
        client_side
            .set_read_timeout(Some(Duration::from_secs(1)))
            .ok();
        let subs = Arc::new(Mutex::new(ClientSubscriptions::default()));

        // Enable AT decoder so `process("OK\r\n")` produces a message.
        deps.decoder_engine.lock().unwrap().enable("at-commands");

        let parsed: serde_json::Value =
            serde_json::from_str(r#"{"cmd":"subscribe","channels":["decoder"]}"#).unwrap();
        let _ = handle_subscribe(&parsed, &deps, &out.events(), &subs);

        deps.decoder_engine
            .lock()
            .unwrap()
            .process(b"OK\r\n", Direction::Rx);

        let mut reader = BufReader::new(client_side);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read event line");

        let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["event"], "decoder");
        assert!(v["data"]["summary"].as_str().unwrap().contains("OK"));
    }

    #[test]
    fn test_rx_observers_register_and_remove() {
        let obs = RxObservers::new();
        let counter = Arc::new(Mutex::new(0u32));
        let c = counter.clone();
        let token = obs.register(Box::new(move |_| {
            *c.lock().unwrap() += 1;
        }));
        obs.dispatch(b"x");
        obs.dispatch(b"y");
        assert_eq!(*counter.lock().unwrap(), 2);
        obs.remove(&token);
        obs.dispatch(b"z");
        assert_eq!(*counter.lock().unwrap(), 2);
        assert_eq!(obs.len(), 0);
    }

    // ── Subscribe via live socket (end-to-end) ────────────────────────

    #[test]
    fn test_subscribe_via_live_socket() {
        let socket_path = ipc::socket_path(&format!("test-subscribe-{}", std::process::id()));
        let mut server = ScriptServer::with_path(&socket_path);
        let deps = make_arc_deps();
        let deps_clone = deps.clone();
        server.start(deps_clone);
        std::thread::sleep(Duration::from_millis(200));

        let stream = LocalStream::connect(&socket_path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (reader_half, mut writer) = stream.into_split().expect("split");
        let mut reader = BufReader::new(reader_half);

        // Send subscribe
        writer
            .write_all(b"{\"cmd\":\"subscribe\",\"channels\":[\"hex\"]}\n")
            .unwrap();
        writer.flush().unwrap();

        let mut resp_line = String::new();
        reader.read_line(&mut resp_line).expect("response");
        let v: serde_json::Value = serde_json::from_str(resp_line.trim()).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v.get("subscribed").is_some());

        // Feed hex data — should produce one event line.
        deps.hex_store.lock().unwrap().append_rx(&[0x58u8; 16]);

        let mut event_line = String::new();
        reader.read_line(&mut event_line).expect("event");
        let ev: serde_json::Value = serde_json::from_str(event_line.trim()).unwrap();
        assert_eq!(ev["event"], "hex");

        // Send unsubscribe
        writer.write_all(b"{\"cmd\":\"unsubscribe\"}\n").unwrap();
        writer.flush().unwrap();

        let mut resp2 = String::new();
        reader.read_line(&mut resp2).expect("unsubscribe response");
        let v2: serde_json::Value = serde_json::from_str(resp2.trim()).unwrap();
        assert_eq!(v2["ok"], true);

        // After unsubscribe the observers should be gone.
        assert_eq!(
            deps.hex_store.lock().unwrap().lines_flushed_observers.len(),
            0
        );

        // Disconnect the client before stopping — see note in
        // test_python_client_compatibility (Windows has no socket read timeout).
        drop(writer);
        drop(reader);
        server.stop();
    }

    // ── A client that does not read (gh #456) ─────────────────────────

    /// A connection to a running server that reads only when a test does.
    struct SlowClient {
        reader: BufReader<ipc::LocalReader>,
        writer: LocalWriter,
    }

    impl SlowClient {
        fn connect(path: &str) -> Self {
            let (reader, writer) = LocalStream::connect(path).unwrap().into_split().unwrap();
            Self {
                reader: BufReader::new(reader),
                writer,
            }
        }

        fn send(&mut self, command: serde_json::Value) {
            self.writer
                .write_all(format!("{command}\n").as_bytes())
                .unwrap();
        }

        fn next(&mut self) -> serde_json::Value {
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
        }

        fn subscribe(&mut self, channels: &[&str]) {
            self.send(serde_json::json!({"cmd": "subscribe", "channels": channels}));
            assert_eq!(self.next()["ok"], true);
        }

        /// Reads up to the next answer. Returns how many events came before it,
        /// and how many the session says it left out.
        fn events_before_answer(&mut self) -> (u64, u64) {
            let (mut events, mut dropped) = (0, 0);
            loop {
                let line = self.next();
                match line["event"].as_str() {
                    None => return (events, dropped),
                    Some("dropped") => dropped += line["data"]["count"].as_u64().unwrap(),
                    Some(_) => events += 1,
                }
            }
        }
    }

    fn live_server(name: &str) -> (ScriptServer, String, Arc<ScriptDeps>) {
        let path = ipc::socket_path(&format!("test-{name}-{}", std::process::id()));
        let deps = make_arc_deps();
        let mut server = ScriptServer::with_path(&path);
        server.start(deps.clone());
        (server, path, deps)
    }

    /// Runs `work` as the session's own thread would, and fails if it is held up.
    fn not_held_up(
        deps: &Arc<ScriptDeps>,
        work: impl Fn(&ScriptDeps) -> u64 + Send + 'static,
    ) -> u64 {
        let (done, finished) = std::sync::mpsc::channel();
        let deps = deps.clone();
        std::thread::spawn(move || done.send(work(&deps)));
        finished
            .recv_timeout(Duration::from_secs(60))
            .expect("a client that does not read held up the session")
    }

    /// `feed` makes more events than can wait for a client, and returns how many.
    fn check_a_client_that_does_not_read(
        channel: &str,
        feed: impl Fn(&ScriptDeps) -> u64 + Send + 'static,
    ) {
        let (mut server, path, deps) = live_server(&format!("stopped-{channel}"));
        deps.decoder_engine.lock().unwrap().enable("at-commands");
        let mut stopped = SlowClient::connect(&path);
        stopped.subscribe(&[channel]);

        let made = not_held_up(&deps, feed);

        // Another client is served as before.
        let mut other = SlowClient::connect(&path);
        other.send(serde_json::json!({"cmd": "session_info"}));
        assert_eq!(other.next()["ok"], true);

        // When it reads again, it learns how much it missed, and its own answer
        // comes after what happened before.
        stopped.send(serde_json::json!({"cmd": "session_info"}));
        let (events, dropped) = stopped.events_before_answer();
        assert!(
            events > 0 && dropped > 0,
            "{events} events, {dropped} dropped"
        );
        assert_eq!(events + dropped, made);

        // From then on it misses nothing.
        deps.script_log_observers
            .dispatch(b"{\"event\":\"script-log\"}");
        deps.hex_store.lock().unwrap().append_rx(&[0x41; 16]);
        deps.decoder_engine
            .lock()
            .unwrap()
            .process(b"OK\r\n", Direction::Rx);
        deps.rx_observers.dispatch(b"OK");
        stopped.send(serde_json::json!({"cmd": "session_info"}));
        assert_eq!(stopped.events_before_answer(), (1, 0));

        drop((stopped, other));
        server.stop();
    }

    #[test]
    fn test_a_client_that_does_not_read_hex_misses_events() {
        check_a_client_that_does_not_read("hex", |deps| {
            for _ in 0..150 {
                let mut store = deps.hex_store.lock().unwrap();
                store.append_rx(&[0x41; 16 * 1000]);
            }
            150_000
        });
    }

    #[test]
    fn test_a_client_that_does_not_read_decoder_misses_events() {
        check_a_client_that_does_not_read("decoder", |deps| {
            let lines = b"OK\r\n".repeat(1000);
            let mut engine = deps.decoder_engine.lock().unwrap();
            (0..150)
                .map(|_| engine.process(&lines, Direction::Rx).len() as u64)
                .sum()
        });
    }

    #[test]
    fn test_a_client_that_does_not_read_rx_misses_events() {
        check_a_client_that_does_not_read("rx", |deps| {
            for _ in 0..400 {
                deps.rx_observers.dispatch(&[0x41; 32 * 1024]);
            }
            400
        });
    }

    #[test]
    fn test_a_client_that_does_not_read_script_log_misses_events() {
        check_a_client_that_does_not_read("script-log", |deps| {
            let log = serde_json::json!({"cmd": "log", "message": "x".repeat(100_000)}).to_string();
            for _ in 0..400 {
                dispatch_command(&log, deps);
            }
            400
        });
    }

    /// Closing the session ends what serves a client, also when it does not read.
    #[test]
    fn test_stopping_the_server_lets_go_of_a_client_that_does_not_read() {
        let (mut server, path, deps) = live_server("stop-stopped");
        let mut stopped = SlowClient::connect(&path);
        stopped.subscribe(&["rx"]);
        not_held_up(&deps, |deps| {
            for _ in 0..100 {
                deps.rx_observers.dispatch(&[0x41; 32 * 1024]);
            }
            0
        });
        stopped.send(serde_json::json!({"cmd": "session_info"}));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(deps.attached_clients.load(Ordering::SeqCst), 1);

        server.stop();
        let end = Instant::now() + Duration::from_secs(20);
        while deps.attached_clients.load(Ordering::SeqCst) > 0 {
            assert!(Instant::now() < end, "still attached");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(deps.rx_observers.is_empty());
        drop(stopped);
    }

    /// `bothwire direct` ends with its session. What a client has yet to read must
    /// not get lost with it.
    #[test]
    fn test_finishing_waits_for_a_client_that_is_behind() {
        let (mut server, path, deps) = live_server("finish-behind");
        let mut behind = SlowClient::connect(&path);
        behind.subscribe(&["rx"]);
        for _ in 0..100 {
            deps.rx_observers.dispatch(&[0x41; 32 * 1024]);
        }
        let reading = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            for _ in 0..100 {
                assert_eq!(behind.next()["event"], "rx");
            }
            behind
        });
        let unwritten =
            |server: &ScriptServer| server.clients.lock().unwrap().iter().any(|(_, u)| u.any());
        assert!(unwritten(&server));
        server.finish();
        assert!(!unwritten(&server));
        drop(reading.join().unwrap());
    }

    #[test]
    fn test_finishing_does_not_wait_for_an_idle_client() {
        let (mut server, path, _deps) = live_server("finish-idle");
        let mut idle = SlowClient::connect(&path);
        idle.subscribe(&["rx"]);
        let started = Instant::now();
        server.finish();
        assert!(started.elapsed() < CLOSE_GRACE / 2);
        drop(idle);
    }

    #[test]
    fn test_a_client_two_seconds_behind_a_device_at_3_mbaud_misses_nothing() {
        let (mut server, path, deps) = live_server("behind");
        deps.decoder_engine.lock().unwrap().enable("at-commands");
        let mut client = SlowClient::connect(&path);
        client.subscribe(&["hex", "decoder", "rx"]);
        let made = not_held_up(&deps, |deps| {
            let chunk = b"+CSQ: 21,99 abcdefghijklmnopq\r\nOK".repeat(31);
            let mut events = 0;
            for _ in 0..600_000 / chunk.len() {
                deps.hex_store.lock().unwrap().append_rx(&chunk);
                let mut engine = deps.decoder_engine.lock().unwrap();
                events += engine.process(&chunk, Direction::Rx).len() + 1;
                drop(engine);
                deps.rx_observers.dispatch(&chunk);
            }
            (events + deps.hex_store.lock().unwrap().total_seen()) as u64
        });
        client.send(serde_json::json!({"cmd": "session_info"}));
        assert_eq!(client.events_before_answer(), (made, 0));
        drop(client);
        server.stop();
    }
}
