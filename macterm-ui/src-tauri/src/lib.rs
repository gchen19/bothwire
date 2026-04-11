mod serial;

use serial::{available_ports, PortInfo, SerialConfig, SerialSession, SessionStatus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

/// Global application state holding the active serial session
struct AppState {
    session: Arc<Mutex<Option<SerialSession>>>,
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

    // Start background reader -- emit RX data to frontend
    let app_rx = app.clone();
    session.start_reader(move |data| {
        let text = String::from_utf8_lossy(data).to_string();
        let _ = app_rx.emit("serial-rx", &text);
    });

    // Store session
    {
        let mut guard = state.session.lock().unwrap();
        *guard = Some(session);
    }

    log::info!("Connected to {} at {} baud", port, baud);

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
    session.write(data.as_bytes())?;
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
    Ok(())
}

#[tauri::command]
fn disconnect(state: State<AppState>) -> Result<(), String> {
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
fn session_status(state: State<AppState>) -> Result<SessionStatus, String> {
    let guard = state.session.lock().unwrap();
    let session = guard.as_ref().ok_or("Not connected")?;
    Ok(session.status())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            session: Arc::new(Mutex::new(None)),
        })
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
    #[test]
    fn test_project_compiles() {
        // Smoke test: verifies the project compiles and links correctly
        assert!(true);
    }
}
