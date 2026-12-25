//! Per-session container that bundles a connection backend (serial or PTY)
//! with all its associated subsystems (hex store, decoder engine, logger, scripting).

use crate::decoders::{
    json_plugin::JSONDecoderDefinition, protocol_dictionary::ProtocolDictionaryDefinition,
    DecoderEngine, Direction,
};
use crate::hex_store::HexStore;
use crate::logger::SessionLogger;
use crate::pty_session::{PtySession, PtyWriter};
use crate::reconnect::PortLink;
use crate::rx_coalescer::RxCoalescer;
use crate::script_server::{ReceiveBuffer, ScriptDeps, ScriptServer};
use crate::serial::{SerialSession, SerialWriter, WriteError};
use crate::shell_folder::ShownFolder;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};

/// A serial port shared between the session entry and its `ScriptServer`.
///
/// `Option` because auto-reconnect takes the dead session out and puts the
/// reopened one back in the same slot (gh #183), and `Arc<Mutex<…>>` because
/// the per-session socket server has to reach the *same* port the GUI is using
/// — building it its own empty handle is what made every socket command a
/// no-op against app-owned sessions (gh #222).
pub type SharedSerial = Arc<Mutex<Option<SerialSession>>>;

/// Writes to a session without borrowing it.
///
/// Taken from [`SessionEntry::writer`] under the sessions-map lock and used
/// after that lock is released. A serial write can wait seconds for flow
/// control (gh #330), and the RX path of every session takes the same lock for
/// each chunk it receives, so writing under the lock would stall them all.
pub enum SessionWriter {
    Serial(SerialWriter),
    Pty(PtyWriter),
}

impl SessionWriter {
    /// Write every byte of `data`, or fail saying how many went out.
    pub fn write_all(&self, data: &[u8]) -> Result<(), WriteError> {
        self.write_all_with(data, &mut |_| {})
    }

    /// Like [`write_all`](Self::write_all), and hands each piece to `taken` as soon as
    /// it is out.
    fn write_all_with(&self, data: &[u8], taken: &mut dyn FnMut(&[u8])) -> Result<(), WriteError> {
        match self {
            SessionWriter::Serial(w) => w.write_all_with(data, taken),
            SessionWriter::Pty(w) => {
                let mut written = 0;
                while written < data.len() {
                    let reason = match w.write(&data[written..]) {
                        Ok(0) => "PTY write error: the PTY took no bytes".to_string(),
                        Ok(n) => {
                            taken(&data[written..written + n]);
                            written += n;
                            continue;
                        }
                        Err(e) => e,
                    };
                    return Err(WriteError {
                        written,
                        message: format!("{reason} ({written} of {} bytes sent)", data.len()),
                    });
                }
                Ok(())
            }
        }
    }

    /// Write `data`, and put in the hex store and through the decoders exactly the
    /// bytes that go out: all of them, or on a failure part-way the ones the port did
    /// take, since those reached the device. The error says how many.
    ///
    /// Everything a session sends goes through here, except a file transfer: its
    /// bytes belong to the protocol, in both directions.
    pub fn write_and_record_tx(
        &self,
        hex_store: &Mutex<HexStore>,
        decoder_engine: &Mutex<DecoderEngine>,
        data: &[u8],
    ) -> Result<(), String> {
        self.write_all_with(data, &mut |sent| {
            if let Ok(mut hex) = hex_store.lock() {
                hex.append_tx(sent);
            }
            if let Ok(mut decoders) = decoder_engine.lock() {
                decoders.process(sent, Direction::Tx);
            }
        })
        .map_err(String::from)
    }
}

/// The connection backend — either a serial port or a PTY (shell/SSH).
pub enum SessionBackend {
    Serial(SharedSerial),
    Pty(PtySession),
}

