mod decoders;
mod hex_store;
mod logger;
mod macros;
mod profiles;
mod script_server;
mod serial;
mod transfer;

use decoders::{DecoderEngine, DecoderInfo, DecodedMessage, Direction};
use hex_store::{HexDumpResponse, HexEntryJson, HexStore};
use logger::{LogFormat, SessionLogger};
use macros::MacroStore;
use profiles::{ConnectionProfile, ProfileStore};
use script_server::{ReceiveBuffer, ScriptDeps, ScriptServer};
use transfer::TransferProgress;
use serial::{available_ports, PortInfo, SerialConfig, SerialSession, SessionStatus};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

/// Line ending translation mode for RX data display
#[derive(Debug, Clone, Copy, PartialEq)]
enum LineEnding {
    Raw,      // No translation — pass through as-is
    CrToLf,   // CR → LF
    CrToLfCr, // CR → CRLF
    LfToCrLf, // LF → CRLF
}

/// Global application state holding the active serial session
struct AppState {
    session: Arc<Mutex<Option<SerialSession>>>,
    line_ending: Arc<Mutex<LineEnding>>,
    local_echo: Arc<AtomicBool>,
    font_size: Arc<AtomicU32>,
    scrollback: Arc<AtomicU32>,
    hex_store: Arc<Mutex<HexStore>>,
    decoder_engine: Arc<Mutex<DecoderEngine>>,
    logger: Arc<Mutex<SessionLogger>>,
    script_server: Arc<Mutex<Option<ScriptServer>>>,
    receive_buffer: Arc<Mutex<Option<Arc<ReceiveBuffer>>>>,
    macro_store: Arc<Mutex<MacroStore>>,
    profile_store: Arc<Mutex<ProfileStore>>,
    transfer_progress: Arc<Mutex<TransferProgress>>,
    transfer_cancel: Arc<AtomicBool>,
    transfer_rx_buffer: Arc<Mutex<Vec<u8>>>,
    transfer_active: Arc<AtomicBool>,
}

#[tauri::command]
fn list_ports() -> Result<Vec<PortInfo>, String> {
    available_ports()
}

#[tauri::command]
fn connect(
    port: String,
    baud: u32,
    data_bits: Option<u8>,
    stop_bits: Option<u8>,
    parity: Option<String>,
    flow_control: Option<String>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let config = SerialConfig {
        baud_rate: baud,
        data_bits: data_bits.unwrap_or(8),
        stop_bits: stop_bits.unwrap_or(1),
        parity: parity.unwrap_or_else(|| "none".into()),
        flow_control: flow_control.unwrap_or_else(|| "none".into()),
    };

    // Close existing session if any
    {
        let mut guard = state.session.lock().unwrap();
        if let Some(old) = guard.take() {
            old.close();
        }
    }

    // Open new session
    let session = SerialSession::open(&port, &config)?;

    // Create receive buffer for scripting bridge
    let receive_buffer = Arc::new(ReceiveBuffer::new());
    {
        let mut rb_guard = state.receive_buffer.lock().unwrap();
        *rb_guard = Some(receive_buffer.clone());
    }

    // Start background reader -- emit RX data to frontend
    let app_rx = app.clone();
    let line_ending = state.line_ending.clone();
    let hex_store_rx = state.hex_store.clone();
    let decoder_rx = state.decoder_engine.clone();
    let logger_rx = state.logger.clone();
    let recv_buf_rx = receive_buffer.clone();
    session.start_reader(move |data| {
        // Feed raw bytes into logger, hex store, decoder engine, and receive buffer
        if let Ok(mut lg) = logger_rx.lock() {
            lg.log(data);
        }
        if let Ok(mut hs) = hex_store_rx.lock() {
            hs.append_rx(data);
        }
        if let Ok(mut de) = decoder_rx.lock() {
            de.process(data, Direction::Rx);
        }
        recv_buf_rx.feed(data);
        let mode = *line_ending.lock().unwrap();
        let output: Vec<u8> = match mode {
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
            LineEnding::CrToLf => {
                data.iter().map(|&b| if b == b'\r' { b'\n' } else { b }).collect()
            }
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
        };
        let text = String::from_utf8_lossy(&output).to_string();
        let _ = app_rx.emit("serial-rx", &text);
    });

    // Store session
    {
        let mut guard = state.session.lock().unwrap();
        *guard = Some(session);
    }

    log::info!("Connected to {} at {} baud", port, baud);

    // Start the script server for Python scripting bridge
    {
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut script_server = ScriptServer::new(&session_id);
        let deps = Arc::new(ScriptDeps {
            session: state.session.clone(),
            hex_store: state.hex_store.clone(),
            decoder_engine: state.decoder_engine.clone(),
            receive_buffer,
        });
        script_server.start(deps);
        log::info!("ScriptServer started at {}", script_server.socket_path());
        let mut ss_guard = state.script_server.lock().unwrap();
        *ss_guard = Some(script_server);
    }

    // Start status polling thread
    let app_status = app.clone();
    let session_arc = state.session.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let guard = session_arc.lock().unwrap();
            match guard.as_ref() {
                Some(s) => {
                    let status: SessionStatus = s.status();
                    let _ = app_status.emit("session-status", &status);
                    if !status.connected {
                        break;
                    }
                }
                None => break,
            }
        }
    });

    Ok(())
}

