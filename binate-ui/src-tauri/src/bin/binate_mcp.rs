// binate-mcp — Model Context Protocol server that wraps Binate's Unix
// domain socket protocol so AI agents (Claude Code, Claude Desktop, etc.)
// can drive Binate sessions as tool calls.
//
// The Binate app (or `binate direct` headless session) must already be
// running; this binary just translates MCP tool calls into JSON over
// `/tmp/binate-app.sock` and `/tmp/binate-{session-id}.sock`.

use app_lib::ipc::{self, LocalStream};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerInfo},
    tool, tool_handler, tool_router,
    transport::stdio,
    ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ── Socket helpers ──────────────────────────────────────────────────────────

fn app_socket() -> String {
    ipc::app_socket_path()
}

fn session_socket(session_id: &str) -> String {
    ipc::session_socket_path(session_id)
}

/// Per-request ceiling for one-shot socket commands (matches the `binate`
/// CLI's behavior).
const SOCKET_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Connect to a local socket, mapping a missing endpoint to a friendly
/// "Is Binate running?" error.
///
/// This replaces a pre-flight `ipc::socket_available()` probe, which is racy on
/// Windows: the `\\.\pipe\` namespace does not enumerate reliably (a
/// just-created pipe may be missed), so the probe could report "not found" for
/// a live socket. Connecting directly is race-free — `LocalStream::connect`
/// already surfaces a missing endpoint as `ErrorKind::NotFound` on both Unix
/// (ENOENT) and Windows (ERROR_FILE_NOT_FOUND) — and it consumes exactly the
/// one pipe instance we are about to use rather than a throwaway probe instance.
fn connect_socket(socket_path: &str) -> Result<LocalStream, String> {
    match LocalStream::connect(socket_path) {
        Ok(stream) => Ok(stream),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!(
            "Socket not found at {}. Is Binate running?",
            socket_path
        )),
        Err(e) => Err(format!("Connect {}: {}", socket_path, e)),
    }
}

/// Read newline-delimited lines from `reader` on a dedicated thread, sending
/// each complete line through the returned channel.
///
/// This exists because blocking reads cannot be time-bounded portably:
/// `LocalStream::set_read_timeout` is a **no-op on Windows** (named pipes via
/// the `interprocess` crate have no per-read timeout), so any deadline must be
/// enforced on our side with `recv_timeout` against this channel.
///
/// Thread-exit contract (important on Windows, where the split halves share
/// one pipe handle that only closes once *both* halves drop): the thread
/// exits — dropping its `LocalReader` half — on EOF, on a read error, or on
/// the **first line that arrives after the receiver is dropped**. Callers
/// must therefore guarantee one more inbound line (or a server-side close)
/// after dropping the receiver; `collect_events` does this by sending
/// `unsubscribe`, whose response is that line.
fn spawn_line_reader(reader: ipc::LocalReader) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

/// Connect, write one JSON command line, read one JSON response line.
/// Bounded by `SOCKET_REQUEST_TIMEOUT` on every platform: the blocking read
/// runs on a worker thread and we wait with `recv_timeout` (socket read
/// timeouts are a no-op on Windows — see [`spawn_line_reader`]).
///
/// The stream is deliberately **not** split: after writing the command, the
/// whole `LocalStream` moves into the worker thread, which reads exactly one
/// response line and then exits, dropping the stream. Dropping the complete
/// stream closes the connection on both platforms (a split half would keep a
/// Windows named pipe open while the other half lives), so the server's
/// per-client handler always sees EOF promptly after each one-shot command.
fn send_socket_command(socket_path: &str, cmd: Value) -> Result<Value, String> {
    let mut stream = connect_socket(socket_path)?;

    let mut line = cmd.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("write: {}", e))?;

    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut resp = String::new();
        let outcome = match reader.read_line(&mut resp) {
            Ok(0) => Err("connection closed without a response".to_string()),
            Ok(_) => Ok(resp),
            Err(e) => Err(format!("read: {}", e)),
        };
        let _ = tx.send(outcome);
        // `stream` (inside `reader`) drops here → connection fully closed.
    });

    match rx.recv_timeout(SOCKET_REQUEST_TIMEOUT) {
        Ok(Ok(resp_line)) => {
            let text = resp_line.trim();
            serde_json::from_str::<Value>(text).map_err(|e| format!("parse {}: {}", e, text))
        }
        Ok(Err(e)) => Err(format!("{} ({})", e, socket_path)),
        // The worker thread lingers until the server responds or closes;
        // this call, however, returns now — bounded on every platform.
        Err(_) => Err(format!(
            "Timed out after {}s waiting for a response from {}",
            SOCKET_REQUEST_TIMEOUT.as_secs(),
            socket_path
        )),
    }
}

fn send_app_cmd(cmd: Value) -> Result<Value, String> {
    send_socket_command(&app_socket(), cmd)
}

fn send_session_cmd(session_id: &str, cmd: Value) -> Result<Value, String> {
    send_socket_command(&session_socket(session_id), cmd)
}

/// Pick the active session if the caller didn't specify one.
fn resolve_session(session_id: Option<String>) -> Result<String, String> {
    if let Some(id) = session_id {
        return Ok(id);
    }
    let resp = send_app_cmd(json!({"cmd": "active_session"}))?;
    ensure_ok(&resp)?;
    resp.get("session_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "No active session; pass session_id".into())
}

fn ensure_ok(resp: &Value) -> Result<(), String> {
    if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        return Ok(());
    }
    let err = resp
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown error");
    Err(err.to_string())
}

/// Tool methods return a JSON string. Errors are encoded as
/// `{"ok": false, "error": "..."}` so the agent can always parse the
/// response as structured data.
fn json_tool_result(v: Result<Value, String>) -> String {
    match v {
        Ok(val) => serde_json::to_string(&val).unwrap_or_else(|_| "{}".into()),
        Err(e) => json!({"ok": false, "error": e}).to_string(),
    }
}

// ── Bounded event collection (follow_* tools) ───────────────────────────────
//
// MCP tool calls are request/response, so the `follow_*` tools expose the
// socket protocol's streaming channels as a *bounded collect window*: open a
// dedicated connection, `subscribe`, drain events until a deadline or event
// cap, `unsubscribe`, and return everything collected. Agents call again to
// keep tailing.