impl std::fmt::Debug for SessionBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionBackend::Serial(s) => match s.lock() {
                Ok(guard) => write!(f, "Serial({:?})", guard.as_ref()),
                Err(_) => write!(f, "Serial(<poisoned>)"),
            },
            SessionBackend::Pty(p) => write!(f, "Pty({:?})", p),
        }
    }
}

/// A single session entry holding the connection and all per-session state.
pub struct SessionEntry {
    /// Unique session identifier (UUID).
    pub id: String,
    /// Session type: "serial", "shell", or "ssh".
    pub session_type: String,
    /// Display name (port path, "Local Shell", or "user@host").
    pub name: String,
    /// Baud rate (only meaningful for serial; 0 for PTY sessions).
    pub baud: u32,
    /// The connection backend.
    pub backend: SessionBackend,
    /// Per-session hex data store. Shared with the session's `ScriptServer`
    /// (gh #222) so `hex_dump` over the socket sees what the GUI sees.
    pub hex_store: Arc<Mutex<HexStore>>,
    /// Per-session protocol decoder engine. Shared with the `ScriptServer` for
    /// the same reason as `hex_store`.
    pub decoder_engine: Arc<Mutex<DecoderEngine>>,
    /// Per-session logger. Shared with the `ScriptServer` so `log_start` over
    /// the socket drives the session's real logger, not an orphan.
    pub logger: Arc<Mutex<SessionLogger>>,
    /// Per-session script server (optional, started after connect).
    pub script_server: Option<ScriptServer>,
    /// Shared deps owned jointly with the running ScriptServer. Tauri
    /// commands (script_run, script_continue) need access to the breakpoint
    /// gate and run_id slot so they can release breakpoints and tag events.
    pub script_deps: Option<Arc<ScriptDeps>>,
    /// Per-session receive buffer for scripting pattern matching.
    pub receive_buffer: Option<Arc<ReceiveBuffer>>,
    /// Coalesces RX terminal text into batched `serial-rx` events (~60 FPS) so
    /// high-baud traffic doesn't emit one frontend event per read chunk. Owns a
    /// flush timer thread; stopped (with a final drain) on shutdown.
    pub rx_coalescer: Option<RxCoalescer>,
    /// Set while an XMODEM/YMODEM/ZMODEM file transfer is running on this
    /// session. When set, the background reader diverts all RX bytes into
    /// `transfer_rx_buffer` (so the protocol engine owns the byte stream) and
    /// suppresses the normal terminal/hex/decoder feed, and the port refuses what anyone
    /// else sends.
    pub transfer_active: Arc<AtomicBool>,
    /// RX bytes captured for the in-flight transfer's protocol engine to drain.
    pub transfer_rx_buffer: Arc<Mutex<VecDeque<u8>>>,
    /// Reopen this port automatically when it drops (gh #183). Off by default,
    /// matching the legacy SwiftUI app — reconnecting a port the user
    /// deliberately unplugged is worse than making them ask for it.
    ///
    /// Also the cancel signal: clearing it stops an in-flight retry loop, which
    /// is how a manual disconnect avoids racing the reconnector.
    pub auto_reconnect: Arc<AtomicBool>,
    /// Current retry number while reconnecting, 0 when not reconnecting.
    /// Surfaced in `session-status` so the UI can show "Reconnecting… (#n)".
    pub reconnect_attempt: Arc<AtomicU32>,
    /// Which device this port is, and when it was last lost and returned
    /// (gh #302, #360).
    pub port_link: Arc<PortLink>,
    /// The folder a shell or SSH session is in (gh #445).
    pub folder: ShownFolder,
}

// Keep backward-compatible `port` accessor for code that references it
impl SessionEntry {
    /// The port/name string (backward compat alias for `name`).
    pub fn port(&self) -> &str {
        &self.name
    }
}

