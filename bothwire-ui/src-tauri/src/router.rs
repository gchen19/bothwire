use crate::decoders::{DecoderEngine, Direction, NumberedMessage};
use crate::hex_store::{HexDumpResponse, HexEntryJson, HexStore};
use crate::serial::{SerialConfig, SerialSession};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Router configuration — two serial ports to bridge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterConfig {
    pub port_a: String,
    pub port_b: String,
    pub config_a: SerialConfig,
    pub config_b: SerialConfig,
    pub auto_start: bool,
}

/// State of the router engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "state", content = "message")]
pub enum RouterState {
    Idle,
    Running,
    Paused,
    Stopped,
    Error(String),
}

/// A single traffic log entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrafficEntry {
    /// Direction label: "A→B" or "B→A"
    pub direction: String,
    /// Raw bytes forwarded
    pub data: Vec<u8>,
    /// Timestamp as seconds since UNIX epoch (with sub-second precision)
    pub timestamp: f64,
    /// Monotonic index for cursor-based retrieval
    pub index: u64,
}

impl TrafficEntry {
    /// Format data as hex string (e.g. "41 42 43")
    pub fn hex_string(&self) -> String {
        self.data
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Format data as ASCII with non-printable bytes as '.'
    pub fn ascii_string(&self) -> String {
        self.data
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect()
    }
}

/// Traffic store — ring buffer of TrafficEntry with byte counters.
pub struct TrafficStore {
    entries: Vec<TrafficEntry>,
    max_entries: usize,
    next_index: u64,
    bytes_a_to_b: u64,
    bytes_b_to_a: u64,
    paused: bool,
}

impl TrafficStore {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries,
            next_index: 0,
            bytes_a_to_b: 0,
            bytes_b_to_a: 0,
            paused: false,
        }
    }

    /// Append a traffic entry. Coalesces if same direction as last entry
    /// and within a short time window. Respects pause state.
    pub fn append(&mut self, direction: &str, data: &[u8]) {
        if self.paused || data.is_empty() {
            return;
        }

        // Update byte counters
        match direction {
            "A\u{2192}B" => self.bytes_a_to_b += data.len() as u64,
            "B\u{2192}A" => self.bytes_b_to_a += data.len() as u64,
            _ => {}
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();

        let idx = self.next_index;
        self.next_index += 1;

        let entry = TrafficEntry {
            direction: direction.to_string(),
            data: data.to_vec(),
            timestamp: now,
            index: idx,
        };

        self.entries.push(entry);

        // Ring buffer eviction
        if self.entries.len() > self.max_entries {
            let excess = self.entries.len() - self.max_entries;
            self.entries.drain(..excess);
        }
    }

    /// Get all entries (or entries since a given index).
    pub fn entries_since(&self, since_index: u64) -> Vec<TrafficEntry> {
        self.entries
            .iter()
            .filter(|e| e.index >= since_index)
            .cloned()
            .collect()
    }

    /// Get all entries.
    pub fn all_entries(&self) -> &[TrafficEntry] {
        &self.entries
    }

    /// Total byte counters.
    pub fn bytes_a_to_b(&self) -> u64 {
        self.bytes_a_to_b
    }

    pub fn bytes_b_to_a(&self) -> u64 {
        self.bytes_b_to_a
    }

    /// Clear all entries and reset counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes_a_to_b = 0;
        self.bytes_b_to_a = 0;
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// The index the next appended entry will receive — a cursor for
    /// incremental polling (`entries_since(next_index)` returns only
    /// entries appended after this call).
    pub fn next_index(&self) -> u64 {
        self.next_index
    }
}

/// Router status response sent to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterStatus {
    pub state: RouterState,
    pub bytes_a_to_b: u64,
    pub bytes_b_to_a: u64,
    pub port_a: String,
    pub port_b: String,
    pub entry_count: usize,
    /// Per-port serial config (available after start)
    pub config_a: Option<SerialConfig>,
    pub config_b: Option<SerialConfig>,
    /// Per-port modem signals (available while ports are open)
    pub modem_a: Option<crate::serial::ModemStatus>,
    pub modem_b: Option<crate::serial::ModemStatus>,
    /// Per-port TX/RX byte counters
    pub bytes_sent_a: u64,
    pub bytes_received_a: u64,
    pub bytes_sent_b: u64,
    pub bytes_received_b: u64,
    /// Per-port connection state
    pub connected_a: bool,
    pub connected_b: bool,
}