/// Default collection window when the caller doesn't pass `duration_ms`.
const FOLLOW_DEFAULT_DURATION_MS: u64 = 2_000;
/// Hard ceiling on the collection window so an agent can't hang the server.
const FOLLOW_MAX_DURATION_MS: u64 = 30_000;
/// Default event cap when the caller doesn't pass `max_events`.
const FOLLOW_DEFAULT_MAX_EVENTS: usize = 200;
/// Hard ceiling on the event cap.
const FOLLOW_MAX_EVENTS: usize = 1_000;
/// How often `follow_traffic` polls the app socket's `router_traffic`.
const TRAFFIC_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// Clamp caller-supplied window parameters to sane, bounded values.
fn follow_window(duration_ms: Option<u64>, max_events: Option<usize>) -> (Duration, usize) {
    let d = duration_ms
        .unwrap_or(FOLLOW_DEFAULT_DURATION_MS)
        .clamp(1, FOLLOW_MAX_DURATION_MS);
    let m = max_events
        .unwrap_or(FOLLOW_DEFAULT_MAX_EVENTS)
        .clamp(1, FOLLOW_MAX_EVENTS);
    (Duration::from_millis(d), m)
}

/// Subscribe to one streaming channel (`hex` / `decoder` / `rx`) on a
/// per-session socket and collect pushed events until `duration` elapses or
/// `max_events` are gathered, then unsubscribe.
///
/// The wire protocol interleaves newline-delimited JSON *events* (objects
/// with an `"event"` key) with command *responses* (objects with an `"ok"`
/// key) on the same connection; the first `"ok"` object is the subscribe
/// response and is checked for errors.
///
/// Deadline-bounded on every platform *by construction*: the blocking reads
/// happen on a [`spawn_line_reader`] thread and this function only ever
/// blocks in `recv_timeout(remaining)` — it cannot rely on socket read
/// timeouts, which are a no-op on Windows named pipes.
fn collect_events(
    socket_path: &str,
    channel: &str,
    duration: Duration,
    max_events: usize,
) -> Result<Value, String> {
    let stream = connect_socket(socket_path)?;
    let (reader, mut writer) = stream
        .into_split()
        .map_err(|e| format!("split {}: {}", socket_path, e))?;
    let rx = spawn_line_reader(reader);

    let result = collect_events_loop(&rx, &mut writer, channel, duration, max_events);

    // Teardown on *every* exit path, in this exact order:
    //   1. Drop the receiver — the reader thread's next `send` will fail.
    //   2. Send `unsubscribe` — the server tears the subscription down and
    //      writes an `{"ok":true}` response. That response line is what
    //      unblocks the reader thread (its send fails → it exits → its
    //      RecvHalf drops). This matters on Windows, where split named-pipe
    //      halves share one handle: dropping only our SendHalf would leave
    //      the connection open and the server (and any test joining on it)
    //      blocked forever.
    //   3. Close our half. On Unix, `shutdown` is a real SHUT_RDWR that also
    //      unblocks the reader thread immediately; on Windows it's a no-op
    //      and step 2's response line does the unblocking.
    // The reader thread is never joined — the collector's own return is what
    // is deadline-bounded.
    drop(rx);
    let _ = writer.write_all(b"{\"cmd\":\"unsubscribe\"}\n");
    let _ = writer.flush();
    let _ = writer.shutdown();
    drop(writer);
    result
}

/// Inner loop of [`collect_events`], separated so teardown in the caller runs
/// unconditionally. Only blocks in `recv_timeout` against the remaining
/// deadline.
fn collect_events_loop(
    rx: &mpsc::Receiver<String>,
    writer: &mut ipc::LocalWriter,
    channel: &str,
    duration: Duration,
    max_events: usize,
) -> Result<Value, String> {
    let start = std::time::Instant::now();
    let deadline = start + duration;

    let mut line = json!({"cmd": "subscribe", "channels": [channel]}).to_string();
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .and_then(|_| writer.flush())
        .map_err(|e| format!("write subscribe: {}", e))?;

    let mut events: Vec<Value> = Vec::new();
    let mut subscribed = false;
    let mut truncated = false;

    'collect: loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(raw) => {
                let text = raw.trim();
                if text.is_empty() {
                    continue;
                }
                let v: Value = match serde_json::from_str(text) {
                    Ok(v) => v,
                    Err(_) => continue, // skip unparseable lines
                };
                if v.get("event").is_some() {
                    events.push(v);
                    if events.len() >= max_events {
                        truncated = true;
                        break 'collect;
                    }
                } else if !subscribed && v.get("ok").is_some() {
                    // The subscribe response — fail fast on errors
                    // (e.g. invalid channel).
                    if v.get("ok").and_then(|b| b.as_bool()) != Some(true) {
                        let err = v
                            .get("error")
                            .and_then(|e| e.as_str())
                            .unwrap_or("subscribe failed");
                        return Err(err.to_string());
                    }
                    subscribed = true;
                }
            }
            // Deadline reached with no pending line.
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            // Server closed the connection — return what we have.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    Ok(json!({
        "ok": true,
        "channel": channel,
        "events": events,
        "count": events.len(),
        "elapsed_ms": start.elapsed().as_millis() as u64,
        "truncated": truncated,
    }))
}

/// Collect router traffic for a bounded window by incrementally polling the
/// app socket's `router_traffic` command with its `since` cursor (there is no
/// push channel for router traffic). Returns the same shape as
/// `collect_events`, plus `next_index` for manual follow-up polling.
fn collect_traffic(
    app_socket_path: &str,
    duration: Duration,
    max_events: usize,
) -> Result<Value, String> {
    let start = std::time::Instant::now();
    let deadline = start + duration;

    // Probe for the current cursor without transferring any entries:
    // `since: u64::MAX` matches nothing but still reports `next_index`.
    let probe = send_socket_command(
        app_socket_path,
        json!({"cmd": "router_traffic", "since": u64::MAX}),
    )?;
    ensure_ok(&probe)?;
    let mut cursor = probe
        .get("next_index")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "router_traffic response missing next_index".to_string())?;

    let mut events: Vec<Value> = Vec::new();
    let mut truncated = false;

    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep(TRAFFIC_POLL_INTERVAL.min(deadline - now));

        let resp = send_socket_command(
            app_socket_path,
            json!({
                "cmd": "router_traffic",
                "since": cursor,
                "limit": max_events - events.len(),
            }),
        )?;
        ensure_ok(&resp)?;
        if let Some(next) = resp.get("next_index").and_then(|v| v.as_u64()) {
            cursor = next;
        }
        if let Some(arr) = resp.get("entries").and_then(|v| v.as_array()) {
            events.extend(arr.iter().cloned());
        }
        if events.len() >= max_events {
            truncated = true;
            break;
        }
    }

    Ok(json!({
        "ok": true,
        "channel": "traffic",
        "events": events,
        "count": events.len(),
        "elapsed_ms": start.elapsed().as_millis() as u64,
        "truncated": truncated,
        "next_index": cursor,
    }))
}

/// Build the app-socket `router_start` command from MCP tool arguments.
fn router_start_cmd(port_a: &str, port_b: &str, baud: u32) -> Value {
    json!({
        "cmd": "router_start",
        "config": {
            "port_a": port_a,
            "port_b": port_b,
            "config_a": {"baud_rate": baud},
            "config_b": {"baud_rate": baud},
            "auto_start": false,
        }
    })
}