impl SessionEntry {
    /// Create a new session entry with a serial backend.
    pub fn new(id: String, port: String, baud: u32, serial: SerialSession) -> Self {
        let transfer_active = serial.in_transfer.clone();
        Self {
            id,
            session_type: "serial".to_string(),
            name: port,
            baud,
            backend: SessionBackend::Serial(Arc::new(Mutex::new(Some(serial)))),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: None,
            script_deps: None,
            receive_buffer: None,
            rx_coalescer: None,
            transfer_active,
            transfer_rx_buffer: Arc::default(),
            auto_reconnect: Arc::new(AtomicBool::new(false)),
            reconnect_attempt: Arc::new(AtomicU32::new(0)),
            port_link: Arc::new(PortLink::default()),
            folder: ShownFolder::default(),
        }
    }

    /// Create a new session entry with a PTY backend.
    pub fn new_pty(id: String, session_type: String, name: String, pty: PtySession) -> Self {
        Self {
            id,
            session_type,
            name,
            baud: 0,
            backend: SessionBackend::Pty(pty),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            script_server: None,
            script_deps: None,
            receive_buffer: None,
            rx_coalescer: None,
            transfer_active: Arc::new(AtomicBool::new(false)),
            transfer_rx_buffer: Arc::default(),
            auto_reconnect: Arc::new(AtomicBool::new(false)),
            reconnect_attempt: Arc::new(AtomicU32::new(0)),
            port_link: Arc::new(PortLink::default()),
            folder: ShownFolder::default(),
        }
    }

    /// Register user-defined JSON plugin decoders on this session's engine.
    /// Added disabled; users enable them from the decoders UI.
    pub fn apply_json_plugins(&mut self, defs: &[JSONDecoderDefinition]) {
        self.decoder_engine.lock().unwrap().add_json_plugins(defs);
    }

    /// Register user-defined Protocol Dictionary decoders on this session's engine.
    pub fn apply_protocol_dictionaries(&mut self, defs: &[ProtocolDictionaryDefinition]) {
        self.decoder_engine
            .lock()
            .unwrap()
            .add_protocol_dictionaries(defs);
    }

    /// The shared serial handle, for callers that need to hand the *same* port
    /// to something else (the `ScriptServer`, the reconnect loop). `None` for
    /// PTY-backed sessions.
    pub fn serial_handle(&self) -> Option<SharedSerial> {
        match &self.backend {
            SessionBackend::Serial(serial) => Some(serial.clone()),
            SessionBackend::Pty(_) => None,
        }
    }

    /// Run `f` against the live serial port.
    ///
    /// `None` when this is a PTY session or the port is currently out of its
    /// slot (mid-reconnect) — callers turn that into whatever "no serial
    /// connection" means for them.
    pub fn with_serial<T>(&self, f: impl FnOnce(&SerialSession) -> T) -> Option<T> {
        match &self.backend {
            SessionBackend::Serial(serial) => serial.lock().unwrap().as_ref().map(f),
            SessionBackend::Pty(_) => None,
        }
    }

    /// Write every byte of `data` to the session. `Ok` carries `data.len()`;
    /// a short write is an error. This holds `&self`, and so whatever lock
    /// guards the entry, for the whole write; to write without holding it,
    /// take a [`writer`](Self::writer) instead.
    pub fn write(&self, data: &[u8]) -> Result<usize, String> {
        self.writer()?
            .write_all(data)
            .map(|()| data.len())
            .map_err(String::from)
    }

    /// A handle for writing after the lock that guards this entry is
    /// released. See [`SessionWriter`].
    pub fn writer(&self) -> Result<SessionWriter, String> {
        match &self.backend {
            SessionBackend::Serial(_) => self
                .with_serial(|s| SessionWriter::Serial(s.writer()))
                .ok_or_else(|| "No serial connection".to_string()),
            SessionBackend::Pty(pty) => Ok(SessionWriter::Pty(pty.writer())),
        }
    }

