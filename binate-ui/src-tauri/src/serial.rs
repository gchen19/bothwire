use serde::{Deserialize, Serialize};
use serialport::{self, DataBits, FlowControl, Parity, SerialPort, StopBits};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Serial port configuration
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialConfig {
    pub baud_rate: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: String,
    pub flow_control: String,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            baud_rate: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
        }
    }
}

/// Information about a discovered serial port
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortInfo {
    pub path: String,
    pub description: Option<String>,
    pub manufacturer: Option<String>,
    pub vendor_id: Option<String>,
    pub product_id: Option<String>,
    pub serial_number: Option<String>,
    pub port_type: String,
}

/// Modem signal status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModemStatus {
    pub cts: bool,
    pub dsr: bool,
    pub dcd: bool,
    pub ri: bool,
}

/// Session status (emitted to frontend)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatus {
    pub connected: bool,
    pub port: String,
    pub bytes_sent: u64,
    pub bytes_received: u64,
}

/// A serial session wrapping a serial port with background read thread
#[allow(dead_code)]
pub struct SerialSession {
    port: Mutex<Option<Box<dyn SerialPort>>>,
    port_path: String,
    config: Mutex<SerialConfig>,
    running: Arc<AtomicBool>,
    bytes_sent: Arc<AtomicU64>,
    bytes_received: Arc<AtomicU64>,
    read_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for SerialSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SerialSession")
            .field("port_path", &self.port_path)
            .field("running", &self.running.load(Ordering::Relaxed))
            .finish()
    }
}

impl SerialSession {
    /// Open a serial port with the given configuration
    pub fn open(port_path: &str, config: &SerialConfig) -> Result<Self, String> {
        let data_bits = match config.data_bits {
            5 => DataBits::Five,
            6 => DataBits::Six,
            7 => DataBits::Seven,
            8 => DataBits::Eight,
            _ => return Err(format!("Invalid data bits: {}", config.data_bits)),
        };

        let stop_bits = match config.stop_bits {
            1 => StopBits::One,
            2 => StopBits::Two,
            _ => return Err(format!("Invalid stop bits: {}", config.stop_bits)),
        };

        let parity = match config.parity.to_lowercase().as_str() {
            "none" => Parity::None,
            "odd" => Parity::Odd,
            "even" => Parity::Even,
            _ => return Err(format!("Invalid parity: {}", config.parity)),
        };

        let flow_control = match config.flow_control.to_lowercase().as_str() {
            "none" => FlowControl::None,
            "hardware" | "rtscts" => FlowControl::Hardware,
            "software" | "xonxoff" => FlowControl::Software,
            _ => return Err(format!("Invalid flow control: {}", config.flow_control)),
        };

        let port = serialport::new(port_path, config.baud_rate)
            .data_bits(data_bits)
            .stop_bits(stop_bits)
            .parity(parity)
            .flow_control(flow_control)
            .timeout(Duration::from_millis(100))
            .open()
            .map_err(|e| format!("Failed to open {}: {}", port_path, e))?;

        Ok(Self {
            port: Mutex::new(Some(port)),
            port_path: port_path.to_string(),
            config: Mutex::new(config.clone()),
            running: Arc::new(AtomicBool::new(true)),
            bytes_sent: Arc::new(AtomicU64::new(0)),
            bytes_received: Arc::new(AtomicU64::new(0)),
            read_thread: Mutex::new(None),
        })
    }

    /// Test-only: construct a disconnected session (no real port opened).
    /// Cross-platform — lets session-management tests build a `SessionEntry`
    /// without a serial device or PTY (PTYs don't exist on Windows).
    #[cfg(test)]
    pub(crate) fn disconnected_for_test(port_path: &str, config: &SerialConfig) -> Self {
        Self {
            port: Mutex::new(None),
            port_path: port_path.to_string(),
            config: Mutex::new(config.clone()),
            running: Arc::new(AtomicBool::new(false)),
            bytes_sent: Arc::new(AtomicU64::new(0)),
            bytes_received: Arc::new(AtomicU64::new(0)),
            read_thread: Mutex::new(None),
        }
    }

    /// Get a clone of the current serial configuration.
    pub fn config(&self) -> SerialConfig {
        self.config.lock().unwrap().clone()
    }

