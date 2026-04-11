use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

/// Global session state
struct Session {
    process: Option<Child>,
    socket_path: Option<String>,
    port: Option<String>,
}

struct AppState {
    session: Mutex<Session>,
    macterm_bin: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct PortInfo {
    path: String,
    description: Option<String>,
    manufacturer: Option<String>,
    driver: Option<String>,
    vendor_id: Option<String>,
    product_id: Option<String>,
}

#[derive(Serialize, Clone)]
struct SessionStatus {
    connected: bool,
    bytes_sent: u64,
    bytes_received: u64,
}

/// Find the macterm-cli binary
fn find_macterm_binary() -> String {
    // Check common locations
    for path in &[
        // Dev build locations
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.build/debug/macterm-cli"),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.build/release/macterm-cli"),
        // Installed locations
        "/usr/local/bin/macterm",
        "/usr/local/bin/macterm-cli",
    ] {
        if std::path::Path::new(path).exists() {
            return path.to_string();
        }
    }
    // Fall back to PATH
    "macterm-cli".to_string()
}

/// Send a JSON command to the macterm socket and get the response
fn socket_cmd(
    socket_path: &str,
    cmd: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let mut stream =
        UnixStream::connect(socket_path).map_err(|e| format!("Socket connect: {}", e))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .ok();

    let msg = format!("{}\n", cmd);
    stream
        .write_all(msg.as_bytes())
        .map_err(|e| format!("Socket write: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|e| format!("Socket read: {}", e))?;

    serde_json::from_str(&response).map_err(|e| format!("JSON parse: {}", e))
}

#[tauri::command]
fn list_ports(state: State<AppState>) -> Result<Vec<PortInfo>, String> {
    let output = Command::new(&state.macterm_bin)
        .args(["ports", "--json"])
        .output()
        .map_err(|e| format!("Failed to run macterm: {}", e))?;

    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Failed to parse ports: {}", e))?;

    let ports = json["ports"]
        .as_array()
        .ok_or("No ports array")?
        .iter()
        .map(|p| PortInfo {
            path: p["path"].as_str().unwrap_or("").to_string(),
            description: p["description"].as_str().map(String::from),
            manufacturer: p["manufacturer"].as_str().map(String::from),
            driver: p["driver"].as_str().map(String::from),
            vendor_id: p["vendor_id"].as_str().map(String::from),
            product_id: p["product_id"].as_str().map(String::from),
        })
        .collect();

    Ok(ports)
}

#[tauri::command]
fn connect(port: String, baud: u32, state: State<AppState>, app: AppHandle) -> Result<(), String> {
    let mut session = state.session.lock().unwrap();

    // Kill existing session
    if let Some(ref mut proc) = session.process {
        let _ = proc.kill();
        let _ = proc.wait();
    }
    if let Some(ref path) = session.socket_path {
        let _ = std::fs::remove_file(path);
    }

    // Start macterm-cli direct in background
    let child = Command::new(&state.macterm_bin)
        .args([
            "direct",
            &port,
            "--baud",
            &baud.to_string(),
            "--background",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to start macterm: {}", e))?;

    session.process = Some(child);
    session.port = Some(port.clone());

    // Wait for socket to appear
    let port_name = std::path::Path::new(&port)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("unknown");

    // Find the socket (poll for up to 5 seconds)
    let mut socket_path = None;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(entries) = std::fs::read_dir("/tmp") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("macterm-") && name.ends_with(".sock") {
                    let path = entry.path().to_string_lossy().to_string();
                    // Try to connect to verify it's alive
                    if UnixStream::connect(&path).is_ok() {
                        socket_path = Some(path);
                        break;
                    }
                }
            }
        }
        if socket_path.is_some() {
            break;
        }
    }

    let sock = socket_path.ok_or("Timed out waiting for session socket")?;
    session.socket_path = Some(sock.clone());

    log::info!("Connected to {} via socket {}", port_name, sock);

    // Start RX streaming thread
    let app_handle = app.clone();
    let sock_for_stream = sock.clone();
    std::thread::spawn(move || {
        stream_rx_data(&sock_for_stream, &app_handle);
    });

    // Start status polling thread
    let sock_for_status = sock.clone();
    std::thread::spawn(move || {
        poll_status(&sock_for_status, &app);
    });

    Ok(())
}

/// Stream RX data from the session to the frontend
fn stream_rx_data(socket_path: &str, app: &AppHandle) {
    let stream = match UnixStream::connect(socket_path) {
        Ok(s) => s,
        Err(e) => {
            log::error!("RX stream connect failed: {}", e);
            return;
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok();

    let mut writer = stream.try_clone().unwrap();
    let subscribe = r#"{"cmd":"subscribe","channels":["rx"]}"#.to_string() + "\n";
    if writer.write_all(subscribe.as_bytes()).is_err() {
        return;
    }

    let reader = BufReader::new(stream);
    for line in reader.lines() {
        match line {
            Ok(text) => {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                    // RX events have "event":"rx" and "data" field
                    if json.get("event").and_then(|e| e.as_str()) == Some("rx") {
                        if let Some(data) = json.get("data").and_then(|d| d.as_str()) {
                            let _ = app.emit("serial-rx", data);
                        }
                    }
                }
            }
            Err(_) => continue, // timeout, keep trying
        }
    }
}

/// Poll session status periodically
fn poll_status(socket_path: &str, app: &AppHandle) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        match socket_cmd(socket_path, &serde_json::json!({"cmd": "session_info"})) {
            Ok(info) => {
                let status = SessionStatus {
                    connected: info["connected"].as_bool().unwrap_or(false),
                    bytes_sent: info["bytes_sent"].as_u64().unwrap_or(0),
                    bytes_received: info["bytes_received"].as_u64().unwrap_or(0),
                };
                let _ = app.emit("session-status", &status);
                if !status.connected {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

#[tauri::command]
fn send_data(data: String, state: State<AppState>) -> Result<(), String> {
    let session = state.session.lock().unwrap();
    let sock = session
        .socket_path
        .as_ref()
        .ok_or("Not connected")?;

    socket_cmd(sock, &serde_json::json!({"cmd": "send", "data": data}))?;
    Ok(())
}

#[tauri::command]
fn disconnect(state: State<AppState>) -> Result<(), String> {
    let mut session = state.session.lock().unwrap();
    if let Some(ref mut proc) = session.process {
        let _ = proc.kill();
        let _ = proc.wait();
    }
    if let Some(ref path) = session.socket_path {
        let _ = std::fs::remove_file(path);
    }
    session.process = None;
    session.socket_path = None;
    session.port = None;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let macterm_bin = find_macterm_binary();
    log::info!("Using macterm binary: {}", macterm_bin);

    tauri::Builder::default()
        .manage(AppState {
            session: Mutex::new(Session {
                process: None,
                socket_path: None,
                port: None,
            }),
            macterm_bin,
        })
        .invoke_handler(tauri::generate_handler![
            list_ports, connect, disconnect, send_data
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