/// The router engine — bidirectional serial-to-serial bridge.
pub struct RouterEngine {
    state: Arc<Mutex<RouterState>>,
    port_a: Arc<Mutex<Option<SerialSession>>>,
    port_b: Arc<Mutex<Option<SerialSession>>>,
    traffic: Arc<Mutex<TrafficStore>>,
    /// Atomic flag for emergency stop — checked in forwarding callbacks.
    emergency_flag: Arc<AtomicBool>,
    /// Atomic flag to pause forwarding without closing ports.
    paused: Arc<AtomicBool>,
    /// Port names for status reporting.
    port_a_name: Arc<Mutex<String>>,
    port_b_name: Arc<Mutex<String>>,
    /// Forwarding byte counters (atomic for lock-free access from read threads).
    bytes_a_to_b: Arc<AtomicU64>,
    bytes_b_to_a: Arc<AtomicU64>,
    /// Stored config for status reporting.
    config_a: Arc<Mutex<Option<SerialConfig>>>,
    config_b: Arc<Mutex<Option<SerialConfig>>>,
    /// Hex store for router traffic (A-received → RX, B-received → TX)
    hex_store: Arc<Mutex<HexStore>>,
    /// Decoder engine for router traffic
    decoder_engine: Arc<Mutex<DecoderEngine>>,
}