    /// Reconfigure the open serial port in-place with a new config.
    /// Uses the serialport crate's `set_*` methods to update the underlying
    /// port without closing it — preserves the read thread, buffers, and FDs.
    pub fn reconfigure(&self, new_config: &SerialConfig) -> Result<(), String> {
        let data_bits = match new_config.data_bits {
            5 => DataBits::Five,
            6 => DataBits::Six,
            7 => DataBits::Seven,
            8 => DataBits::Eight,
            _ => return Err(format!("Invalid data bits: {}", new_config.data_bits)),
        };

        let stop_bits = match new_config.stop_bits {
            1 => StopBits::One,
            2 => StopBits::Two,
            _ => return Err(format!("Invalid stop bits: {}", new_config.stop_bits)),
        };

        let parity = match new_config.parity.to_lowercase().as_str() {
            "none" => Parity::None,
            "odd" => Parity::Odd,
            "even" => Parity::Even,
            _ => return Err(format!("Invalid parity: {}", new_config.parity)),
        };

        let flow_control = match new_config.flow_control.to_lowercase().as_str() {
            "none" => FlowControl::None,
            "hardware" | "rtscts" => FlowControl::Hardware,
            "software" | "xonxoff" => FlowControl::Software,
            _ => return Err(format!("Invalid flow control: {}", new_config.flow_control)),
        };

        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        port.set_baud_rate(new_config.baud_rate)
            .map_err(|e| format!("set_baud_rate: {}", e))?;
        port.set_data_bits(data_bits)
            .map_err(|e| format!("set_data_bits: {}", e))?;
        port.set_stop_bits(stop_bits)
            .map_err(|e| format!("set_stop_bits: {}", e))?;
        port.set_parity(parity)
            .map_err(|e| format!("set_parity: {}", e))?;
        port.set_flow_control(flow_control)
            .map_err(|e| format!("set_flow_control: {}", e))?;

        *self.config.lock().unwrap() = new_config.clone();
        Ok(())
    }

    /// Start the background read thread that calls `on_data` with received bytes
    pub fn start_reader<F>(&self, on_data: F)
    where
        F: Fn(&[u8]) + Send + 'static,
    {
        let port_clone = {
            let guard = self.port.lock().unwrap();
            guard.as_ref().and_then(|p| p.try_clone().ok())
        };

        let Some(mut reader_port) = port_clone else {
            log::error!("Cannot start reader: port not open");
            return;
        };

        let running = self.running.clone();
        let bytes_received = self.bytes_received.clone();

        let handle = std::thread::spawn(move || {
            // 64 KiB read buffer: at high baud rates a larger buffer means each
            // read() call drains more bytes per syscall, reducing the number of
            // reader-callback invocations (and per-chunk lock acquisitions on the
            // sessions map) that the data pipeline must process.
            let mut buf = [0u8; 65536];
            while running.load(Ordering::Relaxed) {
                match reader_port.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        bytes_received.fetch_add(n as u64, Ordering::Relaxed);
                        on_data(&buf[..n]);
                    }
                    Ok(_) => {} // zero bytes, continue
                    Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {
                        continue;
                    }
                    // The device went away (unplug / re-enumeration) or the read
                    // failed outright. Clear `running` before breaking: it is half
                    // of what `is_connected()` reports, so leaving it set would
                    // strand the session as "Connected" forever — the status
                    // poller would keep emitting `connected: true` and the UI
                    // would never show the drop (gh #179).
                    Err(ref e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                        log::info!("Serial port disconnected (broken pipe)");
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                    Err(e) => {
                        log::error!("Serial read error: {}", e);
                        running.store(false, Ordering::Relaxed);
                        break;
                    }
                }
            }
        });