    /// Check if the session is connected/running.
    pub fn is_connected(&self) -> bool {
        match &self.backend {
            SessionBackend::Serial(_) => self.with_serial(|s| s.is_connected()).unwrap_or(false),
            SessionBackend::Pty(pty) => pty.is_running(),
        }
    }

    /// Look which folder a local shell is in now. Returns whether it changed.
    pub fn look_at_folder(&mut self) -> bool {
        let look = match &self.backend {
            SessionBackend::Pty(pty) if self.session_type == "shell" => pty.look_at_shell(),
            _ => None,
        };
        look.is_some_and(|look| self.folder.looked(look))
    }

    /// The session's terminal received a folder (OSC 7). Returns whether that
    /// changed the one to show. Only shells and SSH sessions are in a folder; a
    /// device that sends one is ignored.
    pub fn told_folder(&mut self, host: &str, path: &str) -> bool {
        match (&self.backend, self.session_type.as_str()) {
            (SessionBackend::Pty(pty), "shell") => {
                self.folder.told_in_shell(pty.look_at_shell(), host, path)
            }
            (SessionBackend::Pty(_), "ssh") => self.folder.told_over_ssh(host, path),
            _ => false,
        }
    }

    /// Get bytes sent counter.
    pub fn bytes_sent(&self) -> u64 {
        match &self.backend {
            SessionBackend::Serial(_) => self.with_serial(|s| s.status().bytes_sent).unwrap_or(0),
            SessionBackend::Pty(pty) => pty.bytes_sent(),
        }
    }

    /// Get bytes received counter.
    pub fn bytes_received(&self) -> u64 {
        match &self.backend {
            SessionBackend::Serial(_) => {
                self.with_serial(|s| s.status().bytes_received).unwrap_or(0)
            }
            SessionBackend::Pty(pty) => pty.bytes_received(),
        }
    }

    /// Shut down all subsystems and close the connection.
    pub fn shutdown(&mut self) {
        // Stop script server first
        if let Some(ref mut server) = self.script_server {
            server.stop();
        }
        self.script_server = None;
        self.receive_buffer = None;

        // Stop the RX coalescer flush thread (performs a final drain flush).
        if let Some(coalescer) = self.rx_coalescer.take() {
            coalescer.stop();
        }

        // Stop logger
        self.logger.lock().unwrap().stop();

        // Close connection backend
        match &self.backend {
            SessionBackend::Serial(_) => {
                self.with_serial(|s| s.close());
            }
            SessionBackend::Pty(pty) => pty.close(),
        }
    }
}

impl Drop for SessionEntry {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_create_session_entry() {
        // Verify all components are properly initialized
        let hex = HexStore::new();
        let decoder = DecoderEngine::with_defaults();
        let logger = SessionLogger::new();

        // Verify defaults
        assert_eq!(hex.entry_count(), 0);
        assert_eq!(decoder.list().len(), 5); // 5 built-in decoders
        assert!(!logger.is_active());
    }

    /// A device can send any bytes, also OSC 7 (gh #445).
    #[test]
    fn only_a_shell_and_an_ssh_session_are_in_a_folder() {
        let config = crate::serial::SerialConfig::default();
        let serial = SerialSession::disconnected_for_test("/dev/null-folder-test", &config);
        let mut entry = SessionEntry::new("s".into(), "port".into(), 115200, serial);
        assert!(!entry.told_folder("", "/tmp"));
        assert!(!entry.look_at_folder());
        assert_eq!(entry.folder.get(), None);

        let shell = PtySession::open_shell().unwrap();
        let mut entry = SessionEntry::new_pty("s".into(), "ssh".into(), "me@far".into(), shell);
        assert!(!entry.look_at_folder(), "the process here is ssh itself");
        assert!(entry.told_folder("far", "/srv"));
        assert!(!entry.told_folder("far", "/srv"), "nothing changed");
        assert_eq!(entry.folder.get().unwrap().path, "/srv");
    }