impl Default for RouterEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RouterEngine {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(RouterState::Idle)),
            port_a: Arc::new(Mutex::new(None)),
            port_b: Arc::new(Mutex::new(None)),
            traffic: Arc::new(Mutex::new(TrafficStore::new(50_000))),
            emergency_flag: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            port_a_name: Arc::new(Mutex::new(String::new())),
            port_b_name: Arc::new(Mutex::new(String::new())),
            bytes_a_to_b: Arc::new(AtomicU64::new(0)),
            bytes_b_to_a: Arc::new(AtomicU64::new(0)),
            config_a: Arc::new(Mutex::new(None)),
            config_b: Arc::new(Mutex::new(None)),
            hex_store: Arc::new(Mutex::new(HexStore::new())),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
        }
    }

    /// Start the router: open both ports and begin forwarding.
    pub fn start(&self, config: RouterConfig) -> Result<(), String> {
        {
            let state = self.state.lock().unwrap();
            if *state == RouterState::Running {
                return Err("Router is already running".to_string());
            }
        }

        // Prevent starting with same port on both sides
        if config.port_a == config.port_b {
            return Err("Port A and Port B must be different".to_string());
        }

        // Open port A
        let session_a = SerialSession::open(&config.port_a, &config.config_a)
            .map_err(|e| format!("Port A ({}): {}", config.port_a, e))?;

        // Open port B
        let session_b = SerialSession::open(&config.port_b, &config.config_b).map_err(|e| {
            // Close port A if port B fails
            session_a.close();
            format!("Port B ({}): {}", config.port_b, e)
        })?;

        // Store port names and config for status reporting
        *self.port_a_name.lock().unwrap() = config.port_a.clone();
        *self.port_b_name.lock().unwrap() = config.port_b.clone();
        *self.config_a.lock().unwrap() = Some(config.config_a.clone());
        *self.config_b.lock().unwrap() = Some(config.config_b.clone());

        // Reset counters
        self.bytes_a_to_b.store(0, Ordering::Relaxed);
        self.bytes_b_to_a.store(0, Ordering::Relaxed);
        self.emergency_flag.store(false, Ordering::Relaxed);
        self.paused.store(false, Ordering::Relaxed);

        // Clear traffic store
        self.traffic.lock().unwrap().clear();

        // The ports may be other ones, or swapped.
        self.decoder_engine.lock().unwrap().reset_all();

        // Set up forwarding: A -> B
        let port_b_for_a = { session_b.try_clone_port() };
        let traffic_a = self.traffic.clone();
        let emergency_a = self.emergency_flag.clone();
        let paused_a = self.paused.clone();
        let bytes_ab = self.bytes_a_to_b.clone();
        let state_a = self.state.clone();
        let hex_a = self.hex_store.clone();
        let dec_a = self.decoder_engine.clone();

        if let Some(writer_b) = port_b_for_a {
            let writer_b = std::sync::Mutex::new(writer_b);
            session_a.start_reader(move |data| {
                if emergency_a.load(Ordering::Relaxed) {
                    return;
                }
                if paused_a.load(Ordering::Relaxed) {
                    return;
                }
                // Feed hex store and decoder (A-received = RX)
                if let Ok(mut h) = hex_a.lock() {
                    h.append_rx(data);
                }
                if let Ok(mut d) = dec_a.lock() {
                    d.process(data, Direction::Rx);
                }
                // Forward A -> B
                use std::io::Write;
                let mut wb = writer_b.lock().unwrap();
                match wb.write_all(data) {
                    Ok(_) => {
                        let _ = wb.flush();
                        bytes_ab.fetch_add(data.len() as u64, Ordering::Relaxed);
                        // Log traffic
                        if let Ok(mut store) = traffic_a.lock() {
                            store.append("A\u{2192}B", data);
                        }
                    }
                    Err(e) => {
                        log::error!("Router A->B write error: {}", e);
                        if let Ok(mut s) = state_a.lock() {
                            *s = RouterState::Error(format!("A->B write error: {}", e));
                        }
                    }
                }
            });
        } else {
            session_a.close();
            session_b.close();
            return Err("Failed to clone Port B for forwarding".to_string());
        }

        // Set up forwarding: B -> A
        let port_a_for_b = { session_a.try_clone_port() };
        let traffic_b = self.traffic.clone();
        let emergency_b = self.emergency_flag.clone();
        let paused_b = self.paused.clone();
        let bytes_ba = self.bytes_b_to_a.clone();
        let state_b = self.state.clone();
        let hex_b = self.hex_store.clone();
        let dec_b = self.decoder_engine.clone();

        if let Some(writer_a) = port_a_for_b {
            let writer_a = std::sync::Mutex::new(writer_a);
            session_b.start_reader(move |data| {
                if emergency_b.load(Ordering::Relaxed) {
                    return;
                }
                if paused_b.load(Ordering::Relaxed) {
                    return;
                }
                // Feed hex store and decoder (B-received = TX)
                if let Ok(mut h) = hex_b.lock() {
                    h.append_tx(data);
                }
                if let Ok(mut d) = dec_b.lock() {
                    d.process(data, Direction::Tx);
                }
                // Forward B -> A
                use std::io::Write;
                let mut wa = writer_a.lock().unwrap();
                match wa.write_all(data) {
                    Ok(_) => {
                        let _ = wa.flush();
                        bytes_ba.fetch_add(data.len() as u64, Ordering::Relaxed);
                        if let Ok(mut store) = traffic_b.lock() {
                            store.append("B\u{2192}A", data);
                        }
                    }
                    Err(e) => {
                        log::error!("Router B->A write error: {}", e);
                        if let Ok(mut s) = state_b.lock() {
                            *s = RouterState::Error(format!("B->A write error: {}", e));
                        }
                    }
                }
            });
        } else {
            session_a.close();
            session_b.close();
            return Err("Failed to clone Port A for forwarding".to_string());
        }

        // Store sessions
        *self.port_a.lock().unwrap() = Some(session_a);
        *self.port_b.lock().unwrap() = Some(session_b);
        *self.state.lock().unwrap() = RouterState::Running;

        log::info!("Router started: {} <-> {}", config.port_a, config.port_b);

        Ok(())
    }

    /// Stop the router and close both ports.
    pub fn stop(&self) {
        self.emergency_flag.store(true, Ordering::Relaxed);

        if let Some(a) = self.port_a.lock().unwrap().take() {
            a.close();
        }
        if let Some(b) = self.port_b.lock().unwrap().take() {
            b.close();
        }

        *self.state.lock().unwrap() = RouterState::Stopped;
        log::info!("Router stopped");
    }

    /// Pause forwarding without closing ports.
    pub fn pause(&self) -> Result<(), String> {
        self.require_open()?;
        self.paused.store(true, Ordering::Relaxed);
        *self.state.lock().unwrap() = RouterState::Paused;
        Ok(())
    }

    /// Resume forwarding.
    pub fn resume(&self) -> Result<(), String> {
        self.require_open()?;
        self.paused.store(false, Ordering::Relaxed);
        *self.state.lock().unwrap() = RouterState::Running;
        Ok(())
    }

    /// Without this, `resume` would call a router without ports running, and `start`
    /// would then refuse to open them.
    fn require_open(&self) -> Result<(), String> {
        match *self.port_a.lock().unwrap() {
            Some(_) => Ok(()),
            None => Err("No router is running".to_string()),
        }
    }

    /// Emergency stop — immediately halt forwarding.
    pub fn emergency_stop(&self) {
        self.emergency_flag.store(true, Ordering::Relaxed);
        self.stop();
    }

    /// Get traffic entries since a given index.
    pub fn traffic_since(&self, since: u64) -> Vec<TrafficEntry> {
        self.traffic.lock().unwrap().entries_since(since)
    }

    /// Get all traffic entries.
    pub fn traffic(&self) -> Vec<TrafficEntry> {
        self.traffic.lock().unwrap().all_entries().to_vec()
    }

    /// The traffic store's next entry index — cursor for incremental polling.
    pub fn traffic_next_index(&self) -> u64 {
        self.traffic.lock().unwrap().next_index()
    }

    /// Clear traffic log and hex/decoder stores.
    pub fn clear_traffic(&self) {
        self.traffic.lock().unwrap().clear();
        self.hex_store.lock().unwrap().clear();
        self.decoder_engine.lock().unwrap().clear();
    }

    /// Get hex dump from router traffic.
    pub fn hex_dump(&self, since_index: Option<usize>) -> HexDumpResponse {
        let mut store = self.hex_store.lock().unwrap();
        store.flush_pending();
        let idx = since_index.unwrap_or(0);
        let entries: Vec<HexEntryJson> =
            store.entries_since(idx).iter().map(|e| e.into()).collect();
        HexDumpResponse {
            entries,
            total_entries: store.entry_count(),
            rx_bytes: store.rx_bytes(),
            tx_bytes: store.tx_bytes(),
        }
    }

    /// Get decoded messages from router traffic, from number `since` on.
    pub fn decoder_messages(
        &self,
        since: Option<u64>,
        limit: Option<usize>,
    ) -> Vec<NumberedMessage> {
        let engine = self.decoder_engine.lock().unwrap();
        engine.messages_from(since.unwrap_or(0), limit.unwrap_or(usize::MAX))
    }

    /// Clear the decoded messages; the traffic log and the hex store stay.
    pub fn decoder_clear(&self) {
        self.decoder_engine.lock().unwrap().clear();
    }

    /// List available decoders.
    pub fn decoder_list(&self) -> Vec<crate::decoders::DecoderInfo> {
        let engine = self.decoder_engine.lock().unwrap();
        engine.list()
    }

    /// Enable a decoder by ID.
    pub fn decoder_enable(&self, id: &str) -> bool {
        let mut engine = self.decoder_engine.lock().unwrap();
        engine.enable(id)
    }

    /// Disable a decoder by ID.
    pub fn decoder_disable(&self, id: &str) -> bool {
        let mut engine = self.decoder_engine.lock().unwrap();
        engine.disable(id)
    }

    /// Get current router status.
    pub fn status(&self) -> RouterStatus {
        let state = self.state.lock().unwrap().clone();
        let store = self.traffic.lock().unwrap();

        // Read per-port modem status and session info
        let port_a_guard = self.port_a.lock().unwrap();
        let port_b_guard = self.port_b.lock().unwrap();

        let modem_a = port_a_guard.as_ref().and_then(|s| s.modem_status().ok());
        let modem_b = port_b_guard.as_ref().and_then(|s| s.modem_status().ok());

        let (bytes_sent_a, bytes_received_a, connected_a) = match port_a_guard.as_ref() {
            Some(s) => {
                let st = s.status();
                (st.bytes_sent, st.bytes_received, st.connected)
            }
            None => (0, 0, false),
        };
        let (bytes_sent_b, bytes_received_b, connected_b) = match port_b_guard.as_ref() {
            Some(s) => {
                let st = s.status();
                (st.bytes_sent, st.bytes_received, st.connected)
            }
            None => (0, 0, false),
        };

        RouterStatus {
            state,
            bytes_a_to_b: self.bytes_a_to_b.load(Ordering::Relaxed),
            bytes_b_to_a: self.bytes_b_to_a.load(Ordering::Relaxed),
            port_a: self.port_a_name.lock().unwrap().clone(),
            port_b: self.port_b_name.lock().unwrap().clone(),
            entry_count: store.entry_count(),
            config_a: self.config_a.lock().unwrap().clone(),
            config_b: self.config_b.lock().unwrap().clone(),
            modem_a,
            modem_b,
            bytes_sent_a,
            bytes_received_a,
            bytes_sent_b,
            bytes_received_b,
            connected_a,
            connected_b,
        }
    }
}