// ── Headless (`binate direct`) session management ────────────────────────────

/// How long to wait for `binate direct --background` to print its session line
/// before giving up and killing the child.
const DIRECT_STARTUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Tracks headless `binate direct` child processes spawned by `direct_connect`,
/// keyed by the session id the child reports on stdout. Held behind an `Arc` so
/// every clone of the tool handler shares one registry — the child must outlive
/// the tool call that created it, and `direct_disconnect` (a later, separate
/// call) needs to find and kill it.
#[derive(Default)]
struct DirectRegistry {
    children: Mutex<HashMap<String, Child>>,
}

/// Locate the `binate` CLI binary to shell out to.
///
/// Order: `BINATE_BIN` env override → sibling of this executable (the MCP and
/// CLI binaries are built into the same target dir) → bare `binate` on `PATH`.
fn resolve_binate_binary() -> PathBuf {
    if let Ok(p) = std::env::var("BINATE_BIN") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let name = if cfg!(windows) {
                "binate.exe"
            } else {
                "binate"
            };
            let cand = dir.join(name);
            if cand.exists() {
                return cand;
            }
        }
    }
    PathBuf::from("binate")
}

/// Parse the `Session: <id>` line that `binate direct --background` prints on
/// startup. Returns the trimmed session id, or `None` for any other line.
fn parse_direct_session_id(line: &str) -> Option<String> {
    line.strip_prefix("Session:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Read the child's stdout on a worker thread until it reports a session id,
/// bounded by `timeout`. Returns the id, or an error describing why startup
/// failed (EOF without a session line, or timeout).
fn read_session_id(stdout: std::process::ChildStdout, timeout: Duration) -> Result<String, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            match line {
                Ok(l) => {
                    if let Some(id) = parse_direct_session_id(&l) {
                        let _ = tx.send(Ok(id));
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(Err(
            "binate direct exited before reporting a session id".to_string()
        ));
    });
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(_) => Err(format!(
            "Timed out after {}s waiting for binate direct to start",
            timeout.as_secs()
        )),
    }
}

/// `true` if `e` is `ETXTBSY` ("Text file busy"). Unix-only; always `false`
/// elsewhere.
#[cfg(unix)]
fn is_text_file_busy(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ETXTBSY)
}
#[cfg(not(unix))]
fn is_text_file_busy(_e: &std::io::Error) -> bool {
    false
}

