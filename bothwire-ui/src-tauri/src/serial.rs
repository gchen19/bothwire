use serde::{Deserialize, Serialize};
use serialport::{self, ClearBuffer, DataBits, FlowControl, Parity, SerialPort, StopBits};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// How long a write may wait, in all, for the port to take every byte.
///
/// The port's own timeout (100 ms) bounds one `write` syscall, which is right
/// for the reader but far too short for a send: a device that holds the line
/// with XOFF (or CTS) while it erases flash must not cost the caller its
/// command (gh #330). A write retries until this deadline, and only then
/// fails. Override per session with [`SerialSession::set_write_timeout`].
pub const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The most one `write` syscall is handed.
///
/// The port's fd is blocking; its timeout only bounds the `poll` before each
/// syscall. Once poll says "writable", a blocking tty `write` does not return
/// until it has taken the *whole* buffer, so one large write to a stalled
/// port blocks in the kernel with no timeout at all. Linux reports a tty
/// writable only while fewer than 256 bytes are queued (`WAKEUP_CHARS`), so a
/// chunk this size fits the room poll promised and the deadline stays real.
const WRITE_CHUNK: usize = 256;

/// The longest the reader waits for a sender to record what the port just took. Only a
/// sender that is stuck takes this long, and received data must go on even then.
const RECORD_WAIT: Duration = Duration::from_secs(1);

/// Whether a sender is between giving bytes to the port and recording them. The reader
/// waits for that to end before it passes on what it read, which may be the answer to
/// those bytes (gh #418). It is a state and not a lock, so no one can deadlock on it.
#[derive(Default)]
struct Recording {
    /// Goes up at the start and at the end, so it is odd in between.
    steps: Mutex<u64>,
    ended: Condvar,
}

/// Ends the recording when dropped.
struct RecordingGuard<'a>(&'a Recording);

impl Recording {
    fn begin(&self) -> RecordingGuard<'_> {
        *self.steps.lock().unwrap() += 1;
        RecordingGuard(self)
    }

    fn wait(&self) {
        let steps = self.steps.lock().unwrap();
        let now = *steps;
        if now % 2 == 1 {
            let _ = self
                .ended
                .wait_timeout_while(steps, RECORD_WAIT, |steps| *steps == now);
        }
    }
}

impl Drop for RecordingGuard<'_> {
    fn drop(&mut self) {
        *self.0.steps.lock().unwrap() += 1;
        self.0.ended.notify_all();
    }
}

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

/// A write that did not deliver every byte.
///
/// `written` is how many leading bytes the driver *did* take before the
/// failure, so a caller can record exactly what went out (the hex view's TX
/// stream, for instance) rather than all or nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteError {
    pub written: usize,
    pub message: String,
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<WriteError> for String {
    fn from(e: WriteError) -> Self {
        e.message
    }
}

/// How a session's port came to be closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortEnd {
    /// The device went away.
    Lost,
    /// We closed it.
    Closed,
}

/// A handle that writes to a session's port without borrowing the session.
///
/// Taken from [`SerialSession::writer`] under whatever lock guards the
/// session, then used after that lock is released, so a write that waits out
/// flow control doesn't hold up everything else that needs the session.
/// It shares the session's port slot: once the session closes, a write in
/// progress fails with "port closed" instead of writing to a stale port.
pub struct SerialWriter {
    port: Arc<Mutex<Option<Box<dyn SerialPort>>>>,
    write_lock: Arc<Mutex<()>>,
    recording: Arc<Recording>,
    in_transfer: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    bytes_sent: Arc<AtomicU64>,
    timeout: Duration,
    flow_control: String,
}

impl SerialWriter {
    /// Write every byte of `data`, or fail saying how many went out.
    ///
    /// Each attempt holds the port lock for at most one port timeout, so
    /// DTR/RTS, break and modem-status calls still get through while a write
    /// is held off by flow control. Writes are serialised among themselves, so
    /// two senders never interleave their bytes. Once every byte is with the
    /// driver it waits, within the same deadline, for the output queue to
    /// drain; if the deadline passes first the bytes stay queued in the driver
    /// (they go out on XON) and the write still succeeds, since nothing is lost.
    pub fn write_all(&self, data: &[u8]) -> Result<(), WriteError> {
        self.write_all_with(data, &mut |_| {})
    }