impl Drop for RouterEngine {
    fn drop(&mut self) {
        self.emergency_flag.store(true, Ordering::Relaxed);
        if let Some(a) = self.port_a.lock().unwrap().take() {
            a.close();
        }
        if let Some(b) = self.port_b.lock().unwrap().take() {
            b.close();
        }
    }
}

// ── Tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── TrafficStore unit tests ──

    #[test]
    fn test_traffic_store_append() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"Hello");
        store.append("B\u{2192}A", b"World");

        assert_eq!(store.entry_count(), 2);
        assert_eq!(store.all_entries()[0].direction, "A\u{2192}B");
        assert_eq!(store.all_entries()[0].data, b"Hello");
        assert_eq!(store.all_entries()[1].direction, "B\u{2192}A");
        assert_eq!(store.all_entries()[1].data, b"World");
    }

    #[test]
    fn test_traffic_store_ring_buffer() {
        let mut store = TrafficStore::new(5);
        for i in 0..10 {
            store.append("A\u{2192}B", &[i as u8]);
        }
        // Only last 5 should remain
        assert_eq!(store.entry_count(), 5);
        // First remaining entry should have data [5]
        assert_eq!(store.all_entries()[0].data, vec![5]);
        assert_eq!(store.all_entries()[4].data, vec![9]);
    }

    #[test]
    fn test_traffic_store_clear() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"test");
        store.append("B\u{2192}A", b"data");

        assert_eq!(store.bytes_a_to_b(), 4);
        assert_eq!(store.bytes_b_to_a(), 4);

        store.clear();

        assert_eq!(store.entry_count(), 0);
        assert_eq!(store.bytes_a_to_b(), 0);
        assert_eq!(store.bytes_b_to_a(), 0);
    }

    #[test]
    fn test_traffic_entry_formatting() {
        let entry = TrafficEntry {
            direction: "A\u{2192}B".to_string(),
            data: vec![0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x00, 0xFF],
            timestamp: 1234567890.123,
            index: 0,
        };

        assert_eq!(entry.hex_string(), "48 65 6C 6C 6F 00 FF");
        assert_eq!(entry.ascii_string(), "Hello..");
    }

    #[test]
    fn test_byte_counters() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"12345"); // 5 bytes
        store.append("B\u{2192}A", b"ab"); // 2 bytes
        store.append("A\u{2192}B", b"xyz"); // 3 bytes
        store.append("B\u{2192}A", b"qrst"); // 4 bytes

        assert_eq!(store.bytes_a_to_b(), 8);
        assert_eq!(store.bytes_b_to_a(), 6);
    }

    #[test]
    fn test_traffic_store_pause() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"before");
        assert_eq!(store.entry_count(), 1);

        store.pause();
        store.append("A\u{2192}B", b"during_pause");
        assert_eq!(store.entry_count(), 1); // No new entry while paused

        store.resume();
        store.append("A\u{2192}B", b"after");
        assert_eq!(store.entry_count(), 2);
    }

    #[test]
    fn test_traffic_store_empty_data_ignored() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"");
        assert_eq!(store.entry_count(), 0);
    }

    #[test]
    fn test_entries_since() {
        let mut store = TrafficStore::new(100);
        store.append("A\u{2192}B", b"first");
        store.append("B\u{2192}A", b"second");
        store.append("A\u{2192}B", b"third");

        let since_1 = store.entries_since(1);
        assert_eq!(since_1.len(), 2);
        assert_eq!(since_1[0].data, b"second");
        assert_eq!(since_1[1].data, b"third");
    }

    #[test]
    fn test_router_state_serialization() {
        let state = RouterState::Running;
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("Running"));

        let error = RouterState::Error("test error".to_string());
        let json = serde_json::to_string(&error).unwrap();
        assert!(json.contains("Error"));
        assert!(json.contains("test error"));
    }

    #[test]
    fn test_router_config_serialization() {
        let config = RouterConfig {
            port_a: "/dev/ttyUSB0".to_string(),
            port_b: "/dev/ttyUSB1".to_string(),
            config_a: SerialConfig::default(),
            config_b: SerialConfig::default(),
            auto_start: true,
        };
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: RouterConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.port_a, "/dev/ttyUSB0");
        assert_eq!(deserialized.port_b, "/dev/ttyUSB1");
        assert!(deserialized.auto_start);
    }

    #[test]
    fn test_router_engine_initial_state() {
        let engine = RouterEngine::new();
        let status = engine.status();
        assert_eq!(status.state, RouterState::Idle);
        assert_eq!(status.bytes_a_to_b, 0);
        assert_eq!(status.bytes_b_to_a, 0);
        assert_eq!(status.entry_count, 0);
    }

    /// The decoder pane's Clear. The bytes belong to the traffic log, which has its own.
    #[test]
    fn test_decoder_clear_leaves_the_traffic() {
        let engine = RouterEngine::new();
        engine.decoder_enable("at-commands");
        let traffic = |data: &[u8]| {
            engine.traffic.lock().unwrap().append("A\u{2192}B", data);
            engine.hex_store.lock().unwrap().append_rx(data);
            let mut decoders = engine.decoder_engine.lock().unwrap();
            decoders.process(data, Direction::Rx);
        };
        traffic(b"OK\r\n");
        engine.decoder_clear();
        assert!(engine.decoder_messages(None, None).is_empty());
        assert_eq!(engine.traffic().len(), 1);
        assert_eq!(engine.hex_dump(None).rx_bytes, 4);

        traffic(b"OK\r\n");
        assert_eq!(engine.decoder_messages(None, None)[0].index, 1);
    }

    #[test]
    fn test_router_same_port_error() {
        let engine = RouterEngine::new();
        let config = RouterConfig {
            port_a: "/dev/ttyUSB0".to_string(),
            port_b: "/dev/ttyUSB0".to_string(),
            config_a: SerialConfig::default(),
            config_b: SerialConfig::default(),
            auto_start: false,
        };
        let result = engine.start(config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("must be different"));
    }

    // ── PTY-based loopback test (Linux only) ──

    #[cfg(target_os = "linux")]
    mod pty_tests {
        use super::*;
        use std::ffi::CStr;
        use std::io::{Read, Write};
        use std::os::fd::FromRawFd;

        /// Create a PTY pair and return (master_fd, slave_path)
        fn create_pty_pair() -> (std::fs::File, String) {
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
        fn test_pty_loopback_forwarding() {
            // Create two PTY pairs:
            // master_a <-> slave_a (Port A) <--router--> slave_b (Port B) <-> master_b
            let (mut master_a, slave_a) = create_pty_pair();
            let (mut master_b, slave_b) = create_pty_pair();

            let engine = RouterEngine::new();
            let config = RouterConfig {
                port_a: slave_a.clone(),
                port_b: slave_b.clone(),
                config_a: SerialConfig::default(),
                config_b: SerialConfig::default(),
                auto_start: false,
            };

            engine.start(config).expect("Router start failed");

            // Verify running state
            assert_eq!(engine.status().state, RouterState::Running);

            // Write to master_a -> should be forwarded to Port B -> master_b receives it
            master_a.write_all(b"Hello from A").unwrap();
            master_a.flush().unwrap();

            // Wait for forwarding
            std::thread::sleep(std::time::Duration::from_millis(500));

            // Read from master_b
            unsafe {
                let flags = libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&master_b), libc::F_GETFL);
                libc::fcntl(
                    std::os::fd::AsRawFd::as_raw_fd(&master_b),
                    libc::F_SETFL,
                    flags | libc::O_NONBLOCK,
                );
            }
            let mut buf = [0u8; 256];
            let n = master_b.read(&mut buf).unwrap_or(0);
            assert!(n > 0, "No data received on master_b");
            assert_eq!(&buf[..n], b"Hello from A");

            // Write to master_b -> should be forwarded to Port A -> master_a receives it
            master_b.write_all(b"Reply from B").unwrap();
            master_b.flush().unwrap();

            std::thread::sleep(std::time::Duration::from_millis(500));

            unsafe {
                let flags = libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&master_a), libc::F_GETFL);
                libc::fcntl(
                    std::os::fd::AsRawFd::as_raw_fd(&master_a),
                    libc::F_SETFL,
                    flags | libc::O_NONBLOCK,
                );
            }
            let n = master_a.read(&mut buf).unwrap_or(0);
            assert!(n > 0, "No data received on master_a");
            assert_eq!(&buf[..n], b"Reply from B");

            // Verify byte counters
            let status = engine.status();
            assert_eq!(status.bytes_a_to_b, 12); // "Hello from A" = 12 bytes
            assert_eq!(status.bytes_b_to_a, 12); // "Reply from B" = 12 bytes

            // Verify traffic log
            let traffic = engine.traffic();
            assert_eq!(traffic.len(), 2);
            assert_eq!(traffic[0].direction, "A\u{2192}B");
            assert_eq!(traffic[1].direction, "B\u{2192}A");

            // Stop
            engine.stop();
            assert_eq!(engine.status().state, RouterState::Stopped);
        }

        /// The device that asks was on port A, and is on port B after a restart. Who
        /// asked before the restart no longer counts.
        #[test]
        fn test_pty_start_resets_the_decoders() {
            let (mut asks, port_asks) = create_pty_pair();
            let (mut answers, port_answers) = create_pty_pair();
            let config = |a: &str, b: &str| RouterConfig {
                port_a: a.to_string(),
                port_b: b.to_string(),
                config_a: SerialConfig::default(),
                config_b: SerialConfig::default(),
                auto_start: false,
            };
            let engine = RouterEngine::new();
            engine.decoder_enable("modbus-ascii");
            // Send one line, wait until it is decoded, and return what it is.
            let say = |device: &mut std::fs::File, line: &[u8]| {
                let before = engine.decoder_messages(None, None).len();
                device.write_all(line).unwrap();
                let started = std::time::Instant::now();
                while started.elapsed() < std::time::Duration::from_secs(5) {
                    if let Some(m) = engine.decoder_messages(None, None).get(before) {
                        return m.message.summary.clone();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                panic!("not decoded");
            };
            let read = b":0103006B00038E\r\n";
            let write = b":010600010003F5\r\n";

            engine.start(config(&port_asks, &port_answers)).unwrap();
            assert!(say(&mut asks, read).ends_with("Request"));
            engine.stop();

            engine.start(config(&port_answers, &port_asks)).unwrap();
            assert!(say(&mut asks, read).ends_with("Request"));
            assert!(say(&mut asks, write).ends_with("Request"));
            assert!(say(&mut answers, write).ends_with("Response"));
            engine.stop();
        }

        #[test]
        fn test_pty_pause_resume() {
            let (mut master_a, slave_a) = create_pty_pair();
            let (mut master_b, slave_b) = create_pty_pair();

            let engine = RouterEngine::new();
            let config = RouterConfig {
                port_a: slave_a,
                port_b: slave_b,
                config_a: SerialConfig::default(),
                config_b: SerialConfig::default(),
                auto_start: false,
            };

            engine.start(config).unwrap();

            // Pause
            engine.pause().unwrap();
            assert_eq!(engine.status().state, RouterState::Paused);

            // Write while paused — data should NOT be forwarded
            master_a.write_all(b"paused data").unwrap();
            master_a.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));

            unsafe {
                let flags = libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&master_b), libc::F_GETFL);
                libc::fcntl(
                    std::os::fd::AsRawFd::as_raw_fd(&master_b),
                    libc::F_SETFL,
                    flags | libc::O_NONBLOCK,
                );
            }
            let mut buf = [0u8; 256];
            let n = master_b.read(&mut buf).unwrap_or(0);
            assert_eq!(n, 0, "Data should not be forwarded while paused");

            // Resume
            engine.resume().unwrap();
            assert_eq!(engine.status().state, RouterState::Running);

            // Write after resume — should forward
            master_a.write_all(b"resumed").unwrap();
            master_a.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));

            let n = master_b.read(&mut buf).unwrap_or(0);
            // Note: both "paused data" and "resumed" may arrive since port A's reader
            // thread was still consuming from the PTY. The pause only prevents the
            // write to port B. After resume, pending + new data flows through.
            // We just check that *some* data arrived after resume.
            assert!(n > 0, "Data should be forwarded after resume");

            engine.stop();
        }

        #[test]
        fn test_pty_emergency_stop() {
            let (_master_a, slave_a) = create_pty_pair();
            let (_master_b, slave_b) = create_pty_pair();

            let engine = RouterEngine::new();
            let config = RouterConfig {
                port_a: slave_a,
                port_b: slave_b,
                config_a: SerialConfig::default(),
                config_b: SerialConfig::default(),
                auto_start: false,
            };

            engine.start(config).unwrap();
            assert_eq!(engine.status().state, RouterState::Running);

            engine.emergency_stop();
            assert_eq!(engine.status().state, RouterState::Stopped);
        }
    }
}
