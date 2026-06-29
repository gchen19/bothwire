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

/// Connect, write one JSON command line, read one JSON response line.
/// 10 second overall timeout (matches `binate` CLI's behavior).
fn send_socket_command(socket_path: &str, cmd: Value) -> Result<Value, String> {
    if !ipc::socket_available(socket_path) {
        return Err(format!(
            "Socket not found at {}. Is Binate running?",
            socket_path
        ));
    }
    let mut stream =
        LocalStream::connect(socket_path).map_err(|e| format!("Connect {}: {}", socket_path, e))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| format!("set_read_timeout: {}", e))?;
    let mut line = cmd.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("write: {}", e))?;
    let mut buf = Vec::with_capacity(4096);
    let mut scratch = [0u8; 2048];
    loop {
        let n = stream
            .read(&mut scratch)
            .map_err(|e| format!("read: {}", e))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&scratch[..n]);
        if buf.contains(&b'\n') {
            break;
        }
    }
    let eol = buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len());
    let line = std::str::from_utf8(&buf[..eol]).map_err(|e| format!("utf8: {}", e))?;
    serde_json::from_str::<Value>(line).map_err(|e| format!("parse {}: {}", e, line))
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
        let (path, captured) = spawn_fake_server(json!({"ok": true, "result": "hello"}));
        let resp = send_socket_command(&path, json!({"cmd": "ping"})).unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["result"], "hello");
        let got = captured.lock().unwrap().clone().unwrap();
        assert_eq!(got["cmd"], "ping");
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