    /// Like [`write_all`](Self::write_all), and hands each piece to `taken` as soon as
    /// the driver has it. That is before the wait for the output queue to drain: a
    /// quick device answers while that is still going on, and the answer must not be
    /// recorded before what it answers (gh #390). Until `taken` returns, the reader does
    /// not pass on what it has read (gh #418).
    ///
    /// `taken` runs without the port lock.
    ///
    /// During a file transfer this fails at once: the device would take the bytes for
    /// part of the file. The transfer writes with [`write_until`](Self::write_until).
    pub fn write_all_with(
        &self,
        data: &[u8],
        taken: &mut dyn FnMut(&[u8]),
    ) -> Result<(), WriteError> {
        self.refuse_during_transfer(data.len())?;
        // The time spent waiting for another sender is not this one's.
        let deadline = Instant::now() + self.timeout;
        let turn = self.wait_for_turn(data.len(), &mut |_| {
            self.in_transfer.load(Ordering::Relaxed) || Instant::now() >= deadline
        });
        self.refuse_during_transfer(data.len())?;
        let turn = turn?;
        let deadline = Instant::now() + self.timeout;
        self.write_in_turn(&turn, data, taken, &mut |_| Instant::now() >= deadline)
    }

    /// Like [`write_all`](Self::write_all), but `give_up` decides how long to
    /// wait. It is asked whenever the port holds the write back, with the
    /// number of bytes that have not gone out yet, and must not block.
    ///
    /// Another sender may be holding the line for as long as it likes, so
    /// waiting for one to finish counts as well.
    pub fn write_until(
        &self,
        data: &[u8],
        give_up: &mut dyn FnMut(usize) -> bool,
    ) -> Result<(), WriteError> {
        let turn = self.wait_for_turn(data.len(), give_up)?;
        self.write_in_turn(&turn, data, &mut |_| {}, give_up)
    }

    /// Whether the port has closed, and how. It stays that way: a reconnect opens a new
    /// port, with writers of its own. Everything that was received has been passed on
    /// by then.
    pub fn port_end(&self) -> Option<PortEnd> {
        if self.running.load(Ordering::Acquire) {
            None
        } else if self.closed.load(Ordering::Relaxed) {
            Some(PortEnd::Closed)
        } else {
            Some(PortEnd::Lost)
        }
    }

    fn refuse_during_transfer(&self, waiting: usize) -> Result<(), WriteError> {
        if self.in_transfer.load(Ordering::Relaxed) {
            let reason = "a file transfer is running on this session";
            return Err(self.error(0, waiting, reason.into()));
        }
        Ok(())
    }

