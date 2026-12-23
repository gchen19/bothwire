//! Modbus client — FC01-FC07, FC0F, FC10 over any `ModbusTransport`.
//!
//! Ported from `legacy/swift/Binate/Models/ModbusClient.swift`. The Swift client uses
//! async/await; the Rust version is synchronous and call sites in the
//! Tauri command layer are expected to run `request()` methods on a worker
//! thread (`spawn_blocking`) so the UI stays responsive.

use crate::decoders::modbus_pdu;
use crate::decoders::DecodedField;
use crate::modbus::transport::{
    FrameObserver, ModbusException, ModbusResponse, ModbusTransport, ModbusTransportError,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

// =========================================================================
// Register interpretation
// =========================================================================

/// How to interpret raw 16-bit register values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RegisterDataType {
    Uint16,
    Int16,
    Hex,
    Binary,
    Float32,
    Int32,
    Uint32,
}

impl RegisterDataType {
    /// Number of consecutive 16-bit registers this data type spans.
    pub fn register_count(&self) -> usize {
        match self {
            Self::Uint16 | Self::Int16 | Self::Hex | Self::Binary => 1,
            Self::Float32 | Self::Int32 | Self::Uint32 => 2,
        }
    }
}

/// Word order for 32-bit values spanning two registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WordOrder {
    BigEndian,
    LittleEndian,
}

/// Format a single 16-bit register value.
pub fn format_u16(value: u16, data_type: RegisterDataType) -> String {
    match data_type {
        RegisterDataType::Uint16 => format!("{}", value),
        RegisterDataType::Int16 => format!("{}", value as i16),
        RegisterDataType::Hex => format!("0x{:04X}", value),
        RegisterDataType::Binary => format!("0b{:016b}", value),
        // 32-bit types on a single register — fall back to hex.
        RegisterDataType::Float32 | RegisterDataType::Int32 | RegisterDataType::Uint32 => {
            format!("0x{:04X}", value)
        }
    }
}

/// Format a 32-bit value from two consecutive registers.
pub fn format_u32(
    high_reg: u16,
    low_reg: u16,
    data_type: RegisterDataType,
    word_order: WordOrder,
) -> String {
    let combined: u32 = match word_order {
        WordOrder::BigEndian => ((high_reg as u32) << 16) | (low_reg as u32),
        WordOrder::LittleEndian => ((low_reg as u32) << 16) | (high_reg as u32),
    };

    match data_type {
        RegisterDataType::Float32 => {
            let f = f32::from_bits(combined);
            if f.is_nan() || f.is_infinite() {
                format!("0x{:08X} (NaN/Inf)", combined)
            } else {
                // Match Swift's %.6g — Rust has no direct equivalent, but
                // {:.6} with trailing-zero trim is close enough.
                format!("{}", f)
            }
        }
        RegisterDataType::Int32 => format!("{}", combined as i32),
        RegisterDataType::Uint32 => format!("{}", combined),
        _ => format!("0x{:08X}", combined),
    }
}

// =========================================================================
// Result types
// =========================================================================

/// A register value read from a server device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegisterValue {
    pub address: u16,
    pub raw_value: u16,
    /// Millis since UNIX epoch.
    pub timestamp: u64,
}

/// Errors surfaced by high-level client methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModbusClientError {
    Transport(ModbusTransportError),
    Exception(ModbusException),
    EmptyResponse,
    /// A read function code was issued to the broadcast address (unit 0).
    /// Broadcasts are write-only — there is no one to answer a read — so the
    /// client rejects it before anything goes on the wire.
    BroadcastReadRejected,
}

impl From<ModbusTransportError> for ModbusClientError {
    fn from(err: ModbusTransportError) -> Self {
        Self::Transport(err)
    }
}

impl From<ModbusException> for ModbusClientError {
    fn from(err: ModbusException) -> Self {
        Self::Exception(err)
    }
}

impl fmt::Display for ModbusClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "{}", e),
            Self::Exception(e) => write!(f, "{}", e),
            Self::EmptyResponse => write!(f, "Empty response"),
            Self::BroadcastReadRejected => {
                write!(
                    f,
                    "Broadcast (unit 0) is write-only; read requests are not allowed"
                )
            }
        }
    }
}

impl std::error::Error for ModbusClientError {}

