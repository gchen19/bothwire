//! Python scripting bridge — Unix domain socket server.
//!
//! Listens on `/tmp/macterm-{session-id}.sock`, accepts one client at a time,
//! reads newline-delimited JSON commands, and dispatches them. This implements
//! the same wire protocol as the Swift `ScriptServer.swift` so the existing
//! Python `macterm` client works unchanged.

use crate::decoders::{DecoderEngine, Direction};
use crate::hex_store::HexStore;
use crate::logger::{LogFormat, SessionLogger};
use crate::serial::{SerialConfig, SerialSession};

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Accumulates RX data for pattern matching and buffer inspection.
pub struct ReceiveBuffer {
    buffer: Arc<Mutex<String>>,
}

impl ReceiveBuffer {
    pub fn new() -> Self {
        Self {
            buffer: Arc::new(Mutex::new(String::new())),
        }
    }

    /// Feed received data (called from the serial reader callback).
    pub fn feed(&self, data: &[u8]) {
        let text = String::from_utf8_lossy(data);
        let mut buf = self.buffer.lock().unwrap();
        buf.push_str(&text);
    }

    /// Get buffer contents, optionally clearing.
    pub fn get(&self, clear: bool) -> String {
        let mut buf = self.buffer.lock().unwrap();
        let contents = buf.clone();
        if clear {
            buf.clear();
        }
        contents
    }

    /// Clear the buffer.
    pub fn clear(&self) {
        self.buffer.lock().unwrap().clear();
    }