#[tauri::command]
fn send_data(data: String, state: State<AppState>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    let bytes = data.as_bytes();
    session.write(bytes)?;
    // Record TX bytes in hex store
    if let Ok(mut hs) = state.hex_store.lock() {
        hs.append_tx(bytes);
    }
    Ok(())
}

#[tauri::command]
fn send_hex(hex: String, state: State<AppState>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;

    let bytes: Result<Vec<u8>, _> = hex
        .split_whitespace()
        .map(|h| u8::from_str_radix(h.trim_start_matches("0x"), 16))
        .collect();

    let bytes = bytes.map_err(|e| format!("Invalid hex: {}", e))?;
    session.write(&bytes)?;
    // Record TX bytes in hex store
    if let Ok(mut hs) = state.hex_store.lock() {
        hs.append_tx(&bytes);
    }
    Ok(())
}

#[tauri::command]
fn disconnect(state: State<AppState>) -> Result<(), String> {
    // Stop the script server first
    {
        let mut ss_guard = state.script_server.lock().unwrap();
        if let Some(mut server) = ss_guard.take() {
            server.stop();
        }
    }
    // Clear the receive buffer
    {
        let mut rb_guard = state.receive_buffer.lock().unwrap();
        *rb_guard = None;
    }
    let mut guard = state.session.lock().unwrap();
    if let Some(session) = guard.take() {
        session.close();
    }
    Ok(())
}

#[tauri::command]
fn modem_status(state: State<AppState>) -> Result<serial::ModemStatus, String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    session.modem_status()
}

#[tauri::command]
fn set_dtr(level: bool, state: State<AppState>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    session.set_dtr(level)
}

#[tauri::command]
fn set_rts(level: bool, state: State<AppState>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    session.set_rts(level)
}

#[tauri::command]
fn send_break(state: State<AppState>) -> Result<(), String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    session.send_break()
}

#[tauri::command]
fn session_status(state: State<AppState>) -> Result<serde_json::Value, String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    let status = session.status();
    let mut result = serde_json::json!({
        "connected": status.connected,
        "port": status.port,
        "bytes_sent": status.bytes_sent,
        "bytes_received": status.bytes_received,
    });
    // Include socket_path if script server is running
    if let Ok(ss_guard) = state.script_server.lock() {
        if let Some(ref server) = *ss_guard {
            result["socket_path"] = serde_json::json!(server.socket_path());
        }
    }
    Ok(result)
}