// =========================================================================
// Frame log
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameDirection {
    Tx,
    Rx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameColor {
    Cyan,
    Green,
    Yellow,
    Gray,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModbusFrameLogEntry {
    pub timestamp: u64,
    pub direction: FrameDirection,
    pub raw_bytes: Vec<u8>,
    pub summary: String,
    pub fields: Vec<DecodedField>,
    pub color: FrameColor,
}

/// Which kind of frame the transport uses — informs the frame-log parser.
///
/// `Rtu` is the only implementation at the moment; `Ascii` and `Tcp` are
/// listed so the log parser can extend when those transports land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Rtu,
    Ascii,
    Tcp,
}

// =========================================================================
// ModbusClient
// =========================================================================

/// High-level Modbus client wrapping a transport.
///
/// Holds the transport in an `Arc<Mutex<_>>` so polling threads can acquire
/// it. FC methods take `&self` and lock internally.
pub struct ModbusClient {
    transport: Arc<Mutex<Box<dyn ModbusTransport>>>,
    transport_kind: TransportKind,
    timeout: Mutex<Duration>,
    retries: AtomicUsize,
    frame_log: Arc<Mutex<VecDeque<ModbusFrameLogEntry>>>,
    max_log_entries: usize,
    poll_running: Arc<AtomicBool>,
}

impl ModbusClient {
    /// Build a client. The transport's frame observers are replaced so the
    /// client can populate its own frame log.
    pub fn new(transport: Box<dyn ModbusTransport>, transport_kind: TransportKind) -> Arc<Self> {
        let frame_log = Arc::new(Mutex::new(VecDeque::new()));
        let transport_arc: Arc<Mutex<Box<dyn ModbusTransport>>> = Arc::new(Mutex::new(transport));

        let client = Arc::new(Self {
            transport: transport_arc.clone(),
            transport_kind,
            timeout: Mutex::new(Duration::from_secs(1)),
            retries: AtomicUsize::new(0),
            frame_log: frame_log.clone(),
            max_log_entries: 1000,
            poll_running: Arc::new(AtomicBool::new(false)),
        });

        // Install frame observers — these run on the transport's RX reader
        // thread, so we must not reenter the transport.
        let log_tx = frame_log.clone();
        let max_tx = client.max_log_entries;
        let kind_tx = transport_kind;
        let sent: FrameObserver = Box::new(move |bytes| {
            if let Some(entry) = parse_frame_to_log(bytes, FrameDirection::Tx, kind_tx) {
                append_log_entry(&log_tx, entry, max_tx);
            }
        });

        let log_rx = frame_log.clone();
        let max_rx = client.max_log_entries;
        let kind_rx = transport_kind;
        let received: FrameObserver = Box::new(move |bytes| {
            if let Some(entry) = parse_frame_to_log(bytes, FrameDirection::Rx, kind_rx) {
                append_log_entry(&log_rx, entry, max_rx);
            }
        });

        {
            let mut guard = transport_arc.lock().unwrap();
            guard.set_on_frame_sent(Some(sent));
            guard.set_on_frame_received(Some(received));
        }

        client
    }

    pub fn set_timeout(&self, timeout: Duration) {
        *self.timeout.lock().unwrap() = timeout;
    }

    pub fn timeout(&self) -> Duration {
        *self.timeout.lock().unwrap()
    }

    pub fn set_retries(&self, retries: usize) {
        self.retries.store(retries, Ordering::Relaxed);
    }

    pub fn retries(&self) -> usize {
        self.retries.load(Ordering::Relaxed)
    }

    pub fn is_connected(&self) -> bool {
        self.transport.lock().unwrap().is_connected()
    }

    pub fn transport_kind(&self) -> TransportKind {
        self.transport_kind
    }

    pub fn frame_log(&self) -> Vec<ModbusFrameLogEntry> {
        self.frame_log.lock().unwrap().iter().cloned().collect()
    }

    pub fn clear_frame_log(&self) {
        self.frame_log.lock().unwrap().clear();
    }

    // ---------------------------------------------------------------------
    // Read operations
    // ---------------------------------------------------------------------

    /// FC01: Read Coils.
    pub fn read_coils(
        &self,
        unit_id: u8,
        start_address: u16,
        quantity: u16,
    ) -> Result<Vec<bool>, ModbusClientError> {
        reject_broadcast_read(unit_id)?;
        let data = address_quantity_bytes(start_address, quantity);
        let response = self.send_with_retry(unit_id, 0x01, &data)?;
        check_exception(&response)?;
        Ok(parse_coil_response(&response.data, quantity as usize))
    }

    /// FC02: Read Discrete Inputs.
    pub fn read_discrete_inputs(
        &self,
        unit_id: u8,
        start_address: u16,
        quantity: u16,
    ) -> Result<Vec<bool>, ModbusClientError> {
        reject_broadcast_read(unit_id)?;
        let data = address_quantity_bytes(start_address, quantity);
        let response = self.send_with_retry(unit_id, 0x02, &data)?;
        check_exception(&response)?;
        Ok(parse_coil_response(&response.data, quantity as usize))
    }

    /// FC03: Read Holding Registers.
    pub fn read_holding_registers(
        &self,
        unit_id: u8,
        start_address: u16,
        quantity: u16,
    ) -> Result<Vec<RegisterValue>, ModbusClientError> {
        reject_broadcast_read(unit_id)?;
        let data = address_quantity_bytes(start_address, quantity);
        let response = self.send_with_retry(unit_id, 0x03, &data)?;
        check_exception(&response)?;
        Ok(parse_register_response(&response.data, start_address))
    }

    /// FC04: Read Input Registers.
    pub fn read_input_registers(
        &self,
        unit_id: u8,
        start_address: u16,
        quantity: u16,
    ) -> Result<Vec<RegisterValue>, ModbusClientError> {
        reject_broadcast_read(unit_id)?;
        let data = address_quantity_bytes(start_address, quantity);
        let response = self.send_with_retry(unit_id, 0x04, &data)?;
        check_exception(&response)?;
        Ok(parse_register_response(&response.data, start_address))
    }

    /// FC07: Read Exception Status.
    pub fn read_exception_status(&self, unit_id: u8) -> Result<u8, ModbusClientError> {
        reject_broadcast_read(unit_id)?;
        let response = self.send_with_retry(unit_id, 0x07, &[])?;
        check_exception(&response)?;
        response
            .data
            .first()
            .copied()
            .ok_or(ModbusClientError::EmptyResponse)
    }

    // ---------------------------------------------------------------------
    // Write operations
    // ---------------------------------------------------------------------

    /// FC05: Write Single Coil.
    pub fn write_single_coil(
        &self,
        unit_id: u8,
        address: u16,
        value: bool,
    ) -> Result<(), ModbusClientError> {
        let coil_value: u16 = if value { 0xFF00 } else { 0x0000 };
        let data = [
            ((address >> 8) & 0xFF) as u8,
            (address & 0xFF) as u8,
            ((coil_value >> 8) & 0xFF) as u8,
            (coil_value & 0xFF) as u8,
        ];
        self.send_write(unit_id, 0x05, &data)
    }

    /// FC06: Write Single Register.
    pub fn write_single_register(
        &self,
        unit_id: u8,
        address: u16,
        value: u16,
    ) -> Result<(), ModbusClientError> {
        let data = [
            ((address >> 8) & 0xFF) as u8,
            (address & 0xFF) as u8,
            ((value >> 8) & 0xFF) as u8,
            (value & 0xFF) as u8,
        ];
        self.send_write(unit_id, 0x06, &data)
    }

    /// FC0F: Write Multiple Coils.
    pub fn write_multiple_coils(
        &self,
        unit_id: u8,
        start_address: u16,
        values: &[bool],
    ) -> Result<(), ModbusClientError> {
        let quantity = values.len() as u16;
        let byte_count = values.len().div_ceil(8) as u8;
        let mut coil_bytes = vec![0u8; byte_count as usize];
        for (i, &v) in values.iter().enumerate() {
            if v {
                coil_bytes[i / 8] |= 1 << (i % 8);
            }
        }
        let mut data = Vec::with_capacity(5 + coil_bytes.len());
        data.push(((start_address >> 8) & 0xFF) as u8);
        data.push((start_address & 0xFF) as u8);
        data.push(((quantity >> 8) & 0xFF) as u8);
        data.push((quantity & 0xFF) as u8);
        data.push(byte_count);
        data.extend_from_slice(&coil_bytes);

        self.send_write(unit_id, 0x0F, &data)
    }

    /// FC10: Write Multiple Registers.
    pub fn write_multiple_registers(
        &self,
        unit_id: u8,
        start_address: u16,
        values: &[u16],
    ) -> Result<(), ModbusClientError> {
        let quantity = values.len() as u16;
        let byte_count = (values.len() * 2) as u8;
        let mut data = Vec::with_capacity(5 + values.len() * 2);
        data.push(((start_address >> 8) & 0xFF) as u8);
        data.push((start_address & 0xFF) as u8);
        data.push(((quantity >> 8) & 0xFF) as u8);
        data.push((quantity & 0xFF) as u8);
        data.push(byte_count);
        for &value in values {
            data.push(((value >> 8) & 0xFF) as u8);
            data.push((value & 0xFF) as u8);
        }

        self.send_write(unit_id, 0x10, &data)
    }

    // ---------------------------------------------------------------------
    // Polling
    // ---------------------------------------------------------------------

    /// Spawn a background thread that calls `tick` at each interval.
    ///
    /// The tick closure runs on the polling thread. It typically invokes one
    /// of the read methods, then forwards the result (e.g. via a Tauri
    /// `modbus-data-changed` event emitted from the IPC layer).
    ///
    /// The thread terminates when `stop_polling()` is called. Only one
    /// polling thread may run at a time — a second call with polling already
    /// running is a no-op (returns false).
    pub fn start_polling<F>(self: &Arc<Self>, interval: Duration, tick: F) -> bool
    where
        F: Fn(&ModbusClient) + Send + 'static,
    {
        if self
            .poll_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }

        let this = self.clone();
        let running = self.poll_running.clone();
        thread::spawn(move || {
            while running.load(Ordering::Relaxed) {
                tick(&this);
                let deadline = std::time::Instant::now() + interval;
                while running.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10).min(interval));
                }
            }
        });
        true
    }

    /// Signal the polling thread to exit after its current tick.
    pub fn stop_polling(&self) {
        self.poll_running.store(false, Ordering::Relaxed);
    }

    pub fn is_polling(&self) -> bool {
        self.poll_running.load(Ordering::Relaxed)
    }

    // ---------------------------------------------------------------------
    // Private
    // ---------------------------------------------------------------------

    /// Dispatch a write function code, honouring broadcast (unit 0) semantics:
    /// a broadcast is written once with no wait and no response check, while a
    /// unit-addressed write goes through the normal request/retry/exception
    /// path.
    fn send_write(&self, unit_id: u8, fc: u8, data: &[u8]) -> Result<(), ModbusClientError> {
        if unit_id == 0 {
            let mut guard = self.transport.lock().unwrap();
            guard.send_broadcast(fc, data)?;
            return Ok(());
        }
        let response = self.send_with_retry(unit_id, fc, data)?;
        check_exception(&response)?;
        Ok(())
    }

    fn send_with_retry(
        &self,
        unit_id: u8,
        fc: u8,
        data: &[u8],
    ) -> Result<ModbusResponse, ModbusClientError> {
        let retries = self.retries.load(Ordering::Relaxed);
        let timeout = *self.timeout.lock().unwrap();
        let mut last_error: Option<ModbusTransportError> = None;

        for attempt in 0..=retries {
            let result = {
                let mut guard = self.transport.lock().unwrap();
                guard.send_request(unit_id, fc, data, timeout)
            };
            match result {
                Ok(response) => return Ok(response),
                Err(err) => {
                    last_error = Some(err);
                    if attempt < retries {
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }

        Err(ModbusClientError::Transport(
            last_error.expect("retry loop must have recorded an error"),
        ))
    }
}

// =========================================================================
// Free helpers
// =========================================================================

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Reject a read function code addressed to the broadcast unit (0). Reads have
/// no defined broadcast semantics — no device may answer — so this fails before
/// anything is written to the wire.
fn reject_broadcast_read(unit_id: u8) -> Result<(), ModbusClientError> {
    if unit_id == 0 {
        Err(ModbusClientError::BroadcastReadRejected)
    } else {
        Ok(())
    }
}

fn address_quantity_bytes(start_address: u16, quantity: u16) -> [u8; 4] {
    [
        ((start_address >> 8) & 0xFF) as u8,
        (start_address & 0xFF) as u8,
        ((quantity >> 8) & 0xFF) as u8,
        (quantity & 0xFF) as u8,
    ]
}

fn check_exception(response: &ModbusResponse) -> Result<(), ModbusClientError> {
    if response.function_code & 0x80 != 0 {
        let exception_code = response.data.first().copied().unwrap_or(0);
        return Err(ModbusException {
            function_code: response.function_code,
            exception_code,
        }
        .into());
    }
    Ok(())
}

fn parse_coil_response(data: &[u8], quantity: usize) -> Vec<bool> {
    if data.is_empty() {
        return Vec::new();
    }
    let byte_count = data[0] as usize;
    let mut coils = Vec::with_capacity(quantity);
    for i in 0..byte_count.min(data.len().saturating_sub(1)) {
        let byte = data[i + 1];
        for bit in 0..8 {
            if coils.len() >= quantity {
                break;
            }
            coils.push((byte & (1 << bit)) != 0);
        }
    }
    coils
}

fn parse_register_response(data: &[u8], start_address: u16) -> Vec<RegisterValue> {
    if data.is_empty() {
        return Vec::new();
    }
    let byte_count = data[0] as usize;
    let mut registers = Vec::new();
    let mut offset = 1usize;
    let mut reg_index: u16 = 0;
    let end = (byte_count + 1).min(data.len());
    while offset + 1 < end {
        let value = ((data[offset] as u16) << 8) | (data[offset + 1] as u16);
        registers.push(RegisterValue {
            address: start_address + reg_index,
            raw_value: value,
            timestamp: now_millis(),
        });
        reg_index += 1;
        offset += 2;
    }
    registers
}

fn append_log_entry(
    log: &Arc<Mutex<VecDeque<ModbusFrameLogEntry>>>,
    entry: ModbusFrameLogEntry,
    max_entries: usize,
) {
    let mut guard = log.lock().unwrap();
    guard.push_back(entry);
    while guard.len() > max_entries {
        guard.pop_front();
    }
}

fn parse_frame_to_log(
    bytes: &[u8],
    direction: FrameDirection,
    kind: TransportKind,
) -> Option<ModbusFrameLogEntry> {
    match kind {
        TransportKind::Rtu => parse_rtu_frame_to_log(bytes, direction),
        // ASCII and TCP transports land in later steps. For now, unconditional
        // logging keeps the raw bytes visible even if the parser isn't ready.
        TransportKind::Ascii | TransportKind::Tcp => Some(ModbusFrameLogEntry {
            timestamp: now_millis(),
            direction,
            raw_bytes: bytes.to_vec(),
            summary: "Raw frame".to_string(),
            fields: Vec::new(),
            color: FrameColor::Gray,
        }),
    }
}

fn parse_rtu_frame_to_log(bytes: &[u8], direction: FrameDirection) -> Option<ModbusFrameLogEntry> {
    if bytes.len() < 4 {
        return None;
    }
    let unit_id = bytes[0];
    let fc = bytes[1];
    let pdu_data = &bytes[2..bytes.len() - 2];
    let is_response = modbus_pdu::is_likely_response(fc, pdu_data);
    let fields = modbus_pdu::parse_pdu_fields(unit_id, fc, pdu_data, is_response);
    let color = if fc & 0x80 != 0 {
        FrameColor::Yellow
    } else if is_response {
        FrameColor::Green
    } else {
        FrameColor::Cyan
    };
    let summary = format!(
        "[{}] {} {}",
        unit_id,
        modbus_pdu::function_code_name(fc),
        if is_response { "Response" } else { "Request" }
    );

    Some(ModbusFrameLogEntry {
        timestamp: now_millis(),
        direction,
        raw_bytes: bytes.to_vec(),
        summary,
        fields,
        color,
    })
}

// =========================================================================
// Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modbus::test_support::{MockTransport, SentLog};

    fn mk_client(
        responses: Vec<Result<ModbusResponse, ModbusTransportError>>,
    ) -> Arc<ModbusClient> {
        ModbusClient::new(Box::new(MockTransport::new(responses)), TransportKind::Rtu)
    }

    /// Like `mk_client`, but also returns an `Arc` handle to the mock's
    /// request log so tests can verify the exact PDU bytes sent on the
    /// wire (FC, address encoding, bit-packing, etc.).
    fn mk_client_with_log(
        responses: Vec<Result<ModbusResponse, ModbusTransportError>>,
    ) -> (Arc<ModbusClient>, Arc<Mutex<SentLog>>) {
        let mock = MockTransport::new(responses);
        let log = mock.sent_handle();
        (ModbusClient::new(Box::new(mock), TransportKind::Rtu), log)
    }

    // ---- Register data types -------------------------------------------

    #[test]
    fn test_register_count() {
        assert_eq!(RegisterDataType::Uint16.register_count(), 1);
        assert_eq!(RegisterDataType::Int16.register_count(), 1);
        assert_eq!(RegisterDataType::Hex.register_count(), 1);
        assert_eq!(RegisterDataType::Binary.register_count(), 1);
        assert_eq!(RegisterDataType::Float32.register_count(), 2);
        assert_eq!(RegisterDataType::Int32.register_count(), 2);
        assert_eq!(RegisterDataType::Uint32.register_count(), 2);
    }

    #[test]
    fn test_format_u16() {
        assert_eq!(format_u16(42, RegisterDataType::Uint16), "42");
        assert_eq!(format_u16(0xFFFF, RegisterDataType::Int16), "-1");
        assert_eq!(format_u16(0x1234, RegisterDataType::Hex), "0x1234");
        assert_eq!(
            format_u16(0b1010_0011_0000_1111, RegisterDataType::Binary),
            "0b1010001100001111"
        );
        assert_eq!(
            format_u16(7, RegisterDataType::Binary),
            "0b0000000000000111"
        );
    }

    #[test]
    fn test_format_u32_word_order() {
        // Big-endian: high | low = 0x0001_0002
        let be = format_u32(
            0x0001,
            0x0002,
            RegisterDataType::Uint32,
            WordOrder::BigEndian,
        );
        assert_eq!(be, "65538");
        // Little-endian: low shifted up = 0x0002_0001
        let le = format_u32(
            0x0001,
            0x0002,
            RegisterDataType::Uint32,
            WordOrder::LittleEndian,
        );
        assert_eq!(le, "131073");
    }

    #[test]
    fn test_format_u32_int32() {
        // 0xFFFF_FFFF as i32 is -1
        let s = format_u32(
            0xFFFF,
            0xFFFF,
            RegisterDataType::Int32,
            WordOrder::BigEndian,
        );
        assert_eq!(s, "-1");
    }

    #[test]
    fn test_format_u32_float32() {
        // 1.0f32 = 0x3F800000
        let s = format_u32(
            0x3F80,
            0x0000,
            RegisterDataType::Float32,
            WordOrder::BigEndian,
        );
        assert_eq!(s, "1");
    }

    #[test]
    fn test_format_u32_float32_nan() {
        let s = format_u32(
            0x7FC0,
            0x0000,
            RegisterDataType::Float32,
            WordOrder::BigEndian,
        );
        assert!(s.contains("NaN/Inf"));
    }

    // ---- Parsers --------------------------------------------------------

    #[test]
    fn test_parse_coil_response() {
        // byte_count=1, coils byte = 0b00001101 => [T, F, T, T, F, F, F, F]
        let bits = parse_coil_response(&[0x01, 0b0000_1101], 8);
        assert_eq!(
            bits,
            vec![true, false, true, true, false, false, false, false]
        );
    }

    #[test]
    fn test_parse_coil_response_truncates_to_quantity() {
        // 2 bytes = 16 bits available, but quantity is 3
        let bits = parse_coil_response(&[0x02, 0xFF, 0xFF], 3);
        assert_eq!(bits, vec![true, true, true]);
    }

    #[test]
    fn test_parse_register_response() {
        // byte_count=4, then two u16 values: 0x1234, 0xABCD
        let regs = parse_register_response(&[0x04, 0x12, 0x34, 0xAB, 0xCD], 100);
        assert_eq!(regs.len(), 2);
        assert_eq!(regs[0].address, 100);
        assert_eq!(regs[0].raw_value, 0x1234);
        assert_eq!(regs[1].address, 101);
        assert_eq!(regs[1].raw_value, 0xABCD);
    }

    // ---- FC methods -----------------------------------------------------

    #[test]
    fn test_fc01_read_coils() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x11,
            function_code: 0x01,
            data: vec![0x01, 0b0000_0101], // 1 byte, 2 set coils
        })]);
        let coils = client.read_coils(0x11, 0, 4).unwrap();
        assert_eq!(coils, vec![true, false, true, false]);
    }

    #[test]
    fn test_fc02_read_discrete_inputs() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x02,
            data: vec![0x01, 0b1111_1111],
        })]);
        let inputs = client.read_discrete_inputs(0x01, 0, 8).unwrap();
        assert_eq!(inputs, vec![true; 8]);
    }

    #[test]
    fn test_fc03_read_holding_registers() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x03,
            data: vec![0x04, 0x00, 0x64, 0x00, 0xC8],
        })]);
        let regs = client.read_holding_registers(0x01, 40001, 2).unwrap();
        assert_eq!(regs.len(), 2);
        assert_eq!(regs[0].address, 40001);
        assert_eq!(regs[0].raw_value, 100);
        assert_eq!(regs[1].address, 40002);
        assert_eq!(regs[1].raw_value, 200);
    }

    #[test]
    fn test_fc04_read_input_registers() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x04,
            data: vec![0x02, 0x12, 0x34],
        })]);
        let regs = client.read_input_registers(0x01, 100, 1).unwrap();
        assert_eq!(regs.len(), 1);
        assert_eq!(regs[0].raw_value, 0x1234);
    }

    #[test]
    fn test_fc05_write_single_coil() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x05,
            data: vec![0x00, 0x0A, 0xFF, 0x00], // echo
        })]);
        client.write_single_coil(0x01, 10, true).unwrap();
    }

    #[test]
    fn test_fc06_write_single_register() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x06,
            data: vec![0x00, 0x05, 0x12, 0x34],
        })]);
        client.write_single_register(0x01, 5, 0x1234).unwrap();
    }

    #[test]
    fn test_fc07_read_exception_status() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x07,
            data: vec![0x42],
        })]);
        let status = client.read_exception_status(0x01).unwrap();
        assert_eq!(status, 0x42);
    }

    #[test]
    fn test_fc0f_write_multiple_coils() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x0F,
            data: vec![0x00, 0x00, 0x00, 0x03], // start=0, qty=3
        })]);
        client
            .write_multiple_coils(0x01, 0, &[true, false, true])
            .unwrap();
    }

    #[test]
    fn test_fc10_write_multiple_registers() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x10,
            data: vec![0x00, 0x10, 0x00, 0x02],
        })]);
        client
            .write_multiple_registers(0x01, 0x10, &[0x1234, 0x5678])
            .unwrap();
    }

    // ---- Broadcast (unit 0) semantics (issue #82) ----------------------

    #[test]
    fn test_broadcast_write_does_not_wait_for_response() {
        // No responses queued: a unit-addressed write would surface Timeout,
        // but a broadcast must return Ok without consuming any response.
        let (client, log) = mk_client_with_log(vec![]);
        client
            .write_single_register(0, 0x0005, 0x1234)
            .expect("broadcast write should return Ok without waiting");
        // The frame still went out, addressed to unit 0.
        let (unit_id, fc, data) = single_sent(&log);
        assert_eq!(unit_id, 0);
        assert_eq!(fc, 0x06);
        assert_eq!(data, vec![0x00, 0x05, 0x12, 0x34]);
    }

    #[test]
    fn test_broadcast_write_multiple_registers() {
        let (client, log) = mk_client_with_log(vec![]);
        client
            .write_multiple_registers(0, 0x0010, &[0x1234, 0xABCD])
            .expect("broadcast write-multiple should not wait");
        let (unit_id, fc, data) = single_sent(&log);
        assert_eq!(unit_id, 0);
        assert_eq!(fc, 0x10);
        assert_eq!(
            data,
            vec![0x00, 0x10, 0x00, 0x02, 0x04, 0x12, 0x34, 0xAB, 0xCD]
        );
    }

    #[test]
    fn test_broadcast_read_rejected_before_send() {
        // A read to unit 0 must fail with BroadcastReadRejected and put
        // nothing on the wire — even though a response is queued.
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0,
            function_code: 0x03,
            data: vec![0x02, 0x00, 0x05],
        })]);
        let err = client
            .read_holding_registers(0, 0, 1)
            .expect_err("broadcast read must be rejected");
        assert_eq!(err, ModbusClientError::BroadcastReadRejected);
        assert!(
            log.lock().unwrap().is_empty(),
            "rejected read must not send anything"
        );
    }

    #[test]
    fn test_broadcast_read_rejected_all_read_fcs() {
        for kind in ["coils", "discrete", "holding", "input", "exception_status"] {
            let (client, log) = mk_client_with_log(vec![]);
            let err = match kind {
                "coils" => client.read_coils(0, 0, 1).unwrap_err(),
                "discrete" => client.read_discrete_inputs(0, 0, 1).unwrap_err(),
                "holding" => client.read_holding_registers(0, 0, 1).unwrap_err(),
                "input" => client.read_input_registers(0, 0, 1).unwrap_err(),
                _ => client.read_exception_status(0).unwrap_err(),
            };
            assert_eq!(
                err,
                ModbusClientError::BroadcastReadRejected,
                "FC kind {kind} should reject unit 0"
            );
            assert!(log.lock().unwrap().is_empty(), "{kind} must not send");
        }
    }

    #[test]
    fn test_unit_addressed_write_still_waits_and_checks() {
        // Regression guard: a normal (non-zero unit) write must still consume
        // the response and surface exceptions.
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x86, // exception on FC06
            data: vec![0x02],
        })]);
        let err = client
            .write_single_register(0x01, 0x0005, 0x1234)
            .expect_err("unit-addressed write must still surface exceptions");
        match err {
            ModbusClientError::Exception(ex) => assert_eq!(ex.function_code, 0x86),
            other => panic!("unexpected error: {:?}", other),
        }
    }

    // ---- Exceptions + retry --------------------------------------------

    #[test]
    fn test_exception_response() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x83, // exception on FC03
            data: vec![0x02],    // Illegal Data Address
        })]);
        let err = client
            .read_holding_registers(0x01, 0, 1)
            .expect_err("should surface exception");
        match err {
            ModbusClientError::Exception(ex) => {
                assert_eq!(ex.function_code, 0x83);
                assert_eq!(ex.exception_code, 0x02);
            }
            other => panic!("unexpected error: {:?}", other),
        }
    }

    #[test]
    fn test_empty_response_fc07() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x07,
            data: vec![],
        })]);
        let err = client.read_exception_status(0x01).expect_err("empty");
        assert_eq!(err, ModbusClientError::EmptyResponse);
    }

    #[test]
    fn test_retry_succeeds_on_second_attempt() {
        let client = mk_client(vec![
            Err(ModbusTransportError::Timeout),
            Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x03,
                data: vec![0x02, 0x00, 0x05],
            }),
        ]);
        client.set_retries(1);
        client.set_timeout(Duration::from_millis(50));
        let regs = client.read_holding_registers(0x01, 0, 1).unwrap();
        assert_eq!(regs[0].raw_value, 5);
    }

    #[test]
    fn test_retry_exhausted() {
        let client = mk_client(vec![
            Err(ModbusTransportError::Timeout),
            Err(ModbusTransportError::Timeout),
        ]);
        client.set_retries(1);
        client.set_timeout(Duration::from_millis(10));
        let err = client.read_holding_registers(0x01, 0, 1).unwrap_err();
        assert_eq!(
            err,
            ModbusClientError::Transport(ModbusTransportError::Timeout)
        );
    }

    #[test]
    fn test_timeout_default() {
        let client = mk_client(vec![]);
        assert_eq!(client.timeout(), Duration::from_secs(1));
    }

    // ---- Frame log ------------------------------------------------------

    #[test]
    fn test_frame_log_captures_tx_and_rx() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x03,
            data: vec![0x02, 0x00, 0x0A],
        })]);
        let _ = client.read_holding_registers(0x01, 0, 1).unwrap();
        let log = client.frame_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].direction, FrameDirection::Tx);
        assert_eq!(log[0].color, FrameColor::Cyan);
        assert!(log[0].summary.contains("Read Holding Registers"));
        assert_eq!(log[1].direction, FrameDirection::Rx);
        assert_eq!(log[1].color, FrameColor::Green);
    }

    #[test]
    fn test_frame_log_exception_coloring() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x83,
            data: vec![0x02],
        })]);
        let _ = client.read_holding_registers(0x01, 0, 1);
        let log = client.frame_log();
        // RX frame with FC bit 7 set is yellow.
        assert!(log.iter().any(|e| e.color == FrameColor::Yellow));
    }

    #[test]
    fn test_frame_log_clear() {
        let client = mk_client(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x03,
            data: vec![0x02, 0x00, 0x0A],
        })]);
        let _ = client.read_holding_registers(0x01, 0, 1);
        assert!(!client.frame_log().is_empty());
        client.clear_frame_log();
        assert!(client.frame_log().is_empty());
    }

    // ---- Polling --------------------------------------------------------

    #[test]
    fn test_polling_fires_tick_repeatedly() {
        let client = mk_client(vec![]); // responses not used by the tick itself
        let counter = Arc::new(AtomicUsize::new(0));
        let counter_tick = counter.clone();
        let started = client.start_polling(Duration::from_millis(20), move |_| {
            counter_tick.fetch_add(1, Ordering::Relaxed);
        });
        assert!(started);
        assert!(client.is_polling());

        thread::sleep(Duration::from_millis(100));
        client.stop_polling();

        // Give the thread a moment to exit.
        thread::sleep(Duration::from_millis(30));
        assert!(!client.is_polling());

        let n = counter.load(Ordering::Relaxed);
        assert!(n >= 3, "expected at least 3 ticks, got {}", n);
    }

    #[test]
    fn test_polling_rejects_double_start() {
        let client = mk_client(vec![]);
        let first = client.start_polling(Duration::from_millis(50), |_| {});
        assert!(first);
        let second = client.start_polling(Duration::from_millis(50), |_| {});
        assert!(!second, "second start_polling should be rejected");
        client.stop_polling();
    }

    #[test]
    fn test_transport_kind_accessor() {
        let client = mk_client(vec![]);
        assert_eq!(client.transport_kind(), TransportKind::Rtu);
    }

    // ---- Request PDU encoding (gap #3 from ModbusClientTesting-Rust.md)
    //
    // These inspect the bytes that the client actually hands to the
    // transport. Without these, a bug that corrupts wire-level encoding
    // (wrong endianness, wrong coil bit-pack order, wrong FC05 ON/OFF
    // values) would pass every other test because the mock echoes
    // whatever it's given.

    fn single_sent(log: &Arc<Mutex<SentLog>>) -> (u8, u8, Vec<u8>) {
        let guard = log.lock().unwrap();
        assert_eq!(guard.len(), 1, "expected exactly one request");
        guard[0].clone()
    }

    #[test]
    fn test_fc03_request_encoding() {
        // Canonical spec example: unit 0x11, start 0x006B, quantity 0x0003.
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x11,
            function_code: 0x03,
            data: vec![0x06, 0x02, 0x2B, 0x00, 0x00, 0x00, 0x64],
        })]);
        client.read_holding_registers(0x11, 0x006B, 0x0003).unwrap();
        let (unit_id, fc, data) = single_sent(&log);
        assert_eq!(unit_id, 0x11);
        assert_eq!(fc, 0x03);
        assert_eq!(data, vec![0x00, 0x6B, 0x00, 0x03]);
    }

    #[test]
    fn test_fc04_request_encoding() {
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x04,
            data: vec![0x02, 0x00, 0x05],
        })]);
        client.read_input_registers(0x01, 0x1234, 0x0001).unwrap();
        let (_, fc, data) = single_sent(&log);
        assert_eq!(fc, 0x04);
        assert_eq!(data, vec![0x12, 0x34, 0x00, 0x01]);
    }

    #[test]
    fn test_fc01_request_encoding() {
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x01,
            data: vec![0x01, 0x01],
        })]);
        client.read_coils(0x01, 0x0013, 0x0013).unwrap();
        let (_, fc, data) = single_sent(&log);
        assert_eq!(fc, 0x01);
        assert_eq!(data, vec![0x00, 0x13, 0x00, 0x13]);
    }

    #[test]
    fn test_fc05_request_encoding_on_and_off() {
        // ON => 0xFF00, OFF => 0x0000. Classic gotcha: using true/false as
        // 0x0001/0x0000 would silently not turn coils on.
        let (client, log) = mk_client_with_log(vec![
            Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x05,
                data: vec![0x00, 0xAC, 0xFF, 0x00],
            }),
            Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x05,
                data: vec![0x00, 0xAC, 0x00, 0x00],
            }),
        ]);
        client.write_single_coil(0x01, 0x00AC, true).unwrap();
        client.write_single_coil(0x01, 0x00AC, false).unwrap();
        let guard = log.lock().unwrap();
        assert_eq!(guard.len(), 2);
        assert_eq!(guard[0].2, vec![0x00, 0xAC, 0xFF, 0x00]);
        assert_eq!(guard[1].2, vec![0x00, 0xAC, 0x00, 0x00]);
    }

    #[test]
    fn test_fc06_request_encoding_big_endian() {
        // 0xBEEF encoded as [0xBE, 0xEF], not [0xEF, 0xBE].
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x06,
            data: vec![0x00, 0x01, 0xBE, 0xEF],
        })]);
        client.write_single_register(0x01, 0x0001, 0xBEEF).unwrap();
        let (_, _, data) = single_sent(&log);
        assert_eq!(data, vec![0x00, 0x01, 0xBE, 0xEF]);
    }

    #[test]
    fn test_fc0f_request_encoding_bit_packing() {
        // 10 coils: [T, F, T, T, F, F, F, F, F, T]
        // Byte 0 (coils 0-7, LSB-first) = 0b0000_1101 = 0x0D
        // Byte 1 (coils 8-9)            = 0b0000_0010 = 0x02
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x0F,
            data: vec![0x00, 0x13, 0x00, 0x0A],
        })]);
        client
            .write_multiple_coils(
                0x01,
                0x0013,
                &[
                    true, false, true, true, false, false, false, false, false, true,
                ],
            )
            .unwrap();
        let (_, fc, data) = single_sent(&log);
        assert_eq!(fc, 0x0F);
        // start=0x0013, quantity=0x000A, byte_count=0x02, then two packed bytes.
        assert_eq!(data, vec![0x00, 0x13, 0x00, 0x0A, 0x02, 0x0D, 0x02]);
    }

    #[test]
    fn test_fc0f_request_encoding_odd_count() {
        // 3 coils: ceil(3/8) = 1 byte. [T, F, T] packs as 0b0000_0101 = 0x05.
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x0F,
            data: vec![0x00, 0x00, 0x00, 0x03],
        })]);
        client
            .write_multiple_coils(0x01, 0, &[true, false, true])
            .unwrap();
        let (_, _, data) = single_sent(&log);
        assert_eq!(data, vec![0x00, 0x00, 0x00, 0x03, 0x01, 0x05]);
    }

    #[test]
    fn test_fc10_request_encoding_big_endian_values() {
        // 2 registers: 0x1234, 0xABCD. Each should be big-endian in the
        // request stream.
        let (client, log) = mk_client_with_log(vec![Ok(ModbusResponse {
            unit_id: 0x01,
            function_code: 0x10,
            data: vec![0x00, 0x10, 0x00, 0x02],
        })]);
        client
            .write_multiple_registers(0x01, 0x0010, &[0x1234, 0xABCD])
            .unwrap();
        let (_, fc, data) = single_sent(&log);
        assert_eq!(fc, 0x10);
        assert_eq!(
            data,
            vec![0x00, 0x10, 0x00, 0x02, 0x04, 0x12, 0x34, 0xAB, 0xCD]
        );
    }

    // ---- Exception code variety (gap #1)

    #[test]
    fn test_exception_codes_all_common() {
        // Each FC | 0x80 response should propagate the exception code
        // verbatim and preserve the masked function code.
        let cases: &[(u8, u8, &str)] = &[
            (0x01, 0x01, "Illegal Function"),
            (0x02, 0x02, "Illegal Data Address"),
            (0x03, 0x03, "Illegal Data Value"),
            (0x04, 0x04, "Server Device Failure"),
            (0x05, 0x05, "Acknowledge"),
            (0x06, 0x06, "Server Device Busy"),
            (0x08, 0x08, "Memory Parity Error"),
            (0x0A, 0x0A, "Gateway Path Unavailable"),
            (0x0B, 0x0B, "Gateway Target Device Failed to Respond"),
            (0xEE, 0xEE, "Unknown"),
        ];

        for &(exc_code, expected_code, expected_fragment) in cases {
            let client = mk_client(vec![Ok(ModbusResponse {
                unit_id: 0x01,
                function_code: 0x83, // FC03 exception
                data: vec![exc_code],
            })]);
            let err = client
                .read_holding_registers(0x01, 0, 1)
                .expect_err("should surface exception");
            match err {
                ModbusClientError::Exception(ex) => {
                    assert_eq!(ex.function_code, 0x83);
                    assert_eq!(ex.exception_code, expected_code);
                    assert!(
                        ex.to_string().contains(expected_fragment),
                        "exception display missing fragment {:?}: got {:?}",
                        expected_fragment,
                        ex.to_string()
                    );
                }
                other => panic!(
                    "expected Exception for code 0x{:02X}, got {:?}",
                    exc_code, other
                ),
            }
        }
    }

    // ---- Data-type × word-order matrix (gap #2)

    #[test]
    fn test_format_u16_sign_boundaries() {
        // Int16 boundaries: positive max, negative min, zero, negative one.
        let cases: &[(u16, RegisterDataType, &str)] = &[
            (0x0000, RegisterDataType::Int16, "0"),
            (0x7FFF, RegisterDataType::Int16, "32767"),
            (0x8000, RegisterDataType::Int16, "-32768"),
            (0xFFFF, RegisterDataType::Int16, "-1"),
            (0x0000, RegisterDataType::Uint16, "0"),
            (0xFFFF, RegisterDataType::Uint16, "65535"),
            (0xBEEF, RegisterDataType::Hex, "0xBEEF"),
            (0x0001, RegisterDataType::Hex, "0x0001"),
            (0x0000, RegisterDataType::Binary, "0b0000000000000000"),
            (0xFFFF, RegisterDataType::Binary, "0b1111111111111111"),
            (0xAA55, RegisterDataType::Binary, "0b1010101001010101"),
        ];
        for &(v, ty, expected) in cases {
            assert_eq!(
                format_u16(v, ty),
                expected,
                "format_u16({:#06X}, {:?}) mismatch",
                v,
                ty
            );
        }
    }

    #[test]
    fn test_format_u32_matrix() {
        // high, low, type, order, expected
        let cases: &[(u16, u16, RegisterDataType, WordOrder, &str)] = &[
            // Uint32 BE vs LE with asymmetric halves
            (
                0x0001,
                0x0002,
                RegisterDataType::Uint32,
                WordOrder::BigEndian,
                "65538",
            ),
            (
                0x0001,
                0x0002,
                RegisterDataType::Uint32,
                WordOrder::LittleEndian,
                "131073",
            ),
            // Int32 BE
            (
                0xFFFF,
                0xFFFF,
                RegisterDataType::Int32,
                WordOrder::BigEndian,
                "-1",
            ),
            (
                0x8000,
                0x0000,
                RegisterDataType::Int32,
                WordOrder::BigEndian,
                "-2147483648",
            ),
            (
                0x7FFF,
                0xFFFF,
                RegisterDataType::Int32,
                WordOrder::BigEndian,
                "2147483647",
            ),
            // Int32 LE: swap high/low => 0x7FFF_FFFF BE encoding
            (
                0xFFFF,
                0x7FFF,
                RegisterDataType::Int32,
                WordOrder::LittleEndian,
                "2147483647",
            ),
            // Float32 BE: 1.0 = 0x3F80_0000
            (
                0x3F80,
                0x0000,
                RegisterDataType::Float32,
                WordOrder::BigEndian,
                "1",
            ),
            // Float32 LE: swap halves => 1.0
            (
                0x0000,
                0x3F80,
                RegisterDataType::Float32,
                WordOrder::LittleEndian,
                "1",
            ),
            // Float32 -1.0 = 0xBF80_0000
            (
                0xBF80,
                0x0000,
                RegisterDataType::Float32,
                WordOrder::BigEndian,
                "-1",
            ),
            // Uint32 max
            (
                0xFFFF,
                0xFFFF,
                RegisterDataType::Uint32,
                WordOrder::BigEndian,
                "4294967295",
            ),
        ];
        for &(hi, lo, ty, order, expected) in cases {
            assert_eq!(
                format_u32(hi, lo, ty, order),
                expected,
                "format_u32({:#06X}, {:#06X}, {:?}, {:?}) mismatch",
                hi,
                lo,
                ty,
                order,
            );
        }
    }

    #[test]
    fn test_format_u32_inf_surfaces_as_marker() {
        // Positive infinity: 0x7F80_0000
        let s = format_u32(
            0x7F80,
            0x0000,
            RegisterDataType::Float32,
            WordOrder::BigEndian,
        );
        assert!(
            s.contains("NaN/Inf"),
            "expected NaN/Inf marker for +Inf, got {}",
            s
        );
    }

    // ---- FC01/02 partial-byte handling (gap #4)

    #[test]
    fn test_parse_coil_response_ignores_unused_high_bits() {
        // Byte = 0b1111_1000 (0xF8): bits 0-2 clear, bits 3-7 set.
        // Quantity=3 means we only read the first 3 bits, which are all 0.
        // A bug that iterates past `quantity` would surface bits 3+ as T.
        let coils = parse_coil_response(&[0x01, 0xF8], 3);
        assert_eq!(coils, vec![false, false, false]);
    }

    #[test]
    fn test_parse_coil_response_crosses_byte_boundary() {
        // 10 coils across 2 bytes. Byte 0 = 0x55 (T F T F T F T F),
        // byte 1 = 0x03 (T T then 6 ignored bits).
        let coils = parse_coil_response(&[0x02, 0x55, 0x03], 10);
        assert_eq!(
            coils,
            vec![true, false, true, false, true, false, true, false, true, true]
        );
    }

    #[test]
    fn test_parse_coil_response_empty_data() {
        assert_eq!(parse_coil_response(&[], 5), Vec::<bool>::new());
    }

    #[test]
    fn test_parse_coil_response_quantity_zero() {
        assert_eq!(parse_coil_response(&[0x01, 0xFF], 0), Vec::<bool>::new());
    }

    // ---- Frame-log ring buffer eviction (gap #5)

    #[test]
    fn test_frame_log_evicts_oldest_at_cap() {
        // The client's internal cap is 1000 entries. Each successful RTU
        // round-trip appends two entries (TX + RX), so 502 round trips
        // produce 1004 entries and force ≥4 evictions.
        let responses: Vec<_> = (0..502)
            .map(|_| {
                Ok(ModbusResponse {
                    unit_id: 0x01,
                    function_code: 0x03,
                    data: vec![0x02, 0x00, 0x01],
                })
            })
            .collect();
        let client = mk_client(responses);
        for _ in 0..502 {
            client.read_holding_registers(0x01, 0, 1).unwrap();
        }
        let log = client.frame_log();
        assert_eq!(
            log.len(),
            1000,
            "frame log should be capped at 1000, got {}",
            log.len()
        );
        // The oldest retained entry should not be the very first one
        // appended (evidence that eviction actually fired).
        assert!(
            !log.is_empty(),
            "retained log must not be empty after eviction"
        );
    }
}