    #[test]
    fn test_multiple_sessions_in_hashmap() {
        let mut sessions: HashMap<String, (String, u32)> = HashMap::new();

        let id1 = "session-1".to_string();
        let id2 = "session-2".to_string();

        sessions.insert(id1.clone(), ("/dev/ttyUSB0".to_string(), 9600));
        sessions.insert(id2.clone(), ("/dev/ttyUSB1".to_string(), 115200));

        assert_eq!(sessions.len(), 2);
        assert!(sessions.contains_key(&id1));
        assert!(sessions.contains_key(&id2));

        let (port, baud) = &sessions[&id1];
        assert_eq!(port, "/dev/ttyUSB0");
        assert_eq!(*baud, 9600);
    }

    #[test]
    fn test_close_session_removes_from_map() {
        let mut sessions: HashMap<String, (String, u32)> = HashMap::new();

        let id1 = "session-1".to_string();
        let id2 = "session-2".to_string();

        sessions.insert(id1.clone(), ("/dev/ttyUSB0".to_string(), 9600));
        sessions.insert(id2.clone(), ("/dev/ttyUSB1".to_string(), 115200));

        // Remove one
        sessions.remove(&id1);

        assert_eq!(sessions.len(), 1);
        assert!(!sessions.contains_key(&id1));
        assert!(sessions.contains_key(&id2));
    }

    #[test]
    fn test_active_session_switch() {
        let mut sessions: HashMap<String, (String, u32)> = HashMap::new();

        let id1 = "session-1".to_string();
        let id2 = "session-2".to_string();

        sessions.insert(id1.clone(), ("/dev/ttyUSB0".to_string(), 9600));
        let mut active_id = Some(id1.clone());
        assert_eq!(active_id.as_deref(), Some("session-1"));

        sessions.insert(id2.clone(), ("/dev/ttyUSB1".to_string(), 115200));

        // Switch active
        active_id = Some(id2.clone());
        assert_eq!(active_id.as_deref(), Some("session-2"));

        // Verify the active session data
        let (port, _) = &sessions[active_id.as_ref().unwrap()];
        assert_eq!(port, "/dev/ttyUSB1");
    }

    #[test]
    fn test_session_entry_components_independent() {
        // Verify that each session's hex store and decoder engine are independent
        let mut hex1 = HexStore::new();
        let mut hex2 = HexStore::new();

        hex1.append_rx(&[
            0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E,
            0x4F, 0x50,
        ]);
        hex2.append_tx(&[0x01, 0x02]);

        assert_eq!(hex1.rx_bytes(), 16);
        assert_eq!(hex1.tx_bytes(), 0);
        assert_eq!(hex2.rx_bytes(), 0);
        assert_eq!(hex2.tx_bytes(), 2);
    }

    #[test]
    fn test_pty_session_entry() {
        let pty = PtySession::open_shell().expect("Failed to open shell");
        let entry = SessionEntry::new_pty(
            "test-pty".to_string(),
            "shell".to_string(),
            "Local Shell".to_string(),
            pty,
        );

        assert_eq!(entry.id, "test-pty");
        assert_eq!(entry.session_type, "shell");
        assert_eq!(entry.name, "Local Shell");
        assert_eq!(entry.baud, 0);
        assert!(entry.is_connected());
        assert_eq!(entry.hex_store.lock().unwrap().entry_count(), 0);
        assert!(!entry.logger.lock().unwrap().is_active());
    }

    #[test]
    fn test_pty_session_write() {
        let pty = PtySession::open_shell().expect("Failed to open shell");
        let entry = SessionEntry::new_pty(
            "test-write".to_string(),
            "shell".to_string(),
            "Local Shell".to_string(),
            pty,
        );

        // Writing via the SessionEntry should delegate to PtySession
        let result = entry.write(b"echo test\n");
        assert!(result.is_ok());
        assert!(result.unwrap() > 0);
    }