    /// Wait for a literal pattern to appear in the buffer.
    /// Returns `Ok(buffer_snapshot)` on match or `Err(buffer_snapshot)` on timeout.
    pub fn wait_for(&self, pattern: &str, timeout: Duration) -> Result<String, String> {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let buf = self.buffer.lock().unwrap();
                if buf.contains(pattern) {
                    return Ok(buf.clone());
                }
            }
            if Instant::now() >= deadline {
                let buf = self.buffer.lock().unwrap();
                return Err(buf.clone());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Wait for a regex pattern to match in the buffer.
    /// Returns `Ok((matched_text, buffer_snapshot))` on match or `Err(buffer_snapshot)` on timeout.
    pub fn wait_for_regex(
        &self,
        pattern: &str,
        timeout: Duration,
    ) -> Result<(String, String), String> {
        let re = match regex::Regex::new(pattern) {
            Ok(r) => r,
            Err(e) => return Err(format!("Invalid regex: {}", e)),
        };
        let deadline = Instant::now() + timeout;
        loop {
            {
                let buf = self.buffer.lock().unwrap();
                if let Some(m) = re.find(&buf) {
                    return Ok((m.as_str().to_string(), buf.clone()));
                }
            }
            if Instant::now() >= deadline {
                let buf = self.buffer.lock().unwrap();
                return Err(buf.clone());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Shared references the ScriptServer needs for command dispatch.
pub struct ScriptDeps {
    pub session: Arc<Mutex<Option<SerialSession>>>,
    pub hex_store: Arc<Mutex<HexStore>>,
    pub decoder_engine: Arc<Mutex<DecoderEngine>>,
    pub receive_buffer: Arc<ReceiveBuffer>,
    pub logger: Arc<Mutex<SessionLogger>>,
}

/// Per-session Unix domain socket server for the Python scripting bridge.
pub struct ScriptServer {
    socket_path: String,
    listener_handle: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl ScriptServer {
    /// Create a new ScriptServer (does NOT start listening yet).
    pub fn new(session_id: &str) -> Self {
        Self {
            socket_path: format!("/tmp/macterm-{}.sock", session_id),
            listener_handle: None,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Create with a custom socket path (for testing).
    #[cfg(test)]
    pub fn with_path(path: &str) -> Self {
        Self {
            socket_path: path.to_string(),
            listener_handle: None,
            running: Arc::new(AtomicBool::new(false)),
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

        let listener = match UnixListener::bind(&self.socket_path) {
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

        let handle = std::thread::spawn(move || {
            log::info!("ScriptServer: listening on {}", socket_path);

            while running.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        log::info!("ScriptServer: client connected");
                        // Set blocking mode for the client stream
                        stream.set_nonblocking(false).ok();
                        handle_client(stream, &deps, &running);
                        log::info!("ScriptServer: client disconnected");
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
}

impl Drop for ScriptServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Handle a single connected client — read lines, dispatch commands, write responses.
fn handle_client(
    stream: std::os::unix::net::UnixStream,
    deps: &Arc<ScriptDeps>,
    running: &Arc<AtomicBool>,
) {
    // Set a read timeout so we periodically check if we should stop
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
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break, // Client disconnected or error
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
fn dispatch_command(json_str: &str, deps: &ScriptDeps) -> String {
    let parsed: serde_json::Value = match serde_json::from_str(json_str) {
        Ok(v) => v,
        Err(_) => return error_response("Invalid JSON command"),
    };

    let cmd = match parsed.get("cmd").and_then(|v| v.as_str()) {
        Some(c) => c,
        None => return error_response("Missing 'cmd' field"),
    };

    match cmd {
        "send" => handle_send(&parsed, deps),
        "send_hex" => handle_send_hex(&parsed, deps),
        "send_break" => handle_send_break(deps),
        "wait_for" => handle_wait_for(&parsed, deps),
        "wait_for_regex" => handle_wait_for_regex(&parsed, deps),
        "get_buffer" => handle_get_buffer(&parsed, deps),
        "session_info" => handle_session_info(deps),
        "modem_status" => handle_modem_status(deps),
        "set_dtr" => handle_set_dtr(&parsed, deps),
        "set_rts" => handle_set_rts(&parsed, deps),
        "hex_dump" => handle_hex_dump(deps),
        "hex_clear" => handle_hex_clear(deps),
        "decoder_list" => handle_decoder_list(deps),
        "decoder_enable" => handle_decoder_enable(&parsed, deps),
        "decoder_disable" => handle_decoder_disable(&parsed, deps),
        "decoder_messages" => handle_decoder_messages(&parsed, deps),
        "config_get" => handle_config_get(deps),
        "config_update" => handle_config_update(&parsed, deps),
        "sleep" => handle_sleep(&parsed),
        "log" => handle_log(&parsed),
        "log_start" => handle_log_start(&parsed, deps),
        "log_stop" => handle_log_stop(&parsed, deps),
        _ => error_response(&format!("Unknown command: {}", cmd)),
    }
}

// ── Command Handlers ──────────────────────────────────────────────────

fn handle_send(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let data = match parsed.get("data").and_then(|v| v.as_str()) {
        Some(d) => d,
        None => return error_response("Missing or invalid 'data' field"),
    };

    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };

    let bytes = data.as_bytes();
    match session.write(bytes) {
        Ok(_) => {
            if let Ok(mut hs) = deps.hex_store.lock() {
                hs.append_tx(bytes);
            }
            ok_response()
        }
        Err(e) => error_response(&e),
    }
}

fn handle_send_hex(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let hex_str = match parsed.get("data").and_then(|v| v.as_str()) {
        Some(d) => d,
        None => return error_response("Missing 'data' field"),
    };

    let bytes: Vec<u8> = hex_str
        .split_whitespace()
        .filter_map(|h| u8::from_str_radix(h, 16).ok())
        .collect();

    if bytes.is_empty() {
        return error_response("Invalid hex data");
    }

    let guard = deps.session.lock().unwrap();
    let session = match guard.as_ref() {
        Some(s) => s,
        None => return error_response("No serial connection"),
    };

    match session.write(&bytes) {
        Ok(_) => {
            if let Ok(mut hs) = deps.hex_store.lock() {
                hs.append_tx(&bytes);
            }
            ok_response()
        }
        Err(e) => error_response(&e),
    }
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

fn handle_wait_for(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let pattern = match parsed.get("pattern").and_then(|v| v.as_str()) {
        Some(p) => p,
        None => return error_response("Missing 'pattern' field"),
    };
    let timeout = parsed
        .get("timeout")
        .and_then(|v| v.as_f64())
        .unwrap_or(10.0);
    let duration = Duration::from_secs_f64(timeout);

    match deps.receive_buffer.wait_for(pattern, duration) {
        Ok(buffer) => {
            serde_json::json!({"ok": true, "match": pattern, "buffer": buffer}).to_string()
        }
        Err(buffer) => {
            serde_json::json!({"ok": false, "error": "timeout", "buffer": buffer}).to_string()
        }
    }
}

fn handle_wait_for_regex(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let pattern = match parsed.get("pattern").and_then(|v| v.as_str()) {
        Some(p) => p,
        None => return error_response("Missing 'pattern' field"),
    };
    let timeout = parsed
        .get("timeout")
        .and_then(|v| v.as_f64())
        .unwrap_or(10.0);
    let duration = Duration::from_secs_f64(timeout);

    match deps.receive_buffer.wait_for_regex(pattern, duration) {
        Ok((matched, buffer)) => {
            serde_json::json!({"ok": true, "match": matched, "buffer": buffer}).to_string()
        }
        Err(buffer) => {
            // Could be a regex parse error (no "timeout" prefix) or actual timeout
            if buffer.starts_with("Invalid regex:") {
                error_response(&buffer)
            } else {
                serde_json::json!({"ok": false, "error": "timeout", "buffer": buffer}).to_string()
            }
        }
    }
}

fn handle_get_buffer(parsed: &serde_json::Value, deps: &ScriptDeps) -> String {
    let clear = parsed
        .get("clear")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let contents = deps.receive_buffer.get(clear);
    serde_json::json!({"ok": true, "buffer": contents}).to_string()
}

fn handle_session_info(deps: &ScriptDeps) -> String {
    let guard = deps.session.lock().unwrap();
    match guard.as_ref() {
        Some(session) => {
            let status = session.status();
            serde_json::json!({
                "ok": true,
                "connected": status.connected,
                "port": status.port,
                "bytes_sent": status.bytes_sent,
                "bytes_received": status.bytes_received,
            })
            .to_string()
        }
        None => serde_json::json!({
            "ok": true,
            "connected": false,
            "port": "",
            "bytes_sent": 0,
            "bytes_received": 0,
        })
        .to_string(),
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

fn handle_hex_dump(deps: &ScriptDeps) -> String {
    let mut hs = deps.hex_store.lock().unwrap();
    hs.flush_pending();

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

    let engine = deps.decoder_engine.lock().unwrap();
    let msgs = engine.messages(since, limit);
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

fn handle_log(parsed: &serde_json::Value) -> String {
    let message = parsed
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let level = parsed
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("info");
    log::info!("[script:{}] {}", level, message);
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
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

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

    // ── Server Lifecycle Tests ────────────────────────────────────────

    #[test]
    fn test_server_socket_lifecycle() {
        let socket_path = format!(
            "/tmp/macterm-test-lifecycle-{}.sock",
            std::process::id()
        );
        let mut server = ScriptServer::with_path(&socket_path);

        assert!(!server.is_running());
        assert!(!std::path::Path::new(&socket_path).exists());

        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
        });

        server.start(deps);
        assert!(server.is_running());
        // Socket file should exist
        std::thread::sleep(Duration::from_millis(200));
        assert!(std::path::Path::new(&socket_path).exists());

        server.stop();
        assert!(!server.is_running());
        // Socket file should be cleaned up
        std::thread::sleep(Duration::from_millis(200));
        assert!(!std::path::Path::new(&socket_path).exists());
    }

    // ── Command Dispatch Tests ────────────────────────────────────────

    fn make_deps() -> ScriptDeps {
        ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
        }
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
        let resp =
            dispatch_command(r#"{"cmd": "log", "message": "test msg", "level": "info"}"#, &deps);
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
        };

        // Enable
        let resp = dispatch_command(
            r#"{"cmd": "decoder_enable", "id": "at-commands"}"#,
            &deps,
        );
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
        let resp = dispatch_command(
            r#"{"cmd": "decoder_disable", "id": "at-commands"}"#,
            &deps,
        );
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
        assert!(v["messages"].as_array().unwrap().len() >= 1);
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
        let resp = dispatch_command(
            r#"{"cmd": "config_update", "baud_rate": 9600}"#,
            &deps,
        );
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
                "macterm-test-log-start-{}-{}.log",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .to_string_lossy()
            .to_string();

        let cmd = format!(r#"{{"cmd": "log_start", "path": "{}"}}"#, log_path);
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
                "macterm-test-log-ts-{}-{}.log",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ))
            .to_string_lossy()
            .to_string();

        let cmd = format!(
            r#"{{"cmd": "log_start", "path": "{}", "timestamped": true}}"#,
            log_path
        );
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
        let cmd =
            r#"{"cmd": "log_start", "path": "/this/surely/does/not/exist/macterm.log"}"#;
        let resp = dispatch_command(cmd, &deps);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["ok"], false);
        assert!(!deps.logger.lock().unwrap().is_active());
    }

    // ── Python Client Compatibility Test ──────────────────────────────

    #[test]
    fn test_python_client_compatibility() {
        let socket_path = format!(
            "/tmp/macterm-test-compat-{}.sock",
            std::process::id()
        );
        let mut server = ScriptServer::with_path(&socket_path);

        let receive_buffer = Arc::new(ReceiveBuffer::new());
        receive_buffer.feed(b"some serial data");

        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer,
            logger: Arc::new(Mutex::new(SessionLogger::new())),
        });

        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        // Connect like the Python client does
        let mut stream = UnixStream::connect(&socket_path).expect("connect to socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        // Test session_info — the most common first command
        let cmd = r#"{"cmd": "session_info"}"#;
        stream
            .write_all(format!("{}\n", cmd).as_bytes())
            .unwrap();

        let mut reader = BufReader::new(stream.try_clone().unwrap());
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
        stream
            .write_all(format!("{}\n", cmd2).as_bytes())
            .unwrap();

        let mut response2 = String::new();
        reader.read_line(&mut response2).unwrap();

        let v2: serde_json::Value = serde_json::from_str(response2.trim()).unwrap();
        assert_eq!(v2["ok"], true);
        assert_eq!(v2["buffer"], "some serial data");

        // Test log command
        let cmd3 = r#"{"cmd": "log", "message": "test", "level": "info"}"#;
        stream
            .write_all(format!("{}\n", cmd3).as_bytes())
            .unwrap();

        let mut response3 = String::new();
        reader.read_line(&mut response3).unwrap();

        let v3: serde_json::Value = serde_json::from_str(response3.trim()).unwrap();
        assert_eq!(v3["ok"], true);

        // Clean up
        drop(reader);
        server.stop();
    }
}