/// Spawn `cmd`, retrying briefly on `ETXTBSY`. Exec'ing a binary that was just
/// written can transiently fail with "Text file busy" when a concurrent fork
/// (another `spawn`) still holds an inherited write fd to the file; the
/// condition clears within milliseconds once that child exec's. The real
/// `binate` binary is never written underneath us, so this only ever retries
/// in the parallel test harness — where it removes a flaky failure — while
/// staying a harmless no-op in production.
fn spawn_with_etxtbsy_retry(cmd: &mut Command) -> std::io::Result<Child> {
    let mut attempts = 0;
    loop {
        match cmd.spawn() {
            Err(e) if is_text_file_busy(&e) && attempts < 10 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// Spawn `binate direct <port> --baud <baud> --background [--reconnect]`,
/// capture the reported session id, and record the child in `registry`.
fn spawn_direct_session(
    registry: &DirectRegistry,
    binary: &Path,
    port: &str,
    baud: u32,
    reconnect: bool,
    timeout: Duration,
) -> Result<Value, String> {
    let mut cmd = Command::new(binary);
    cmd.arg("direct")
        .arg(port)
        .arg("--baud")
        .arg(baud.to_string())
        .arg("--background")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if reconnect {
        cmd.arg("--reconnect");
    }

    let mut child = spawn_with_etxtbsy_retry(&mut cmd)
        .map_err(|e| format!("Failed to launch {}: {}", binary.display(), e))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Could not capture binate direct stdout".to_string())?;

    match read_session_id(stdout, timeout) {
        Ok(session_id) => {
            let pid = child.id();
            registry
                .children
                .lock()
                .unwrap()
                .insert(session_id.clone(), child);
            Ok(json!({
                "ok": true,
                "session_id": session_id,
                "pid": pid,
                "socket": session_socket(&session_id),
                "port": port,
                "baud": baud,
            }))
        }
        Err(startup_err) => {
            // Startup failed — reap the child and surface any stderr it wrote
            // (e.g. "Error: <port> open failed").
            let _ = child.kill();
            let mut stderr_text = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut stderr_text);
            }
            let _ = child.wait();
            let stderr_text = stderr_text.trim();
            if stderr_text.is_empty() {
                Err(startup_err)
            } else {
                Err(format!("{}: {}", startup_err, stderr_text))
            }
        }
    }
}

/// Kill and reap a headless session previously started by `direct_connect`.
fn stop_direct_session(registry: &DirectRegistry, session_id: &str) -> Result<Value, String> {
    let mut child = registry
        .children
        .lock()
        .unwrap()
        .remove(session_id)
        .ok_or_else(|| {
            format!(
                "No headless session '{}' is tracked by this MCP server",
                session_id
            )
        })?;
    let pid = child.id();
    child
        .kill()
        .map_err(|e| format!("Failed to stop session {}: {}", session_id, e))?;
    let _ = child.wait();
    Ok(json!({
        "ok": true,
        "session_id": session_id,
        "pid": pid,
        "stopped": true,
    }))
}

// ── Tool parameter structs ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
struct SessionIdArg {
    /// Session id; omit to use the active session.
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SerialConnectArgs {
    /// Serial port path (e.g., `/dev/ttyUSB0`).
    port: String,
    /// Baud rate. Defaults to 115200 if omitted.
    #[serde(default)]
    baud: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SerialSendArgs {
    /// Data to send. Interpreted as text unless `hex` is true. Backslash
    /// escape sequences `\r \n \t \0 \\ \xNN` are decoded by default; set
    /// `raw: true` to send the string literally. Ignored when `hex` is true.
    data: String,
    /// When true, `data` is a hex string (e.g., `"FF 01 02"`).
    #[serde(default)]
    hex: bool,
    /// When true, send `data` literally without interpreting backslash
    /// escapes. Ignored when `hex` is true.
    #[serde(default)]
    raw: bool,
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SerialReceiveArgs {
    /// Optional literal pattern to wait for (matches `binate receive --wait-for`).
    #[serde(default)]
    wait_for: Option<String>,
    /// Timeout in seconds when `wait_for` is set. Defaults to 5.
    #[serde(default)]
    timeout_sec: Option<f64>,
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SessionDisconnectArgs {
    /// Session id to close.
    session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SessionSelectArgs {
    session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ModemSetArgs {
    /// Which signal: `"dtr"` or `"rts"`.
    signal: String,
    enabled: bool,
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DecoderIdArgs {
    /// Decoder id (from `decoder_list`).
    decoder_id: String,
    #[serde(default)]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DirectConnectArgs {
    /// Serial port path (e.g., `/dev/ttyUSB0`).
    port: String,
    /// Baud rate. Defaults to 115200 if omitted.
    #[serde(default)]
    baud: Option<u32>,
    /// When true, pass `--reconnect` so the headless session re-opens the port
    /// on USB re-enumeration.
    #[serde(default)]
    reconnect: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DirectDisconnectArgs {
    /// Session id returned by `direct_connect`.
    session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct FollowArgs {
    /// Session id; omit to use the active session.
    #[serde(default)]
    session_id: Option<String>,
    /// Collection window in milliseconds. Default 2000, capped at 30000.
    #[serde(default)]
    duration_ms: Option<u64>,
    /// Stop early after this many events. Default 200, capped at 1000.
    #[serde(default)]
    max_events: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct FollowTrafficArgs {
    /// Collection window in milliseconds. Default 2000, capped at 30000.
    #[serde(default)]
    duration_ms: Option<u64>,
    /// Stop early after this many entries. Default 200, capped at 1000.
    #[serde(default)]
    max_events: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RouterStartArgs {
    /// First serial port to bridge (e.g., `/dev/ttyUSB0`).
    port_a: String,
    /// Second serial port to bridge (e.g., `/dev/ttyUSB1`).
    port_b: String,
    /// Baud rate for both ports. Defaults to 115200. Other serial settings
    /// are 8N1 with no flow control.
    #[serde(default)]
    baud: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RouterTrafficArgs {
    /// Only return entries with `index >= since` (cursor from a previous
    /// call's `next_index`). Omit for the full traffic log.
    #[serde(default)]
    since: Option<u64>,
    /// Cap the number of returned entries (keeps the earliest, so cursor
    /// polling stays contiguous).
    #[serde(default)]
    limit: Option<usize>,
}

// ── Tool handler ────────────────────────────────────────────────────────────

#[derive(Clone)]
struct BinateTools {
    tool_router: ToolRouter<Self>,
    /// Shared registry of headless `binate direct` children (see `direct_connect`).
    direct_registry: Arc<DirectRegistry>,
}

impl BinateTools {
    fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
            direct_registry: Arc::new(DirectRegistry::default()),
        }
    }
}

#[tool_router]
impl BinateTools {
    // ── Core serial tools ────────────────────────────────────────────────

    #[tool(description = "List available serial ports on the host.")]
    async fn ports_list(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "list_ports"})))
    }

    #[tool(
        description = "Open a new serial session in the running Binate app. Returns the session_id to use for subsequent tool calls."
    )]
    async fn serial_connect(&self, Parameters(args): Parameters<SerialConnectArgs>) -> String {
        let baud = args.baud.unwrap_or(115200);
        json_tool_result(send_app_cmd(json!({
            "cmd": "create_session",
            "type": "serial",
            "port": args.port,
            "baud": baud,
        })))
    }

    #[tool(
        description = "Send text (or hex bytes, when `hex` is true) to a serial session. \
                          Backslash escapes in `data` are decoded by default: \
                          `\\r \\n \\t \\0 \\\\ \\xNN` (set `raw: true` to disable). \
                          Defaults to the active session."
    )]
    async fn serial_send(&self, Parameters(args): Parameters<SerialSendArgs>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        let cmd = if args.hex {
            json!({"cmd": "send_hex", "data": args.data})
        } else {
            let text = if args.raw {
                args.data
            } else {
                app_lib::escapes::interpret_escapes(&args.data)
            };
            json!({"cmd": "send", "data": text})
        };
        json_tool_result(send_session_cmd(&id, cmd))
    }

    #[tool(
        description = "Return buffered received data, or wait up to `timeout_sec` for a literal pattern if `wait_for` is provided."
    )]
    async fn serial_receive(&self, Parameters(args): Parameters<SerialReceiveArgs>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        let cmd = if let Some(pattern) = args.wait_for {
            json!({
                "cmd": "wait_for",
                "pattern": pattern,
                "timeout": args.timeout_sec.unwrap_or(5.0),
            })
        } else {
            json!({"cmd": "get_buffer"})
        };
        json_tool_result(send_session_cmd(&id, cmd))
    }

    #[tool(
        description = "Return session metadata (port, baud, bytes sent/received, connection state)."
    )]
    async fn session_info(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "session_info"})))
    }

    #[tool(description = "Close a session. The session_id must be specified explicitly.")]
    async fn session_disconnect(
        &self,
        Parameters(args): Parameters<SessionDisconnectArgs>,
    ) -> String {
        json_tool_result(send_app_cmd(json!({
            "cmd": "close_session",
            "session_id": args.session_id,
        })))
    }

    // ── Session management ──────────────────────────────────────────────

    #[tool(description = "List every open session with id, name, port, baud, connected, selected.")]
    async fn sessions_list(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "list_sessions"})))
    }

    #[tool(description = "Make a specific session the active one (focused in the GUI).")]
    async fn session_select(&self, Parameters(args): Parameters<SessionSelectArgs>) -> String {
        json_tool_result(send_app_cmd(json!({
            "cmd": "select_session",
            "session_id": args.session_id,
        })))
    }

    #[tool(description = "Read modem signal state (DTR, RTS, CTS, DSR, DCD, RI).")]
    async fn modem_status(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "modem_status"})))
    }

    #[tool(description = "Assert or clear a modem output signal. `signal` is `dtr` or `rts`.")]
    async fn modem_set(&self, Parameters(args): Parameters<ModemSetArgs>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        let cmd_name = match args.signal.to_lowercase().as_str() {
            "dtr" => "set_dtr",
            "rts" => "set_rts",
            other => {
                return json!({
                    "ok": false,
                    "error": format!("Unknown signal '{}' (expected 'dtr' or 'rts')", other),
                })
                .to_string()
            }
        };
        json_tool_result(send_session_cmd(
            &id,
            json!({"cmd": cmd_name, "enabled": args.enabled}),
        ))
    }

    #[tool(description = "Send a break signal on the serial line.")]
    async fn send_break(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "send_break"})))
    }

    // ── Hex / decoder tools ─────────────────────────────────────────────

    #[tool(
        description = "Dump the session's current hex view buffer (recent bytes with direction + ASCII)."
    )]
    async fn hex_dump(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "hex_dump"})))
    }

    #[tool(description = "Clear the hex view buffer.")]
    async fn hex_clear(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "hex_clear"})))
    }

    #[tool(description = "List every decoder registered for this session with enabled status.")]
    async fn decoder_list(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "decoder_list"})))
    }

    #[tool(description = "Enable a decoder by id.")]
    async fn decoder_enable(&self, Parameters(args): Parameters<DecoderIdArgs>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(
            &id,
            json!({"cmd": "decoder_enable", "id": args.decoder_id}),
        ))
    }

    #[tool(description = "Disable a decoder by id.")]
    async fn decoder_disable(&self, Parameters(args): Parameters<DecoderIdArgs>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(
            &id,
            json!({"cmd": "decoder_disable", "id": args.decoder_id}),
        ))
    }

    #[tool(description = "Return the session's most recent decoded messages.")]
    async fn decoder_messages(&self, Parameters(args): Parameters<SessionIdArg>) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        json_tool_result(send_session_cmd(&id, json!({"cmd": "decoder_messages"})))
    }

    // ── Headless sessions (no GUI required) ─────────────────────────────

    #[tool(
        description = "Start a standalone headless serial session by shelling out to `binate direct \
                          --background` (no Binate GUI needed). The session runs as a child process \
                          tracked by this MCP server. Returns `session_id` (usable with the other \
                          tools) and `pid`. Stop it with `direct_disconnect`."
    )]
    async fn direct_connect(&self, Parameters(args): Parameters<DirectConnectArgs>) -> String {
        let baud = args.baud.unwrap_or(115200);
        let binary = resolve_binate_binary();
        json_tool_result(spawn_direct_session(
            &self.direct_registry,
            &binary,
            &args.port,
            baud,
            args.reconnect,
            DIRECT_STARTUP_TIMEOUT,
        ))
    }

    #[tool(
        description = "Stop a headless session previously started with `direct_connect`, killing its \
                          `binate direct` child process. Args: `session_id`."
    )]
    async fn direct_disconnect(
        &self,
        Parameters(args): Parameters<DirectDisconnectArgs>,
    ) -> String {
        json_tool_result(stop_direct_session(&self.direct_registry, &args.session_id))
    }

    #[tool(
        description = "App-level status: whether Binate is running, version, session/profile counts."
    )]
    async fn app_status(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "app_status"})))
    }

    // ── Streaming (bounded collect windows) ─────────────────────────────

    #[tool(
        description = "Collect live hex-view events from a session for a bounded window. \
                          Subscribes to the session's `hex` stream, gathers events until \
                          `duration_ms` elapses (default 2000, max 30000) or `max_events` \
                          are collected (default 200, max 1000), then unsubscribes and \
                          returns them. Call again to keep tailing."
    )]
    async fn follow_hex(&self, Parameters(args): Parameters<FollowArgs>) -> String {
        self.follow_channel("hex", args).await
    }

    #[tool(
        description = "Collect live decoded protocol messages from a session for a bounded \
                          window. Same semantics as `follow_hex`, on the `decoder` stream."
    )]
    async fn follow_decoder(&self, Parameters(args): Parameters<FollowArgs>) -> String {
        self.follow_channel("decoder", args).await
    }

    #[tool(
        description = "Collect live router/sniffer traffic entries for a bounded window by \
                          incrementally polling `router_traffic`. Only entries that arrive \
                          *during* the window are returned (use the `router_traffic` tool for \
                          history). `duration_ms` default 2000 (max 30000); `max_events` \
                          default 200 (max 1000). Returns `next_index` for manual follow-up."
    )]
    async fn follow_traffic(&self, Parameters(args): Parameters<FollowTrafficArgs>) -> String {
        let (duration, max_events) = follow_window(args.duration_ms, args.max_events);
        let path = app_socket();
        let res = tokio::task::spawn_blocking(move || collect_traffic(&path, duration, max_events))
            .await
            .map_err(|e| format!("collector task failed: {}", e))
            .and_then(|r| r);
        json_tool_result(res)
    }

    // ── Router / sniffer (app-level) ────────────────────────────────────

    #[tool(
        description = "Start the serial-to-serial router/sniffer: bridge two ports and log \
                          all forwarded traffic. Args: `port_a`, `port_b`, optional `baud` \
                          (default 115200, applied to both ports as 8N1/no flow control)."
    )]
    async fn router_start(&self, Parameters(args): Parameters<RouterStartArgs>) -> String {
        let baud = args.baud.unwrap_or(115_200);
        json_tool_result(send_app_cmd(router_start_cmd(
            &args.port_a,
            &args.port_b,
            baud,
        )))
    }

    #[tool(description = "Stop the router: close both ports and stop forwarding.")]
    async fn router_stop(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_stop"})))
    }

    #[tool(
        description = "Pause router forwarding without closing the ports (traffic is dropped \
                          while paused)."
    )]
    async fn router_pause(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_pause"})))
    }

    #[tool(description = "Resume router forwarding after a pause.")]
    async fn router_resume(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_resume"})))
    }

    #[tool(
        description = "Emergency-stop the router: immediately halt forwarding and close both \
                          ports."
    )]
    async fn router_emergency_stop(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_emergency_stop"})))
    }

    #[tool(
        description = "Router status: state (Idle/Running/Paused/Stopped/Error), per-direction \
                          byte counters, port names/configs, modem signals, connection flags."
    )]
    async fn router_status(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_status"})))
    }

    #[tool(
        description = "Fetch router traffic-log entries (direction, hex, ASCII, timestamp, \
                          index). Optional `since` (cursor: only entries with index >= since) \
                          and `limit`. The response's `next_index` is the cursor for the next \
                          incremental call."
    )]
    async fn router_traffic(&self, Parameters(args): Parameters<RouterTrafficArgs>) -> String {
        let mut cmd = json!({"cmd": "router_traffic"});
        if let Some(since) = args.since {
            cmd["since"] = json!(since);
        }
        if let Some(limit) = args.limit {
            cmd["limit"] = json!(limit);
        }
        json_tool_result(send_app_cmd(cmd))
    }

    #[tool(description = "Clear the router traffic log (and its hex/decoder stores).")]
    async fn router_clear(&self) -> String {
        json_tool_result(send_app_cmd(json!({"cmd": "router_clear"})))
    }
}