    /// Bytes sent to a shell go through the hex store and the decoders too.
    #[test]
    fn test_pty_session_sends_are_recorded_and_decoded() {
        let pty = PtySession::open_shell().expect("Failed to open shell");
        let entry = SessionEntry::new_pty(
            "test-decode".to_string(),
            "shell".to_string(),
            "Local Shell".to_string(),
            pty,
        );
        entry.decoder_engine.lock().unwrap().enable("at-commands");

        entry
            .writer()
            .unwrap()
            .write_and_record_tx(&entry.hex_store, &entry.decoder_engine, b"AT\n")
            .unwrap();

        assert_eq!(entry.hex_store.lock().unwrap().tx_bytes(), 3);
        let messages = entry.decoder_engine.lock().unwrap().messages(None, None);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].direction, Direction::Tx);
    }

    #[test]
    fn test_pty_session_shutdown() {
        let pty = PtySession::open_shell().expect("Failed to open shell");
        let mut entry = SessionEntry::new_pty(
            "test-shutdown-pty".to_string(),
            "shell".to_string(),
            "Local Shell".to_string(),
            pty,
        );

        assert!(entry.is_connected());
        entry.shutdown();
        assert!(!entry.is_connected());
    }

    // PTY-based tests for real session lifecycle (Linux only)
    #[cfg(target_os = "linux")]
    mod pty_tests {
        use super::*;
        use crate::serial::SerialConfig;
        use std::os::fd::FromRawFd;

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

                let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
                    .to_str()
                    .unwrap()
                    .to_string();

                libc::close(slave);

                let master_file = std::fs::File::from_raw_fd(master);
                (master_file, slave_name)
            }
        }

        #[test]
        fn test_session_entry_with_real_serial() {
            let (_master, slave_path) = create_pty_pair();
            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();

            let entry =
                SessionEntry::new("test-id".to_string(), slave_path.clone(), 115200, session);

            assert_eq!(entry.id, "test-id");
            assert_eq!(entry.name, slave_path);
            assert_eq!(entry.session_type, "serial");
            assert_eq!(entry.baud, 115200);
            assert!(entry.is_connected());
            assert_eq!(entry.hex_store.lock().unwrap().entry_count(), 0);
            assert!(!entry.logger.lock().unwrap().is_active());
            assert!(entry.script_server.is_none());
            assert!(entry.receive_buffer.is_none());
        }

        #[test]
        fn test_session_entry_shutdown() {
            let (_master, slave_path) = create_pty_pair();
            let config = SerialConfig::default();
            let session = SerialSession::open(&slave_path, &config).unwrap();

            let mut entry =
                SessionEntry::new("test-shutdown".to_string(), slave_path, 115200, session);

            assert!(entry.is_connected());
            entry.shutdown();
            assert!(!entry.is_connected());
        }

        #[test]
        fn test_multiple_real_sessions() {
            let (_master1, slave1) = create_pty_pair();
            let (_master2, slave2) = create_pty_pair();
            let config = SerialConfig::default();

            let session1 = SerialSession::open(&slave1, &config).unwrap();
            let session2 = SerialSession::open(&slave2, &config).unwrap();

            let mut sessions: HashMap<String, SessionEntry> = HashMap::new();

            sessions.insert(
                "s1".to_string(),
                SessionEntry::new("s1".to_string(), slave1, 9600, session1),
            );
            sessions.insert(
                "s2".to_string(),
                SessionEntry::new("s2".to_string(), slave2, 115200, session2),
            );

            assert_eq!(sessions.len(), 2);
            assert!(sessions["s1"].is_connected());
            assert!(sessions["s2"].is_connected());

            // Close one
            if let Some(mut entry) = sessions.remove("s1") {
                entry.shutdown();
                assert!(!entry.is_connected());
            }

            assert_eq!(sessions.len(), 1);
            assert!(sessions["s2"].is_connected());
        }
    }
}