    fn wait_for_turn(
        &self,
        waiting: usize,
        give_up: &mut dyn FnMut(usize) -> bool,
    ) -> Result<MutexGuard<'_, ()>, WriteError> {
        loop {
            match self.write_lock.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
                Err(TryLockError::WouldBlock) => {
                    if give_up(waiting) {
                        let reason = "another send is still waiting for the port";
                        return Err(self.error(0, waiting, reason.into()));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    fn write_in_turn(
        &self,
        _turn: &MutexGuard<'_, ()>,
        data: &[u8],
        taken: &mut dyn FnMut(&[u8]),
        give_up: &mut dyn FnMut(usize) -> bool,
    ) -> Result<(), WriteError> {
        let mut written = 0;
        while written < data.len() {
            let end = data.len().min(written + WRITE_CHUNK);
            let Some((attempt, queued)) = self.write_once(&data[written..end], taken) else {
                return Err(self.error(written, data.len(), "port closed".into()));
            };
            match attempt {
                Ok(n) if n > 0 => {
                    written += n;
                    self.bytes_sent.fetch_add(n as u64, Ordering::Relaxed);
                    continue;
                }
                // Nothing taken this round: the port is full or stopped.
                Ok(_) => std::thread::sleep(Duration::from_millis(1)),
                Err(ref e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => {
                    return Err(self.error(written, data.len(), format!("Write error: {e}")));
                }
            }
            if give_up(data.len() - written + queued) {
                return Err(self.error(written, data.len(), self.timeout_message()));
            }
        }
        self.drain(give_up);
        Ok(())
    }

    /// One attempt at writing `data`: what came of it, and how much the driver still has
    /// to send. `None` if the port is closed.
    fn write_once(
        &self,
        data: &[u8],
        taken: &mut dyn FnMut(&[u8]),
    ) -> Option<(std::io::Result<usize>, usize)> {
        let mut guard = self.port.lock().unwrap();
        let port = guard.as_mut()?;
        // Wait for room before the recording begins, or what the device says meanwhile
        // would wait as well. An empty write does just that. On Windows it would not, and
        // needs no replacement: the port cannot be read during a write there.
        let room = if cfg!(unix) { port.write(&[]) } else { Ok(0) };
        if let Err(e) = room {
            return Some((Err(e), port.bytes_to_write().unwrap_or(0) as usize));
        }
        let _recording = self.recording.begin();
        let attempt = port.write(data);
        let queued = port.bytes_to_write().unwrap_or(0) as usize;
        drop(guard);
        if let Ok(n @ 1..) = attempt {
            taken(&data[..n]);
        }
        Some((attempt, queued))
    }

    /// Wait, unless told to give up, for the driver's output queue to empty,
    /// then let the port finish the last character. `flush` (tcdrain) alone has no
    /// timeout and would block for as long as the device withholds XON.
    fn drain(&self, give_up: &mut dyn FnMut(usize) -> bool) {
        loop {
            let mut guard = self.port.lock().unwrap();
            let Some(port) = guard.as_mut() else { return };
            match port.bytes_to_write() {
                Ok(0) | Err(_) => {
                    if let Err(e) = port.flush() {
                        log::debug!("serial flush after write: {e}");
                    }
                    return;
                }
                Ok(queued) if give_up(queued as usize) => {
                    log::warn!(
                        "serial write: {queued} bytes still queued in the driver; \
                         they go out when the port resumes"
                    );
                    return;
                }
                Ok(_) => {}
            }
            drop(guard);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Throw away what the driver has not sent yet.
    pub fn discard_unsent(&self) {
        if let Some(port) = self.port.lock().unwrap().as_ref() {
            if let Err(e) = port.clear(ClearBuffer::Output) {
                log::debug!("serial discard: {e}");
            }
        }
    }

    fn timeout_message(&self) -> String {
        let why = match self.flow_control.to_lowercase().as_str() {
            "software" | "xonxoff" => "software flow control is on and the device has not sent XON",
            "hardware" | "rtscts" => "hardware flow control is on and CTS is not asserted",
            _ => "the port is not accepting data",
        };
        format!(
            "Write timed out after {:.1} s: {why}",
            self.timeout.as_secs_f64()
        )
    }

    fn error(&self, written: usize, total: usize, reason: String) -> WriteError {
        WriteError {
            written,
            message: format!("{reason} ({written} of {total} bytes sent)"),
        }
    }
}

/// A serial session wrapping a serial port with background read thread
#[allow(dead_code)]
pub struct SerialSession {
    port: Arc<Mutex<Option<Box<dyn SerialPort>>>>,
    /// Serialises writers, separately from `port`, so a write waiting on flow
    /// control doesn't lock out the port's other operations.
    write_lock: Arc<Mutex<()>>,
    recording: Arc<Recording>,
    /// Set while a file transfer has the line. Shared with the session's entry.
    pub in_transfer: Arc<AtomicBool>,
    write_timeout: Mutex<Duration>,
    port_path: String,
    config: Mutex<SerialConfig>,
    running: Arc<AtomicBool>,
    /// Set if we closed the port while the device was still there.
    closed: Arc<AtomicBool>,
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
            port: Arc::new(Mutex::new(Some(port))),
            write_lock: Arc::new(Mutex::new(())),
            recording: Arc::default(),
            in_transfer: Arc::new(AtomicBool::new(false)),
            write_timeout: Mutex::new(DEFAULT_WRITE_TIMEOUT),
            port_path: port_path.to_string(),
            config: Mutex::new(config.clone()),
            running: Arc::new(AtomicBool::new(true)),
            closed: Arc::default(),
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
        Self::for_test(None, port_path, config)
    }

    /// Test-only: a session on a port that is already open (see `test_port`).
    #[cfg(test)]
    pub(crate) fn on_port_for_test(
        port: Box<dyn SerialPort>,
        port_path: &str,
        config: &SerialConfig,
    ) -> Self {
        Self::for_test(Some(port), port_path, config)
    }

    #[cfg(test)]
    fn for_test(port: Option<Box<dyn SerialPort>>, port_path: &str, config: &SerialConfig) -> Self {
        Self {
            running: Arc::new(AtomicBool::new(port.is_some())),
            closed: Arc::default(),
            port: Arc::new(Mutex::new(port)),
            write_lock: Arc::new(Mutex::new(())),
            recording: Arc::default(),
            in_transfer: Arc::new(AtomicBool::new(false)),
            write_timeout: Mutex::new(DEFAULT_WRITE_TIMEOUT),
            port_path: port_path.to_string(),
            config: Mutex::new(config.clone()),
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
        let recording = self.recording.clone();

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
                        recording.wait();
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
                        running.store(false, Ordering::Release);
                        break;
                    }
                    Err(e) => {
                        log::error!("Serial read error: {}", e);
                        running.store(false, Ordering::Release);
                        break;
                    }
                }
            }
        });

        *self.read_thread.lock().unwrap() = Some(handle);
    }

    /// Write every byte of `data` to the serial port, waiting up to the write
    /// timeout for flow control to let it through (see
    /// [`SerialWriter::write_all`]). `Ok` carries `data.len()`: a short write
    /// is an error, never a smaller `Ok` (gh #330).
    pub fn write(&self, data: &[u8]) -> Result<usize, String> {
        self.write_all(data)
            .map(|()| data.len())
            .map_err(String::from)
    }

    /// Like [`write`](Self::write), but on failure says how many bytes did go
    /// out.
    pub fn write_all(&self, data: &[u8]) -> Result<(), WriteError> {
        self.writer().write_all(data)
    }

    /// A handle for writing after the lock that guards this session has been
    /// released. See [`SerialWriter`].
    pub fn writer(&self) -> SerialWriter {
        SerialWriter {
            port: self.port.clone(),
            write_lock: self.write_lock.clone(),
            recording: self.recording.clone(),
            in_transfer: self.in_transfer.clone(),
            running: self.running.clone(),
            closed: self.closed.clone(),
            bytes_sent: self.bytes_sent.clone(),
            timeout: *self.write_timeout.lock().unwrap(),
            flow_control: self.config.lock().unwrap().flow_control.clone(),
        }
    }

    /// How long a write may wait for the port to take every byte.
    pub fn set_write_timeout(&self, timeout: Duration) {
        *self.write_timeout.lock().unwrap() = timeout;
    }

    /// Clone the underlying serial port handle (for router forwarding).
    /// Returns None if port is not open or clone fails.
    pub fn try_clone_port(&self) -> Option<Box<dyn SerialPort>> {
        let guard = self.port.lock().unwrap();
        guard.as_ref().and_then(|p| p.try_clone().ok())
    }

    /// Close the serial port and stop the read thread
    pub fn close(&self) {
        if self.running.load(Ordering::Relaxed) {
            self.closed.store(true, Ordering::Relaxed);
        }
        self.running.store(false, Ordering::Release);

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

/// Sorts port names as people count: `COM3` before `COM12`.
fn port_order(path: &str) -> (String, u64, String) {
    let stem = path.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = path[stem.len()..].parse().unwrap_or(0);
    (stem.to_ascii_lowercase(), number, path.to_string())
}

/// Whether `path` is a built-in Linux port with no hardware behind it (gh #444).
///
/// Linux sets up a fixed number of `/dev/ttyS*` for the serial8250 driver, 32 on many
/// PCs, before it knows which exist. The ones without a UART have the type 0 until
/// `setserial` gives them another. Any other driver makes a port only for a device it
/// found. If something cannot be read, the port counts as real.
///
/// `sys_tty` is `/sys/class/tty`.
fn has_no_uart(sys_tty: &Path, path: &str) -> bool {
    let number = path.strip_prefix("/dev/ttyS").unwrap_or_default();
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return false; // another kind, such as ttySC0 or ttySTM0
    }
    let port = sys_tty.join(format!("ttyS{number}"));
    if !std::fs::read_to_string(port.join("type")).is_ok_and(|t| t.trim() == "0") {
        return false;
    }
    // Since Linux 6.5 the driver is not on the device itself but two levels further up.
    std::fs::canonicalize(port.join("device")).is_ok_and(|device| {
        device.ancestors().any(|dir| {
            std::fs::read_to_string(dir.join("uevent"))
                .is_ok_and(|text| text.lines().any(|line| line == "DRIVER=serial8250"))
        })
    })
}

/// Leaves out the ports without hardware and sorts the rest: USB ports, which are known
/// devices, first, then by name. The system's own order is of no use: Linux goes by where
/// a port is connected, and on Windows some ports change places each time.
fn tidy_ports(mut ports: Vec<PortInfo>, sys_tty: &Path) -> Vec<PortInfo> {
    ports.retain(|p| !has_no_uart(sys_tty, &p.path));
    ports.sort_by_cached_key(|p| (p.port_type != "usb", port_order(&p.path)));
    ports
}

/// List available serial ports on the system. The list is only an offer: a port that is
/// not in it can still be opened by its path.
pub fn available_ports() -> Result<Vec<PortInfo>, String> {
    // Test hook: BOTHWIRE_PORTS_ONLY suppresses the real hardware scan, so the
    // list is exactly BOTHWIRE_EXTRA_PORTS and nothing else. Unset in production.
    //
    // Without it a screen that *renders* the port list cannot have a visual
    // baseline: this repo's own CI box reports its real ports — four FTDI
    // channels from the Modbus HIL bench plus its built-in ones — and a different
    // machine reports a different set. That is a property of the hardware, not
    // of the UI (gh #240).
    let scan_hardware = std::env::var("BOTHWIRE_PORTS_ONLY").is_err();

    let ports = if scan_hardware {
        serialport::available_ports().map_err(|e| format!("Port scan error: {}", e))?
    } else {
        Vec::new()
    };

    let ports: Vec<PortInfo> = ports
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
    let mut result = tidy_ports(ports, Path::new("/sys/class/tty"));

    // Test hook: BOTHWIRE_EXTRA_PORTS (comma-separated paths) lets E2E tests
    // expose a virtual serial port (e.g. a pty created by the harness) in the
    // port list so a session can be opened headlessly. Unset in production.
    //
    // `path=vid:pid:serial` gives a port a USB identity, so reconnect tests can
    // unplug a device and bring it back under another name (gh #302). Like real
    // hardware, such a port is listed only while it is there.
    if let Ok(extra) = std::env::var("BOTHWIRE_EXTRA_PORTS") {
        for item in extra.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (path, usb) = match item.split_once('=') {
                Some((path, id)) => (path, Some(id)),
                None => (item, None),
            };
            if usb.is_some() && !std::path::Path::new(path).exists() {
                continue;
            }
            let mut id = usb.unwrap_or_default().split(':').map(str::to_string);
            result.push(PortInfo {
                path: path.to_string(),
                description: Some("virtual test port".to_string()),
                manufacturer: None,
                vendor_id: id.next().filter(|s| !s.is_empty()),
                product_id: id.next(),
                serial_number: id.next(),
                port_type: "virtual".to_string(),
            });
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BOTHWIRE_PORTS_ONLY` + `BOTHWIRE_EXTRA_PORTS` must produce exactly the
    /// extras, in order. This is what makes a screen that renders the port list
    /// baseline-able at all (gh #240) — see the comment on the hook.
    ///
    /// Both variables are process-global, so this test sets and clears them in
    /// one place rather than being split across cases that could interleave.
    #[test]
    fn ports_only_hook_returns_exactly_the_extras() {
        // SAFETY: single test touching these vars; restored before returning.
        unsafe {
            std::env::set_var("BOTHWIRE_PORTS_ONLY", "1");
            std::env::set_var("BOTHWIRE_EXTRA_PORTS", "/tmp/pty-a,/tmp/pty-b,/dev/ttyS9");
        }
        let ports = available_ports().unwrap();
        unsafe {
            std::env::remove_var("BOTHWIRE_PORTS_ONLY");
            std::env::remove_var("BOTHWIRE_EXTRA_PORTS");
        }

        assert_eq!(paths(&ports), ["/tmp/pty-a", "/tmp/pty-b", "/dev/ttyS9"]);
        assert!(ports.iter().all(|p| p.port_type == "virtual"));
        assert!(ports.iter().all(|p| p.serial_number.is_none()));

        // With an identity: listed only while the node exists.
        let node = tempfile::NamedTempFile::new().unwrap();
        let path = node.path().to_string_lossy().into_owned();
        // SAFETY: as above.
        unsafe {
            std::env::set_var("BOTHWIRE_PORTS_ONLY", "1");
            std::env::set_var(
                "BOTHWIRE_EXTRA_PORTS",
                format!("{path}=2fe3:0004:00C0FFEE,{path}-gone=2fe3:0004:00C0FFEE"),
            );
        }
        let ports = available_ports().unwrap();
        unsafe {
            std::env::remove_var("BOTHWIRE_PORTS_ONLY");
            std::env::remove_var("BOTHWIRE_EXTRA_PORTS");
        }
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].path, path);
        assert_eq!(ports[0].vendor_id.as_deref(), Some("2fe3"));
        assert_eq!(ports[0].product_id.as_deref(), Some("0004"));
        assert_eq!(ports[0].serial_number.as_deref(), Some("00C0FFEE"));

        // Without the hook: this machine's own ports, if it has any, tidied (gh #444).
        let ports = available_ports().unwrap();
        let tidied = tidy_ports(ports.clone(), Path::new("/sys/class/tty"));
        assert_eq!(paths(&ports), paths(&tidied));
    }

    #[test]
    fn ports_are_listed_in_counting_order() {
        let mut ports = [
            "COM12",
            "CNCB0",
            "COM3",
            "com4",
            "CNCA0",
            "COM",
            "COM99999999999999999999",
        ];
        ports.sort_by_cached_key(|p| port_order(p));
        assert_eq!(
            ports,
            [
                "CNCA0",
                "CNCB0",
                "COM",
                "COM99999999999999999999",
                "COM3",
                "com4",
                "COM12"
            ]
        );
    }

    fn port(path: &str, port_type: &str) -> PortInfo {
        PortInfo {
            path: path.to_string(),
            description: None,
            manufacturer: None,
            vendor_id: None,
            product_id: None,
            serial_number: None,
            port_type: port_type.to_string(),
        }
    }

    fn paths(ports: &[PortInfo]) -> Vec<&str> {
        ports.iter().map(|p| p.path.as_str()).collect()
    }

    /// Adds a port to a made-up `/sys/class/tty`, as Linux before 6.5 lays it out.
    fn add_tty(sys_tty: &Path, name: &str, driver: &str, uart_type: Option<&str>) {
        let device = sys_tty.join(name).join("device");
        std::fs::create_dir_all(&device).unwrap();
        let uevent = format!("DRIVER={driver}\nMODALIAS=platform:{driver}\n");
        std::fs::write(device.join("uevent"), uevent).unwrap();
        if let Some(uart_type) = uart_type {
            std::fs::write(sys_tty.join(name).join("type"), format!("{uart_type}\n")).unwrap();
        }
    }

    /// The list from the issue: 32 built-in ports, of which two exist (gh #444).
    #[test]
    fn test_built_in_ports_without_hardware_are_left_out() {
        let sys = tempfile::tempdir().unwrap();
        let mut ports = vec![port("/dev/ttyUSB10", "usb"), port("/dev/ttyUSB2", "usb")];
        // In the order Linux gives: by name as text, and the one from the BIOS last.
        let mut numbers: Vec<String> = (1..32).map(|n| n.to_string()).collect();
        numbers.sort();
        for n in numbers.iter().map(String::as_str).chain(["0"]) {
            let (driver, uart_type) = match n {
                "0" => ("serial", "4"),
                "10" | "2" => ("serial8250", "4"),
                _ => ("serial8250", "0"),
            };
            add_tty(sys.path(), &format!("ttyS{n}"), driver, Some(uart_type));
            ports.push(port(&format!("/dev/ttyS{n}"), "unknown"));
        }
        let listed = tidy_ports(ports.clone(), sys.path());
        assert_eq!(
            paths(&listed),
            [
                "/dev/ttyUSB2",
                "/dev/ttyUSB10",
                "/dev/ttyS0",
                "/dev/ttyS2",
                "/dev/ttyS10"
            ]
        );

        // `setserial` gives a port its type later, and the next look finds it.
        std::fs::write(sys.path().join("ttyS7/type"), "4\n").unwrap();
        let listed = tidy_ports(ports, sys.path());
        assert!(paths(&listed).contains(&"/dev/ttyS7"));
    }

    /// Only a clear "no UART" from the driver that makes empty ports hides one.
    #[test]
    fn test_a_port_that_may_be_real_stays() {
        let sys = tempfile::tempdir().unwrap();
        let dir = sys.path();
        add_tty(dir, "ttyS0", "serial8250", Some("0"));
        assert!(has_no_uart(dir, "/dev/ttyS0"));

        add_tty(dir, "ttyS1", "serial8250", None);
        add_tty(dir, "ttyS2", "serial8250", Some(""));
        add_tty(dir, "ttyS3", "dw-apb-uart", Some("0"));
        add_tty(dir, "ttyS4", "serial8250", None);
        std::fs::create_dir(dir.join("ttyS4/type")).unwrap(); // cannot be read
        add_tty(dir, "ttyS5", "serial8250", Some("0"));
        std::fs::remove_dir_all(dir.join("ttyS5/device")).unwrap();
        for name in ["ttyAMA0", "ttySC0", "ttySTM0", "ttyO0", "ttyUSB0"] {
            add_tty(dir, name, "serial8250", Some("0"));
        }
        for name in [
            "ttyS1", "ttyS2", "ttyS3", "ttyS4", "ttyS5", "ttyS6", "ttyAMA0", "ttySC0", "ttySTM0",
            "ttyO0", "ttyUSB0",
        ] {
            assert!(!has_no_uart(dir, &format!("/dev/{name}")), "{name}");
        }
        assert!(!has_no_uart(dir, "COM3"));
        assert!(!has_no_uart(&dir.join("missing"), "/dev/ttyS0"));
    }

    /// Since Linux 6.5 there are two more levels between a port and its driver.
    #[cfg(unix)]
    #[test]
    fn test_an_empty_port_is_found_through_the_links_of_a_new_kernel() {
        let sys = tempfile::tempdir().unwrap();
        let sys_tty = sys.path().join("class/tty");
        std::fs::create_dir_all(&sys_tty).unwrap();
        for (name, parent, driver) in [
            ("ttyS4", "platform/serial8250", "serial8250"),
            ("ttyS5", "pci0000:00/0000:00:16.3", "serial"),
        ] {
            let parent = sys.path().join("devices").join(parent);
            let device = parent.join("ctrl:0/port:0.4");
            let tty = device.join("tty").join(name);
            std::fs::create_dir_all(&tty).unwrap();
            std::fs::write(parent.join("uevent"), format!("DRIVER={driver}\n")).unwrap();
            std::fs::write(device.join("uevent"), "DEVTYPE=port\nDRIVER=port\n").unwrap();
            std::fs::write(tty.join("type"), "0\n").unwrap();
            std::os::unix::fs::symlink("../../../port:0.4", tty.join("device")).unwrap();
            std::os::unix::fs::symlink(&tty, sys_tty.join(name)).unwrap();
        }
        assert!(has_no_uart(&sys_tty, "/dev/ttyS4"));
        assert!(!has_no_uart(&sys_tty, "/dev/ttyS5"));
    }

    /// USB first, then everything else by name, whatever the system calls it.
    #[test]
    fn test_ports_are_sorted_alike_on_every_system() {
        let ports = vec![
            port("/dev/ttyS10", "unknown"),
            port("/dev/ttyS4", "pci"),
            port("/dev/ttyUSB0", "usb"),
            port("/dev/ttyS2", "unknown"),
            port("/dev/rfcomm0", "bluetooth"),
            port("/dev/ttyAMA0", "unknown"),
            port("/dev/ttyACM1", "usb"),
        ];
        let listed = tidy_ports(ports, Path::new("/nonexistent"));
        assert_eq!(
            paths(&listed),
            [
                "/dev/ttyACM1",
                "/dev/ttyUSB0",
                "/dev/rfcomm0",
                "/dev/ttyAMA0",
                "/dev/ttyS2",
                "/dev/ttyS4",
                "/dev/ttyS10"
            ]
        );
    }

    /// Typing, macros and scripts must not wait for a file transfer, nor get between its
    /// blocks (gh #392).
    #[test]
    fn test_a_send_during_a_transfer_is_refused_at_once() {
        let session = SerialSession::disconnected_for_test("p", &SerialConfig::default());
        let message = |session: &SerialSession| {
            let started = Instant::now();
            let err = session.write_all(b"AT\r").unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(1));
            err.message
        };
        assert!(message(&session).contains("port closed"));

        session.in_transfer.store(true, Ordering::Relaxed);
        assert!(message(&session).contains("a file transfer is running"));
        // While the transfer is writing as well.
        let turn = session.write_lock.lock().unwrap();
        assert!(message(&session).contains("a file transfer is running"));
        drop(turn);

        // The transfer itself is not refused.
        let err = session.writer().write_until(b"x", &mut |_| true);
        assert!(err.unwrap_err().message.contains("port closed"));
        session.in_transfer.store(false, Ordering::Relaxed);
        assert!(message(&session).contains("port closed"));
    }

    /// One that was already waiting for its turn as well.
    #[test]
    fn test_a_transfer_that_begins_refuses_the_sends_that_wait() {
        let session = SerialSession::disconnected_for_test("p", &SerialConfig::default());
        let turn = session.write_lock.lock().unwrap();
        let writer = session.writer();
        let waiting = std::thread::spawn(move || writer.write_all(b"AT\r").unwrap_err());
        std::thread::sleep(Duration::from_millis(50));
        session.in_transfer.store(true, Ordering::Relaxed);
        let err = waiting.join().unwrap();
        drop(turn);
        assert!(err.message.contains("a file transfer is running"), "{err}");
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

        /// Read everything the master end has buffered, without blocking.
        fn drain_master(master: &mut std::fs::File) -> Vec<u8> {
            unsafe {
                let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
                libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let mut out = Vec::new();
            let mut buf = [0u8; 65536];
            let mut idle = 0;
            while idle < 20 {
                match master.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        out.extend_from_slice(&buf[..n]);
                        idle = 0;
                    }
                    _ => {
                        idle += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
            out
        }

        /// A write bigger than the pty will hold, with nobody reading the other
        /// end, can't complete. It must fail, not answer `Ok` for the part that
        /// fitted and drop the rest, and the byte counter must match what
        /// actually reached the wire (gh #330).
        #[test]
        fn test_short_write_is_an_error_not_a_silent_drop() {
            let (mut master, slave_path) = create_pty_pair();
            let session = SerialSession::open(&slave_path, &SerialConfig::default()).unwrap();
            session.set_write_timeout(Duration::from_millis(300));

            let data: Vec<u8> = (0..4 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
            let result = session.write(&data);
            assert!(
                result.is_err(),
                "a write that could not complete answered {result:?}"
            );

            let wire = drain_master(&mut master);
            assert!(
                !wire.is_empty() && wire.len() < data.len(),
                "{}",
                wire.len()
            );
            assert_eq!(wire, data[..wire.len()], "what reached the wire");
            assert_eq!(session.status().bytes_sent, wire.len() as u64);

            // `write_all` names how much went out, so a caller can record it.
            let err = session.write_all(&data).unwrap_err();
            let more = drain_master(&mut master);
            assert_eq!(err.written, more.len());
            assert!(err.message.contains("timed out"), "{}", err.message);
            assert!(err
                .message
                .contains(&format!("of {} bytes sent", data.len())));
            session.close();
        }

        /// A write that has to wait longer than the port's 100 ms timeout for
        /// room, but less than the write timeout, delivers every byte.
        #[test]
        fn test_write_waits_past_the_port_timeout_for_room() {
            let (mut master, slave_path) = create_pty_pair();
            let session = SerialSession::open(&slave_path, &SerialConfig::default()).unwrap();

            let data: Vec<u8> = (0..1024 * 1024).map(|i| (i % 253) as u8).collect();
            let reader = std::thread::spawn(move || {
                // Leave the pty full for several port timeouts first.
                std::thread::sleep(Duration::from_millis(400));
                let mut got = Vec::new();
                let mut buf = [0u8; 65536];
                while got.len() < 1024 * 1024 {
                    let n = master.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                }
                got
            });

            assert_eq!(session.write(&data), Ok(data.len()));
            assert_eq!(reader.join().unwrap(), data);
            assert_eq!(session.status().bytes_sent, data.len() as u64);
            session.close();
        }

        /// The caller decides how long a held-back write waits, and learns how
        /// much is still waiting (gh #392).
        #[test]
        fn test_write_until_stops_when_told() {
            let (mut master, slave_path) = create_pty_pair();
            let session = SerialSession::open(&slave_path, &SerialConfig::default()).unwrap();
            let data = vec![0x55; 4 * 1024 * 1024];
            let mut waiting = usize::MAX;
            let started = Instant::now();
            let err = session
                .writer()
                .write_until(&data, &mut |left| {
                    waiting = left;
                    true
                })
                .unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(waiting >= data.len() - err.written);
            assert_eq!(err.written, drain_master(&mut master).len());
            session.close();
        }

        /// A transfer waits for flow control as long as it takes. Another send
        /// must still fail in time, not wait for the transfer (gh #392).
        #[test]
        fn test_a_send_does_not_wait_forever_for_another() {
            let (_master, slave_path) = create_pty_pair();
            let session = SerialSession::open(&slave_path, &SerialConfig::default()).unwrap();
            session.set_write_timeout(Duration::from_millis(300));
            let stop = Arc::new(AtomicBool::new(false));
            let (writer, stopped) = (session.writer(), stop.clone());
            let transfer = std::thread::spawn(move || {
                let data = vec![0x55; 4 * 1024 * 1024];
                writer.write_until(&data, &mut |_| stopped.load(Ordering::Relaxed))
            });
            std::thread::sleep(Duration::from_millis(200));

            let started = Instant::now();
            let err = session.write_all(b"AT\r").unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(err.message.contains("another send"), "{}", err.message);
            stop.store(true, Ordering::Relaxed);
            assert!(transfer.join().unwrap().is_err());
            session.close();
        }

        /// But it is not to blame for the wait, and still has its own time after it.
        #[test]
        fn test_a_send_that_waited_its_turn_has_all_its_time() {
            let (_master, slave_path) = create_pty_pair();
            let session = SerialSession::open(&slave_path, &SerialConfig::default()).unwrap();
            session.set_write_timeout(Duration::from_millis(500));
            let (locked, is_locked) = std::sync::mpsc::channel();
            let lock = session.writer().write_lock;
            let other = std::thread::spawn(move || {
                let _turn = lock.lock().unwrap();
                locked.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(300));
            });
            is_locked.recv().unwrap();

            let started = Instant::now();
            let err = session.write_all(&vec![0x55; 4 * 1024 * 1024]).unwrap_err();
            assert!(err.message.contains("timed out"), "{}", err.message);
            let took = started.elapsed();
            assert!(took >= Duration::from_millis(750), "{took:?}");
            other.join().unwrap();
            session.close();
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