impl BinateTools {
    /// Shared body for `follow_hex` / `follow_decoder`: resolve the session,
    /// clamp the window, and run the bounded collector off the async runtime.
    async fn follow_channel(&self, channel: &'static str, args: FollowArgs) -> String {
        let id = match resolve_session(args.session_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}).to_string(),
        };
        let (duration, max_events) = follow_window(args.duration_ms, args.max_events);
        let path = session_socket(&id);
        let res = tokio::task::spawn_blocking(move || {
            collect_events(&path, channel, duration, max_events)
        })
        .await
        .map_err(|e| format!("collector task failed: {}", e))
        .and_then(|r| r);
        json_tool_result(res)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for BinateTools {
    fn get_info(&self) -> ServerInfo {
        let mut info = ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(
                "Drive Binate serial sessions as tool calls. The Binate app (or `binate direct` headless session) must be running; tool calls talk to `/tmp/binate-app.sock` and `/tmp/binate-{session-id}.sock`.",
            );
        info.server_info = Implementation::new("binate-mcp", env!("CARGO_PKG_VERSION"));
        info
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let service = BinateTools::new().serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    /// Spawn a fake local-socket server that reads one JSON command and
    /// responds with a pre-set JSON response. Returns the socket address and
    /// a handle that records the received command.
    fn spawn_fake_server(response: Value) -> (String, Arc<Mutex<Option<Value>>>) {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = ipc::socket_path(&format!(
            "mcp-fake-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let listener = ipc::LocalListener::bind(&path).unwrap();
        let captured: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let captured_for_thread = captured.clone();
        std::thread::spawn(move || {
            if let Ok(stream) = listener.accept() {
                let (mut reader, mut writer) = stream.into_split().unwrap();
                let mut buf = Vec::with_capacity(1024);
                let mut scratch = [0u8; 256];
                loop {
                    let n = reader.read(&mut scratch).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&scratch[..n]);
                    if buf.contains(&b'\n') {
                        break;
                    }
                }
                let eol = buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len());
                let text = std::str::from_utf8(&buf[..eol]).unwrap();
                let parsed: Value = serde_json::from_str(text).unwrap();
                *captured_for_thread.lock().unwrap() = Some(parsed);
                let mut line = response.to_string();
                line.push('\n');
                let _ = writer.write_all(line.as_bytes());
            }
        });
        std::thread::sleep(Duration::from_millis(30));
        (path, captured)
    }

    #[test]
    fn test_send_socket_command_happy_path() {
        with_watchdog(|| {
            let (path, captured) = spawn_fake_server(json!({"ok": true, "result": "hello"}));
            let resp = send_socket_command(&path, json!({"cmd": "ping"})).unwrap();
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["result"], "hello");
            let got = captured.lock().unwrap().clone().unwrap();
            assert_eq!(got["cmd"], "ping");
        });
    }

    #[test]
    fn test_send_socket_command_missing_socket() {
        let err = send_socket_command(&ipc::socket_path("definitely-not-a-socket"), json!({}))
            .unwrap_err();
        assert!(err.contains("Socket not found"), "got: {}", err);
    }

    #[test]
    fn test_ensure_ok_rejects_error_response() {
        let err = ensure_ok(&json!({"ok": false, "error": "nope"})).unwrap_err();
        assert_eq!(err, "nope");
    }

    #[test]
    fn test_ensure_ok_accepts_ok_response() {
        assert!(ensure_ok(&json!({"ok": true})).is_ok());
    }

    #[test]
    fn test_session_socket_path() {
        let p = session_socket("abc-123");
        assert_eq!(p, ipc::session_socket_path("abc-123"));
        assert!(p.contains("binate-abc-123"));
    }

    #[test]
    fn test_resolve_session_explicit_id_bypasses_socket() {
        let id = resolve_session(Some("explicit".into())).unwrap();
        assert_eq!(id, "explicit");
    }

    #[test]
    fn test_json_tool_result_passthrough_ok() {
        let out = json_tool_result(Ok(json!({"ok": true, "a": 1})));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn test_json_tool_result_encodes_error() {
        let out = json_tool_result(Err("socket missing".into()));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"], "socket missing");
    }

    // ── follow_* bounded collectors ───────────────────────────────────────

    fn fake_socket_path(tag: &str) -> String {
        static N: AtomicU64 = AtomicU64::new(0);
        ipc::socket_path(&format!(
            "mcp-{}-{}-{}",
            tag,
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Hard ceiling for a socket-test body. A hang (e.g. a Windows
    /// named-pipe blocking-read regression) then costs ~30 s and fails with
    /// a clear message instead of stalling CI until the 45-minute job
    /// timeout.
    const TEST_WATCHDOG: Duration = Duration::from_secs(30);

    /// Run `body` on a worker thread and panic if it exceeds
    /// `TEST_WATCHDOG`. Panics inside `body` (assertion failures) are
    /// propagated with their original message. On timeout the worker thread
    /// is leaked — this is a test runner, so failing fast beats hanging.
    fn with_watchdog<F>(body: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            body();
            let _ = done_tx.send(());
        });
        match done_rx.recv_timeout(TEST_WATCHDOG) {
            Ok(()) => {
                let _ = handle.join();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // Body panicked before signalling — join to propagate it.
                if let Err(p) = handle.join() {
                    std::panic::resume_unwind(p);
                }
                panic!("test body exited without completing");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!(
                    "watchdog: test body exceeded {:?} — likely a blocking socket hang",
                    TEST_WATCHDOG
                );
            }
        }
    }

    /// Generous-but-finite bound on how long a fake server waits for the
    /// client to connect. A regression fails the test in ~15 s instead of
    /// hanging CI until the job timeout (blocking `accept` has no timeout —
    /// especially relevant on Windows named pipes).
    const FAKE_ACCEPT_TIMEOUT: Duration = Duration::from_secs(15);

    /// Accept with a finite deadline: poll a nonblocking listener every 10 ms
    /// until `FAKE_ACCEPT_TIMEOUT` passes, then give up (returning `None` so
    /// the server thread exits and the test's `join` fails fast).
    fn accept_with_timeout(listener: &ipc::LocalListener) -> Option<LocalStream> {
        let _ = listener.set_nonblocking(true);
        let deadline = std::time::Instant::now() + FAKE_ACCEPT_TIMEOUT;
        loop {
            match listener.accept() {
                Ok(stream) => {
                    // Accepted streams must block: reads are done by
                    // BufReader::read_line below.
                    let _ = stream.set_nonblocking(false);
                    return Some(stream);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return None,
            }
        }
    }

    /// Spawn a fake per-session streaming server: accepts one connection
    /// (bounded — see `accept_with_timeout`), captures the first command,
    /// replies with `subscribe_response`, pushes `event_lines`, then keeps
    /// reading further commands — replying `{"ok":true}` to each, exactly
    /// like the real `script_server` — and **closes after responding to
    /// `unsubscribe`** (or on client EOF).
    ///
    /// Closing server-first is what keeps this portable: on Windows the
    /// client's split named-pipe halves share one handle, so the server must
    /// never wait solely on client EOF (the client's reader thread holds its
    /// RecvHalf open until *it* sees a line or EOF — a mutual wait would
    /// deadlock, which is exactly the CI hang this replaced). The join handle
    /// yields every captured command in order.
    fn spawn_fake_streaming_server(
        subscribe_response: Value,
        event_lines: Vec<Value>,
    ) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        let path = fake_socket_path("stream");
        let listener = ipc::LocalListener::bind(&path).unwrap();
        let handle = std::thread::spawn(move || {
            let mut captured: Vec<Value> = Vec::new();
            if let Some(stream) = accept_with_timeout(&listener) {
                let (reader, mut writer) = stream.into_split().unwrap();
                let mut reader = BufReader::new(reader);
                let mut first = String::new();
                if reader.read_line(&mut first).is_ok() && !first.trim().is_empty() {
                    captured.push(serde_json::from_str(first.trim()).unwrap());
                    let mut resp = subscribe_response.to_string();
                    resp.push('\n');
                    let _ = writer.write_all(resp.as_bytes());
                    for e in &event_lines {
                        let mut line = e.to_string();
                        line.push('\n');
                        let _ = writer.write_all(line.as_bytes());
                    }
                    let _ = writer.flush();
                }
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break, // client closed
                        Ok(_) => {
                            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                                continue;
                            };
                            let is_unsub =
                                v.get("cmd").and_then(|c| c.as_str()) == Some("unsubscribe");
                            captured.push(v);
                            // Respond like the real server; the response line
                            // is also what unblocks the client's reader thread
                            // on Windows.
                            let _ = writer.write_all(b"{\"ok\":true}\n");
                            let _ = writer.flush();
                            if is_unsub {
                                break; // close server-side — never wait on client EOF
                            }
                        }
                    }
                }
            }
            captured
        });
        std::thread::sleep(Duration::from_millis(30));
        (path, handle)
    }

    /// Spawn a fake app-socket server that serves one scripted response per
    /// connection (the one-shot `send_socket_command` pattern), capturing
    /// each received command. Every accept is bounded, so the thread always
    /// dies within `FAKE_ACCEPT_TIMEOUT` of the client's last request even
    /// when fewer requests arrive than scripted responses.
    fn spawn_fake_multi_server(
        responses: Vec<Value>,
    ) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        let path = fake_socket_path("multi");
        let listener = ipc::LocalListener::bind(&path).unwrap();
        let handle = std::thread::spawn(move || {
            let mut captured: Vec<Value> = Vec::new();
            for resp in responses {
                let Some(stream) = accept_with_timeout(&listener) else {
                    break;
                };
                let (reader, mut writer) = stream.into_split().unwrap();
                let mut reader = BufReader::new(reader);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
                captured.push(serde_json::from_str(line.trim()).unwrap());
                let mut out = resp.to_string();
                out.push('\n');
                let _ = writer.write_all(out.as_bytes());
                let _ = writer.flush();
            }
            captured
        });
        std::thread::sleep(Duration::from_millis(30));
        (path, handle)
    }

    #[test]
    fn test_follow_window_defaults_and_caps() {
        // Defaults
        let (d, m) = follow_window(None, None);
        assert_eq!(d, Duration::from_millis(FOLLOW_DEFAULT_DURATION_MS));
        assert_eq!(m, FOLLOW_DEFAULT_MAX_EVENTS);
        // Explicit values pass through
        let (d, m) = follow_window(Some(500), Some(7));
        assert_eq!(d, Duration::from_millis(500));
        assert_eq!(m, 7);
        // Caps
        let (d, m) = follow_window(Some(10_000_000), Some(1_000_000));
        assert_eq!(d, Duration::from_millis(FOLLOW_MAX_DURATION_MS));
        assert_eq!(m, FOLLOW_MAX_EVENTS);
        // Zero is bumped to the minimum, not allowed to spin forever
        let (d, m) = follow_window(Some(0), Some(0));
        assert_eq!(d, Duration::from_millis(1));
        assert_eq!(m, 1);
    }

    #[test]
    fn test_collect_events_stops_at_max_events_and_unsubscribes() {
        with_watchdog(|| {
            let events: Vec<Value> = (0..3)
                .map(|i| json!({"event": "hex", "data": {"offset": i}}))
                .collect();
            let (path, handle) =
                spawn_fake_streaming_server(json!({"ok": true, "subscribed": ["hex"]}), events);

            // max_events = 2 → returns early (well before the 10s window).
            let resp = collect_events(&path, "hex", Duration::from_secs(10), 2).unwrap();
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["channel"], "hex");
            assert_eq!(resp["count"], 2);
            assert_eq!(resp["truncated"], true);
            let got = resp["events"].as_array().unwrap();
            assert_eq!(got.len(), 2);
            assert_eq!(got[0]["data"]["offset"], 0);
            assert_eq!(got[1]["data"]["offset"], 1);
            // It must have returned early, not waited out the window.
            assert!(resp["elapsed_ms"].as_u64().unwrap() < 5_000);

            let captured = handle.join().unwrap();
            assert_eq!(captured[0]["cmd"], "subscribe");
            assert_eq!(captured[0]["channels"], json!(["hex"]));
            assert_eq!(
                captured.last().unwrap()["cmd"],
                "unsubscribe",
                "collector must unsubscribe when done"
            );
        });
    }

    #[test]
    fn test_collect_events_respects_deadline() {
        with_watchdog(|| {
            let (path, handle) = spawn_fake_streaming_server(
                json!({"ok": true, "subscribed": ["decoder"]}),
                vec![json!({"event": "decoder", "data": {"summary": "AT"}})],
            );

            let start = std::time::Instant::now();
            let resp = collect_events(&path, "decoder", Duration::from_millis(300), 100).unwrap();
            let elapsed = start.elapsed();

            assert_eq!(resp["count"], 1);
            assert_eq!(resp["truncated"], false);
            assert!(
                elapsed >= Duration::from_millis(280),
                "returned before the window elapsed: {:?}",
                elapsed
            );
            assert!(
                elapsed < Duration::from_secs(5),
                "overshot the window: {:?}",
                elapsed
            );
            handle.join().unwrap();
        });
    }

    #[test]
    fn test_collect_events_subscribe_error_fails_fast() {
        with_watchdog(|| {
            let (path, handle) = spawn_fake_streaming_server(
                json!({"ok": false, "error": "Invalid channels: bogus. Valid: hex, decoder, rx"}),
                vec![],
            );
            let err = collect_events(&path, "bogus", Duration::from_secs(5), 10).unwrap_err();
            assert!(err.contains("Invalid channels"), "got: {}", err);
            handle.join().unwrap();
        });
    }

    #[test]
    fn test_collect_events_missing_socket() {
        with_watchdog(|| {
            let err = collect_events(
                &ipc::socket_path("definitely-not-a-socket"),
                "hex",
                Duration::from_millis(100),
                10,
            )
            .unwrap_err();
            assert!(err.contains("Socket not found"), "got: {}", err);
        });
    }

    #[test]
    fn test_collect_traffic_polls_with_cursor() {
        with_watchdog(|| {
            // Response 1: cursor probe (since: u64::MAX) → next_index 5, no entries.
            // Response 2: poll (since: 5) → two entries, next_index 7 → hits max.
            let (path, handle) = spawn_fake_multi_server(vec![
                json!({"ok": true, "entries": [], "count": 0, "next_index": 5, "truncated": false}),
                json!({"ok": true, "entries": [
                    {"direction": "A→B", "hex": "41", "ascii": "A", "length": 1, "timestamp": 1.0, "index": 5},
                    {"direction": "B→A", "hex": "42", "ascii": "B", "length": 1, "timestamp": 1.1, "index": 6},
                ], "count": 2, "next_index": 7, "truncated": false}),
            ]);

            let resp = collect_traffic(&path, Duration::from_secs(10), 2).unwrap();
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["channel"], "traffic");
            assert_eq!(resp["count"], 2);
            assert_eq!(resp["truncated"], true);
            assert_eq!(resp["next_index"], 7);
            assert_eq!(resp["events"][0]["index"], 5);
            assert_eq!(resp["events"][1]["index"], 6);

            let captured = handle.join().unwrap();
            assert_eq!(captured.len(), 2);
            assert_eq!(captured[0]["cmd"], "router_traffic");
            assert_eq!(captured[0]["since"], json!(u64::MAX));
            assert_eq!(captured[1]["since"], 5);
            assert_eq!(captured[1]["limit"], 2);
        });
    }

    #[test]
    fn test_collect_traffic_deadline_with_no_entries() {
        with_watchdog(|| {
            // Probe + a few empty polls until the 400ms window closes.
            let empty =
                json!({"ok": true, "entries": [], "count": 0, "next_index": 3, "truncated": false});
            let (path, handle) = spawn_fake_multi_server(vec![
                empty.clone(),
                empty.clone(),
                empty.clone(),
                empty.clone(),
                empty,
            ]);
            let resp = collect_traffic(&path, Duration::from_millis(400), 50).unwrap();
            assert_eq!(resp["count"], 0);
            assert_eq!(resp["truncated"], false);
            assert_eq!(resp["next_index"], 3);
            // The client may issue fewer requests than scripted; don't join —
            // the server thread exits on its own via the bounded accept.
            drop(handle);
        });
    }

    #[test]
    fn test_collect_traffic_router_error_propagates() {
        with_watchdog(|| {
            let (path, handle) = spawn_fake_multi_server(vec![
                json!({"ok": false, "error": "Router engine not available"}),
            ]);
            let err = collect_traffic(&path, Duration::from_secs(5), 10).unwrap_err();
            assert!(err.contains("Router engine not available"), "got: {}", err);
            handle.join().unwrap();
        });
    }

    #[test]
    fn test_router_start_cmd_shape() {
        let cmd = router_start_cmd("/dev/ttyUSB0", "/dev/ttyUSB1", 9600);
        assert_eq!(cmd["cmd"], "router_start");
        assert_eq!(cmd["config"]["port_a"], "/dev/ttyUSB0");
        assert_eq!(cmd["config"]["port_b"], "/dev/ttyUSB1");
        assert_eq!(cmd["config"]["config_a"]["baud_rate"], 9600);
        assert_eq!(cmd["config"]["config_b"]["baud_rate"], 9600);
        assert_eq!(cmd["config"]["auto_start"], false);
    }

    // ── direct_connect / direct_disconnect ───────────────────────────────

    #[test]
    fn test_parse_direct_session_id() {
        assert_eq!(
            parse_direct_session_id("Session: abc-123"),
            Some("abc-123".to_string())
        );
        // Trims surrounding whitespace.
        assert_eq!(
            parse_direct_session_id("Session:   xyz  "),
            Some("xyz".to_string())
        );
        // Non-session lines are ignored.
        assert_eq!(parse_direct_session_id("Socket: /tmp/x.sock"), None);
        assert_eq!(parse_direct_session_id("Port: /dev/x @ 9600 baud"), None);
        // Empty id is rejected.
        assert_eq!(parse_direct_session_id("Session:   "), None);
    }

    #[test]
    fn test_resolve_binate_binary_env_override() {
        // SAFETY: single-threaded test scope; no other test reads BINATE_BIN.
        std::env::set_var("BINATE_BIN", "/custom/path/to/binate");
        assert_eq!(
            resolve_binate_binary(),
            PathBuf::from("/custom/path/to/binate")
        );
        std::env::remove_var("BINATE_BIN");
    }

    #[cfg(unix)]
    #[test]
    fn test_is_text_file_busy_classifies_etxtbsy() {
        let busy = std::io::Error::from_raw_os_error(libc::ETXTBSY);
        assert!(is_text_file_busy(&busy));
        let other = std::io::Error::from_raw_os_error(libc::ENOENT);
        assert!(!is_text_file_busy(&other));
        // A non-OS error (no errno) must not be mistaken for ETXTBSY.
        let synthetic = std::io::Error::other("nope");
        assert!(!is_text_file_busy(&synthetic));
    }

    /// Write an executable script to a temp path. Used as a stand-in for the
    /// real `binate` binary so the spawn path is exercised without hardware.
    #[cfg(unix)]
    fn write_fake_binate(body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "fake-binate-{}-{}.sh",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, body).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn test_spawn_and_stop_direct_session() {
        // A fake binary that mimics `binate direct --background`: prints the
        // session line then blocks until killed.
        let fake = write_fake_binate(
            "#!/bin/sh\n\
             echo \"Session: fake-sess-42\"\n\
             echo \"Socket: /tmp/binate-fake-sess-42.sock\"\n\
             while true; do sleep 1; done\n",
        );
        let registry = DirectRegistry::default();
        let resp = spawn_direct_session(
            &registry,
            &fake,
            "/dev/fake",
            115200,
            false,
            Duration::from_secs(5),
        )
        .unwrap();

        assert_eq!(resp["ok"], true);
        assert_eq!(resp["session_id"], "fake-sess-42");
        assert_eq!(resp["port"], "/dev/fake");
        assert_eq!(resp["baud"], 115200);
        assert!(resp["pid"].as_u64().unwrap() > 0);
        assert_eq!(registry.children.lock().unwrap().len(), 1);

        // Stopping it removes it from the registry and reports the pid.
        let stop = stop_direct_session(&registry, "fake-sess-42").unwrap();
        assert_eq!(stop["ok"], true);
        assert_eq!(stop["stopped"], true);
        assert!(registry.children.lock().unwrap().is_empty());

        // Stopping an unknown session errors.
        let err = stop_direct_session(&registry, "nope").unwrap_err();
        assert!(err.contains("No headless session"), "got: {}", err);

        let _ = std::fs::remove_file(&fake);
    }

    #[cfg(unix)]
    #[test]
    fn test_spawn_direct_session_startup_failure() {
        // A fake binary that exits immediately with an error on stderr (mimics
        // a port-open failure) and never prints a session line.
        let fake = write_fake_binate(
            "#!/bin/sh\n\
             echo \"Error: /dev/nope open failed\" >&2\n\
             exit 1\n",
        );
        let registry = DirectRegistry::default();
        let err = spawn_direct_session(
            &registry,
            &fake,
            "/dev/nope",
            9600,
            false,
            Duration::from_secs(5),
        )
        .unwrap_err();

        assert!(
            err.contains("before reporting a session id"),
            "got: {}",
            err
        );
        assert!(err.contains("open failed"), "got: {}", err);
        assert!(registry.children.lock().unwrap().is_empty());

        let _ = std::fs::remove_file(&fake);
    }
}