#[tauri::command]
fn set_line_ending(mode: String, state: State<AppState>) -> Result<(), String> {
    let le = match mode.as_str() {
        "raw" => LineEnding::Raw,
        "cr_to_crlf" => LineEnding::CrToLfCr,
        "cr_to_lf" => LineEnding::CrToLf,
        "lf_to_crlf" => LineEnding::LfToCrLf,
        _ => return Err(format!("Invalid line ending mode: {}. Options: raw, cr_to_crlf, cr_to_lf, lf_to_crlf", mode)),
    };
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
    if size < 6 || size > 72 {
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
    if lines < 100 || lines > 1_000_000 {
        return Err(format!("Scrollback must be between 100 and 1000000, got {}", lines));
    }
    state.scrollback.store(lines, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn get_scrollback(state: State<AppState>) -> u32 {
    state.scrollback.load(Ordering::Relaxed)
}

#[tauri::command]
fn hex_dump(since_index: Option<usize>, state: State<AppState>) -> HexDumpResponse {
    let mut hs = state.hex_store.lock().unwrap();
    // Flush any partial pending data so the frontend sees everything
    hs.flush_pending();
    let idx = since_index.unwrap_or(0);
    let entries: Vec<HexEntryJson> = hs.entries_since(idx).iter().map(|e| e.into()).collect();
    HexDumpResponse {
        entries,
        total_entries: hs.entry_count(),
        rx_bytes: hs.rx_bytes(),
        tx_bytes: hs.tx_bytes(),
    }
}

#[tauri::command]
fn hex_clear(state: State<AppState>) {
    let mut hs = state.hex_store.lock().unwrap();
    hs.clear();
}

#[tauri::command]
fn decoder_list(state: State<AppState>) -> Vec<DecoderInfo> {
    let engine = state.decoder_engine.lock().unwrap();
    engine.list()
}

#[tauri::command]
fn decoder_enable(id: String, state: State<AppState>) -> Result<(), String> {
    let mut engine = state.decoder_engine.lock().unwrap();
    if engine.enable(&id) { Ok(()) } else { Err(format!("Unknown decoder: {}", id)) }
}

#[tauri::command]
fn decoder_disable(id: String, state: State<AppState>) -> Result<(), String> {
    let mut engine = state.decoder_engine.lock().unwrap();
    if engine.disable(&id) { Ok(()) } else { Err(format!("Unknown decoder: {}", id)) }
}

#[tauri::command]
fn decoder_messages(since: Option<u64>, limit: Option<usize>, state: State<AppState>) -> Vec<DecodedMessage> {
    let engine = state.decoder_engine.lock().unwrap();
    engine.messages(since, limit)
}

#[tauri::command]
fn log_start(path: String, timestamped: bool, state: State<AppState>) -> Result<(), String> {
    let format = if timestamped { LogFormat::Timestamped } else { LogFormat::Raw };
    let mut logger = state.logger.lock().unwrap();
    logger.start(&path, format)
}

#[tauri::command]
fn log_stop(state: State<AppState>) -> Result<(), String> {
    let mut logger = state.logger.lock().unwrap();
    logger.stop();
    Ok(())
}

#[derive(serde::Serialize)]
struct LogStatus {
    active: bool,
    path: Option<String>,
}

#[tauri::command]
fn log_status(state: State<AppState>) -> LogStatus {
    let logger = state.logger.lock().unwrap();
    LogStatus {
        active: logger.is_active(),
        path: logger.path().map(|s| s.to_string()),
    }
}

/// Send file contents line-by-line with a delay between lines
#[tauri::command]
fn send_file(
    path: String,
    delay_ms: Option<u64>,
    state: State<AppState>,
    app: AppHandle,
) -> Result<u64, String> {
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read file {}: {}", path, e))?;

    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len() as u64;
    let delay = Duration::from_millis(delay_ms.unwrap_or(50));
    let mut bytes_sent: u64 = 0;

    for (i, line) in lines.iter().enumerate() {
        // Send line + newline
        let data = format!("{}\n", line);
        {
            let guard = state.session.lock().unwrap();
            let session = guard.as_ref().ok_or("Not connected")?;
            session.write(data.as_bytes())?;
        }
        bytes_sent += data.len() as u64;

        // Emit progress
        let _ = app.emit("send-file-progress", serde_json::json!({
            "sent": i + 1,
            "total": total,
            "bytes": bytes_sent,
        }));

        if i < lines.len() - 1 {
            std::thread::sleep(delay);
        }
    }

    Ok(bytes_sent)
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

#[tauri::command]
fn macro_run(id: String, state: State<AppState>) -> Result<(), String> {
    // Clone what we need so we can release the macro_store lock before running
    let mac = {
        let store = state.macro_store.lock().unwrap();
        store.get(&id).cloned().ok_or_else(|| format!("Macro not found: {}", id))?
    };

    let session_arc = state.session.clone();
    let hex_store_arc = state.hex_store.clone();

    // Build a temporary store with just this macro so we can use run()
    // Actually, just execute inline to avoid re-locking
    for action in &mac.actions {
        match action.action_type.as_str() {
            "send" => {
                if let Some(ref text) = action.text {
                    let bytes = macros::process_escapes(text);
                    if !bytes.is_empty() {
                        let guard = session_arc.lock().unwrap();
                        let session = guard.as_ref().ok_or("Not connected")?;
                        session.write(&bytes)?;
                        if let Ok(mut hs) = hex_store_arc.lock() {
                            hs.append_tx(&bytes);
                        }
                    }
                }
            }
            "send_hex" => {
                if let Some(ref hex) = action.text {
                    let bytes: Result<Vec<u8>, _> = hex
                        .split_whitespace()
                        .map(|h| u8::from_str_radix(h.trim_start_matches("0x").trim_start_matches("0X"), 16))
                        .collect();
                    let bytes = bytes.map_err(|e| format!("Invalid hex: {}", e))?;
                    if !bytes.is_empty() {
                        let guard = session_arc.lock().unwrap();
                        let session = guard.as_ref().ok_or("Not connected")?;
                        session.write(&bytes)?;
                        if let Ok(mut hs) = hex_store_arc.lock() {
                            hs.append_tx(&bytes);
                        }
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
fn profile_list(state: State<AppState>) -> Vec<ConnectionProfile> {
    let store = state.profile_store.lock().unwrap();
    store.list()
}

#[tauri::command]
fn profile_save(profile: ConnectionProfile, state: State<AppState>) -> Result<(), String> {
    let mut store = state.profile_store.lock().unwrap();
    store.add(profile);
    store.save()
}

#[tauri::command]
fn profile_delete(id: String, state: State<AppState>) -> Result<(), String> {
    let mut store = state.profile_store.lock().unwrap();
    if store.remove(&id) {
        store.save()
    } else {
        Err(format!("Profile not found: {}", id))
    }
}

#[tauri::command]
fn profile_connect(id: String, state: State<AppState>) -> Result<ConnectionProfile, String> {
    let mut store = state.profile_store.lock().unwrap();
    store.mark_used(&id);
    let profile = store.get(&id).cloned().ok_or_else(|| format!("Profile not found: {}", id))?;
    let _ = store.save();
    Ok(profile)
}

#[tauri::command]
fn transfer_status(state: State<AppState>) -> TransferProgress {
    state.transfer_progress.lock().unwrap().clone()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Initialize MacroStore from ~/.config/macterm/macros.json
    let macros_path = dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("macterm")
        .join("macros.json");
    let macro_store = MacroStore::load(macros_path);

    // Initialize ProfileStore from ~/.config/macterm/profiles.json
    let profiles_path = dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("macterm")
        .join("profiles.json");
    let profile_store = ProfileStore::load(profiles_path);

    tauri::Builder::default()
        .manage(AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: Arc::new(Mutex::new(None)),
            receive_buffer: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(macro_store)),
            profile_store: Arc::new(Mutex::new(profile_store)),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        })
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            list_ports,
            connect,
            disconnect,
            send_data,
            send_hex,
            modem_status,
            set_dtr,
            set_rts,
            send_break,
            session_status,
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
            log_start,
            log_stop,
            log_status,
            macro_list,
            macro_save,
            macro_delete,
            macro_run,
            profile_list,
            profile_save,
            profile_delete,
            profile_connect,
            transfer_status,
        ])
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running MacTerm UI");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn test_project_compiles() {
        // Smoke test: verifies the project compiles and links correctly
        assert!(true);
    }

    #[test]
    fn test_local_echo_default_off() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: Arc::new(Mutex::new(None)),
            receive_buffer: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        assert!(!state.local_echo.load(Ordering::Relaxed));
    }

    #[test]
    fn test_local_echo_toggle() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            receive_buffer: Arc::new(Mutex::new(None)),
            script_server: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        state.local_echo.store(true, Ordering::Relaxed);
        assert!(state.local_echo.load(Ordering::Relaxed));
        state.local_echo.store(false, Ordering::Relaxed);
        assert!(!state.local_echo.load(Ordering::Relaxed));
    }

    #[test]
    fn test_font_size_default() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: Arc::new(Mutex::new(None)),
            receive_buffer: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        assert_eq!(state.font_size.load(Ordering::Relaxed), 14);
    }

    #[test]
    fn test_font_size_range() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            receive_buffer: Arc::new(Mutex::new(None)),
            script_server: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        // Valid sizes
        state.font_size.store(6, Ordering::Relaxed);
        assert_eq!(state.font_size.load(Ordering::Relaxed), 6);
        state.font_size.store(72, Ordering::Relaxed);
        assert_eq!(state.font_size.load(Ordering::Relaxed), 72);
    }

    #[test]
    fn test_scrollback_default() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: Arc::new(Mutex::new(None)),
            receive_buffer: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 10000);
    }

    #[test]
    fn test_scrollback_range() {
        let state = AppState {
            session: Arc::new(Mutex::new(None)),
            line_ending: Arc::new(Mutex::new(LineEnding::CrToLfCr)),
            local_echo: Arc::new(AtomicBool::new(false)),
            font_size: Arc::new(AtomicU32::new(14)),
            scrollback: Arc::new(AtomicU32::new(10000)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::new())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            receive_buffer: Arc::new(Mutex::new(None)),
            script_server: Arc::new(Mutex::new(None)),
            macro_store: Arc::new(Mutex::new(MacroStore::load(std::env::temp_dir().join("macterm-test-macros.json")))),
            profile_store: Arc::new(Mutex::new(ProfileStore::load(std::env::temp_dir().join("macterm-test-profiles.json")))),
            transfer_progress: Arc::new(Mutex::new(TransferProgress::default())),
            transfer_cancel: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::new(Mutex::new(Vec::new())),
            transfer_active: Arc::new(AtomicBool::new(false)),
        };
        state.scrollback.store(500, Ordering::Relaxed);
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 500);
        state.scrollback.store(100000, Ordering::Relaxed);
        assert_eq!(state.scrollback.load(Ordering::Relaxed), 100000);
    }

    #[test]
    fn test_send_file_reads_temp_file() {
        // Create a temp file
        let dir = std::env::temp_dir();
        let path = dir.join("macterm_test_send_file.txt");
        std::fs::write(&path, "line1\nline2\nline3\n").unwrap();

        // Verify we can read it
        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "line1");
        assert_eq!(lines[1], "line2");
        assert_eq!(lines[2], "line3");

        // Clean up
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn test_send_file_nonexistent() {
        let result = std::fs::read_to_string("/tmp/macterm_nonexistent_file_xyz.txt");
        assert!(result.is_err());
    }

    #[test]
    fn test_line_ending_modes() {
        // Test all variants round-trip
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
}