        *self.read_thread.lock().unwrap() = Some(handle);
    }

    /// Write data to the serial port
    pub fn write(&self, data: &[u8]) -> Result<usize, String> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        let n = port
            .write(data)
            .map_err(|e| format!("Write error: {}", e))?;
        port.flush().map_err(|e| format!("Flush error: {}", e))?;
        self.bytes_sent.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }

    /// Clone the underlying serial port handle (for router forwarding).
    /// Returns None if port is not open or clone fails.
    pub fn try_clone_port(&self) -> Option<Box<dyn SerialPort>> {
        let guard = self.port.lock().unwrap();
        guard.as_ref().and_then(|p| p.try_clone().ok())
    }

    /// Close the serial port and stop the read thread
    pub fn close(&self) {
        self.running.store(false, Ordering::Relaxed);

        // Drop the port to unblock any pending reads
        {
            let mut guard = self.port.lock().unwrap();
            *guard = None;
        }

        // Wait for read thread to finish
        if let Some(handle) = self.read_thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }

    /// Set DTR signal
    pub fn set_dtr(&self, level: bool) -> Result<(), String> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        port.write_data_terminal_ready(level)
            .map_err(|e| format!("DTR error: {}", e))
    }

    /// Set RTS signal
    pub fn set_rts(&self, level: bool) -> Result<(), String> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        port.write_request_to_send(level)
            .map_err(|e| format!("RTS error: {}", e))
    }

    /// Read modem status signals
    pub fn modem_status(&self) -> Result<ModemStatus, String> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        Ok(ModemStatus {
            cts: port
                .read_clear_to_send()
                .map_err(|e| format!("CTS error: {}", e))?,
            dsr: port
                .read_data_set_ready()
                .map_err(|e| format!("DSR error: {}", e))?,
            dcd: port
                .read_carrier_detect()
                .map_err(|e| format!("DCD error: {}", e))?,
            ri: port
                .read_ring_indicator()
                .map_err(|e| format!("RI error: {}", e))?,
        })
    }

    /// Send a break signal
    pub fn send_break(&self) -> Result<(), String> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut().ok_or("Port not open")?;
        port.set_break()
            .map_err(|e| format!("Break error: {}", e))?;
        std::thread::sleep(Duration::from_millis(250));
        port.clear_break()
            .map_err(|e| format!("Clear break error: {}", e))?;
        Ok(())
    }

    /// Get current status
    pub fn status(&self) -> SessionStatus {
        let connected = self.port.lock().unwrap().is_some() && self.running.load(Ordering::Relaxed);
        SessionStatus {
            connected,
            port: self.port_path.clone(),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            bytes_received: self.bytes_received.load(Ordering::Relaxed),
        }
    }

    /// Check if the session is still connected
    pub fn is_connected(&self) -> bool {
        self.port.lock().unwrap().is_some() && self.running.load(Ordering::Relaxed)
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// List available serial ports on the system
pub fn available_ports() -> Result<Vec<PortInfo>, String> {
    // Test hook: BINATE_PORTS_ONLY suppresses the real hardware scan, so the
    // list is exactly BINATE_EXTRA_PORTS and nothing else. Unset in production.
    //
    // Without it a screen that *renders* the port list cannot have a visual
    // baseline: this repo's own CI box reports forty-odd ports — four FTDI
    // channels from the Modbus HIL bench plus every /dev/ttyS* stub Linux
    // enumerates whether or not a UART exists behind it — and a different
    // machine reports a different set. That is a property of the hardware, not
    // of the UI (gh #240).
    let scan_hardware = std::env::var("BINATE_PORTS_ONLY").is_err();

    let ports = if scan_hardware {
        serialport::available_ports().map_err(|e| format!("Port scan error: {}", e))?
    } else {
        Vec::new()
    };

    let mut result: Vec<PortInfo> = ports
        .into_iter()
        .map(|p| {
            let (description, manufacturer, vendor_id, product_id, serial_number, port_type) =
                match &p.port_type {
                    serialport::SerialPortType::UsbPort(usb) => (
                        usb.product.clone(),
                        usb.manufacturer.clone(),
                        Some(format!("{:04x}", usb.vid)),
                        Some(format!("{:04x}", usb.pid)),
                        usb.serial_number.clone(),
                        "usb".to_string(),
                    ),
                    serialport::SerialPortType::PciPort => {
                        (None, None, None, None, None, "pci".to_string())
                    }
                    serialport::SerialPortType::BluetoothPort => {
                        (None, None, None, None, None, "bluetooth".to_string())
                    }
                    serialport::SerialPortType::Unknown => {
                        (None, None, None, None, None, "unknown".to_string())
                    }
                };
            PortInfo {
                path: p.port_name,
                description,
                manufacturer,
                vendor_id,
                product_id,
                serial_number,
                port_type,
            }
        })
        .collect();

    // Test hook: BINATE_EXTRA_PORTS (comma-separated paths) lets E2E tests
    // expose a virtual serial port (e.g. a pty created by the harness) in the
    // port list so a session can be opened headlessly. Unset in production.
    if let Ok(extra) = std::env::var("BINATE_EXTRA_PORTS") {
        for path in extra.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            result.push(PortInfo {
                path: path.to_string(),
                description: Some("virtual test port".to_string()),
                manufacturer: None,
                vendor_id: None,
                product_id: None,
                serial_number: None,
                port_type: "virtual".to_string(),
            });
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BINATE_PORTS_ONLY` + `BINATE_EXTRA_PORTS` must produce exactly the
    /// extras, in order. This is what makes a screen that renders the port list
    /// baseline-able at all (gh #240) — see the comment on the hook.
    ///
    /// Both variables are process-global, so this test sets and clears them in
    /// one place rather than being split across cases that could interleave.
    #[test]
    fn ports_only_hook_returns_exactly_the_extras() {
        // SAFETY: single test touching these vars; restored before returning.
        unsafe {
            std::env::set_var("BINATE_PORTS_ONLY", "1");
            std::env::set_var("BINATE_EXTRA_PORTS", "/tmp/pty-a,/tmp/pty-b");
        }
        let ports = available_ports().unwrap();
        unsafe {
            std::env::remove_var("BINATE_PORTS_ONLY");
            std::env::remove_var("BINATE_EXTRA_PORTS");
        }

        let paths: Vec<_> = ports.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, vec!["/tmp/pty-a", "/tmp/pty-b"]);
        assert!(ports.iter().all(|p| p.port_type == "virtual"));
    }

    #[test]
    fn test_port_enumeration() {
        // available_ports() should succeed (even if the list is empty on CI)
        let result = available_ports();
        assert!(
            result.is_ok(),
            "available_ports() failed: {:?}",
            result.err()
        );
        // The returned list is a Vec — may be empty on machines without serial hardware
        let ports = result.unwrap();
        // List may be empty on CI, but the call should succeed
        let _ = ports.len();
    }

    #[test]
    fn test_open_nonexistent_port() {
        let config = SerialConfig::default();
        let result = SerialSession::open("/dev/ttyNONEXISTENT_99", &config);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains("Failed to open"), "Unexpected error: {}", err);
    }

    #[test]
    fn test_serial_config_defaults() {
        let config = SerialConfig::default();
        assert_eq!(config.baud_rate, 115200);
        assert_eq!(config.data_bits, 8);
        assert_eq!(config.stop_bits, 1);
        assert_eq!(config.parity, "none");
        assert_eq!(config.flow_control, "none");
    }

    #[test]
    fn test_invalid_data_bits() {
        let config = SerialConfig {
            data_bits: 3,
            ..Default::default()
        };
        let result = SerialSession::open("/dev/null", &config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid data bits"));
    }

    #[test]
    fn test_invalid_stop_bits() {
        let config = SerialConfig {
            stop_bits: 3,
            ..Default::default()
        };
        let result = SerialSession::open("/dev/null", &config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid stop bits"));
    }

    #[test]
    fn test_invalid_parity() {
        let config = SerialConfig {
            parity: "invalid".into(),
            ..Default::default()
        };
        let result = SerialSession::open("/dev/null", &config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid parity"));
    }

    #[test]
    fn test_invalid_flow_control() {
        let config = SerialConfig {
            flow_control: "invalid".into(),
            ..Default::default()
        };
        let result = SerialSession::open("/dev/null", &config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid flow control"));
    }

    #[test]
    fn test_port_info_serialization() {
        let info = PortInfo {
            path: "/dev/ttyUSB0".into(),
            description: Some("USB Serial".into()),
            manufacturer: Some("FTDI".into()),
            vendor_id: Some("0403".into()),
            product_id: Some("6001".into()),
            serial_number: Some("ABC123".into()),
            port_type: "usb".into(),
        };
        let json = serde_json::to_string(&info).unwrap();
        let deserialized: PortInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.path, "/dev/ttyUSB0");
        assert_eq!(deserialized.manufacturer.as_deref(), Some("FTDI"));
    }

    #[test]
    fn test_session_status_serialization() {
        let status = SessionStatus {
            connected: true,
            port: "/dev/ttyUSB0".into(),
            bytes_sent: 100,
            bytes_received: 200,
        };
        let json = serde_json::to_string(&status).unwrap();
        assert!(json.contains("\"connected\":true"));
        assert!(json.contains("\"bytes_sent\":100"));
    }

    #[test]
    fn test_modem_status_serialization() {
        let status = ModemStatus {
            cts: true,
            dsr: false,
            dcd: true,
            ri: false,
        };
        let json = serde_json::to_string(&status).unwrap();
        let deserialized: ModemStatus = serde_json::from_str(&json).unwrap();
        assert!(deserialized.cts);
        assert!(!deserialized.dsr);
        assert!(deserialized.dcd);
        assert!(!deserialized.ri);
    }

    // PTY-based loopback tests (Linux only — uses openpty)
    #[cfg(target_os = "linux")]
    mod pty_tests {
        use super::*;
        use std::os::fd::{AsRawFd, FromRawFd};

        /// Create a PTY pair and return (master_fd, slave_path)
        fn create_pty_pair() -> (std::fs::File, String) {
            use std::ffi::CStr;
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

                // Get slave name from the buffer
                let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
                    .to_str()
                    .unwrap()
                    .to_string();

                assert!(!slave_name.is_empty(), "slave PTY name is empty");

                // Close slave fd -- we'll reopen it via serialport
                libc::close(slave);

                let master_file = std::fs::File::from_raw_fd(master);
                (master_file, slave_name)
            }
        }

        #[test]
        fn test_loopback_write_read() {
            let (mut master, slave_path) = create_pty_pair();

            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();

            // Set up reader to collect received data
            let received = Arc::new(Mutex::new(Vec::new()));
            let received_clone = received.clone();
            session.start_reader(move |data| {
                received_clone.lock().unwrap().extend_from_slice(data);
            });

            // Write from master -> should arrive at session's reader via slave
            let test_data = b"Hello Serial!";
            master.write_all(test_data).unwrap();
            master.flush().unwrap();

            // Wait for data to arrive
            std::thread::sleep(Duration::from_millis(500));

            let rx = received.lock().unwrap();
            assert_eq!(&rx[..], test_data, "Loopback data mismatch");

            // Write from session -> should appear on master
            session.write(b"Response").unwrap();
            let mut buf = [0u8; 64];
            // Set master to non-blocking for read
            unsafe {
                let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            std::thread::sleep(Duration::from_millis(200));
            let n = master.read(&mut buf).unwrap_or(0);
            assert_eq!(&buf[..n], b"Response");

            session.close();
        }

        #[test]
        fn test_byte_counters() {
            let (mut master, slave_path) = create_pty_pair();

            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();

            let received = Arc::new(Mutex::new(Vec::new()));
            let received_clone = received.clone();
            session.start_reader(move |data| {
                received_clone.lock().unwrap().extend_from_slice(data);
            });

            // Send some data
            session.write(b"ABCDE").unwrap();
            let status = session.status();
            assert_eq!(status.bytes_sent, 5);

            // Read from master to clear, then send from master
            let mut buf = [0u8; 64];
            std::thread::sleep(Duration::from_millis(100));
            let _ = master.read(&mut buf);

            master.write_all(b"XYZ").unwrap();
            master.flush().unwrap();
            std::thread::sleep(Duration::from_millis(500));

            let status = session.status();
            assert_eq!(status.bytes_received, 3);
            assert!(status.connected);

            session.close();
        }

        #[test]
        fn test_disconnect_detection() {
            let (_master, slave_path) = create_pty_pair();

            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();
            assert!(session.is_connected());

            session.close();
            assert!(!session.is_connected());
        }

        /// An *unexpected* disconnect — the device going away rather than the
        /// user calling `close()` — must also clear the connected state. The
        /// reader thread used to just `break` out of its loop, leaving
        /// `running` set, so `is_connected()` stayed true forever and the UI
        /// showed "Connected" long after the adapter was unplugged (gh #179).
        #[test]
        fn test_unexpected_disconnect_clears_connected() {
            let (master, slave_path) = create_pty_pair();

            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();
            session.start_reader(|_| {});
            assert!(session.is_connected());

            // Closing the PTY master makes subsequent reads on the slave fail
            // (EIO), standing in for a USB adapter being pulled.
            drop(master);

            // The reader thread should notice and clear the flag promptly.
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while session.is_connected() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }

            assert!(
                !session.is_connected(),
                "is_connected() still true after the port went away"
            );
            assert!(
                !session.status().connected,
                "status().connected still true after the port went away"
            );
        }
    }
}
