//! Hardware-in-the-loop harness for the Modbus serial test suites ("Tier 3.5").
//!
//! These tests drive Bothwire's `ModbusClient` over a **real** USB-RS485 adapter
//! (the DUT) while a software Modbus server runs on a **second** USB-RS485
//! adapter wired onto the same physical bus (A+/A+, B-/B- shorted). Unlike the
//! PTY loopback (Tier 2) and pymodbus-over-TCP (Tier 3) suites, this exercises
//! real UART line parameters, RS485 direction control, and 3.5-char framing.
//!
//! ## Running
//!
//! Every HIL test is `#[ignore]` and is skipped (returns early) unless the two
//! port env vars are set. Because the two adapters share one bus, the suites
//! MUST run single-threaded:
//!
//! ```bash
//! # one-time: python venv with pymodbus + pyserial (see docs/dev/ModbusHIL-TwoFTDI.md)
//! python3 -m venv .venv-pymodbus
//! .venv-pymodbus/bin/pip install 'pymodbus>=3.7,<3.8' pyserial
//!
//! cd bothwire-ui/src-tauri
//! BOTHWIRE_HIL_PORT_DUT=/dev/serial/by-id/usb-FTDI_..._<serial-1>-if00-port0 \
//! BOTHWIRE_HIL_PORT_SERVER=/dev/serial/by-id/usb-FTDI_..._<serial-2>-if00-port0 \
//!   cargo test --test 'modbus_serial_hil_*' -- --ignored --test-threads 1
//! ```
//!
//! Use the stable `/dev/serial/by-id/...` paths — the `ttyUSBn` node numbers
//! are not stable across replug.

#![allow(dead_code)] // each suite uses a different subset of the helpers

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_lib::modbus::ascii_transport::SerialASCIITransport;
use app_lib::modbus::client::{ModbusClient, TransportKind};
use app_lib::modbus::transport::SerialRTUTransport;
use app_lib::serial::{SerialConfig, SerialSession};

/// The DUT and server serial device paths, or `None` if the env vars are unset.
///
/// `BOTHWIRE_HIL_PORT_DUT` is the adapter Bothwire's client drives;
/// `BOTHWIRE_HIL_PORT_SERVER` is the adapter the pymodbus/fault server drives.
pub fn hil_ports() -> Option<(String, String)> {
    let dut = std::env::var("BOTHWIRE_HIL_PORT_DUT")
        .ok()
        .filter(|s| !s.is_empty())?;
    let srv = std::env::var("BOTHWIRE_HIL_PORT_SERVER")
        .ok()
        .filter(|s| !s.is_empty())?;
    Some((dut, srv))
}

/// Skip-guard macro: at the top of every `#[ignore]` HIL test, bind the ports
/// (and a bus lock) or `return` early when the bench isn't attached.
///
/// Returns a `(dut: String, srv: String, _bus: BusGuard)` tuple. Bind the third
/// element (`let (dut, srv, _bus) = hil_ports_or_skip!();`) and keep it alive for
/// the whole test — it is a cross-process lock that serializes access to the one
/// physical RS485 bus. This matters because `cargo test` runs the four
/// `modbus_serial_hil_*` test *binaries* in parallel, and `--test-threads 1`
/// only serializes tests *within* a binary, not across binaries.
#[macro_export]
macro_rules! hil_ports_or_skip {
    () => {{
        match $crate::common::hil::hil_ports() {
            Some((dut, srv)) => {
                let bus = $crate::common::hil::bus_lock();
                (dut, srv, bus)
            }
            None => {
                eprintln!(
                    "SKIP: set BOTHWIRE_HIL_PORT_DUT and BOTHWIRE_HIL_PORT_SERVER to run HIL tests"
                );
                return;
            }
        }
    }};
}

/// The RX-only sniffer serial device path, or `None` if the env var is unset.
///
/// `BOTHWIRE_HIL_PORT_SNIFFER` is the third FTDI adapter Y'd onto the same
/// A+/B- pair with its driver never asserted — the harness never writes to it,
/// so it is a high-impedance stub that observes both directions of the
/// half-duplex bus (issue #77).
pub fn hil_sniffer_port() -> Option<String> {
    std::env::var("BOTHWIRE_HIL_PORT_SNIFFER")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Skip-guard macro for wire-level sniffer tests: like `hil_ports_or_skip!`,
/// but additionally requires `BOTHWIRE_HIL_PORT_SNIFFER`. Returns
/// `(dut, srv, sniffer, _bus)` or returns early when the three-adapter bench
/// isn't attached, so the sniffer suite skips clean on the two-adapter bench.
#[macro_export]
macro_rules! hil_sniffer_or_skip {
    () => {{
        match (
            $crate::common::hil::hil_ports(),
            $crate::common::hil::hil_sniffer_port(),
        ) {
            (Some((dut, srv)), Some(sniffer)) => {
                let bus = $crate::common::hil::bus_lock();
                (dut, srv, sniffer, bus)
            }
            _ => {
                eprintln!(
                    "SKIP: set BOTHWIRE_HIL_PORT_DUT, BOTHWIRE_HIL_PORT_SERVER and \
                     BOTHWIRE_HIL_PORT_SNIFFER to run sniffer HIL tests"
                );
                return;
            }
        }
    }};
}

/// Cross-process advisory lock over the shared RS485 bus, released on drop.
pub struct BusGuard {
    _file: File,
}

/// Acquire the exclusive bus lock (blocking). Held until the returned guard
/// drops at the end of the test, so only one HIL test process drives the bus at
/// a time even when cargo launches the suites concurrently.
pub fn bus_lock() -> BusGuard {
    let path = std::env::temp_dir().join("bothwire-modbus-hil-bus.lock");
    let file = File::create(&path)
        .unwrap_or_else(|e| panic!("cannot create bus lockfile {}: {}", path.display(), e));
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // flock is associated with the open file description and released when it
        // closes; LOCK_EX blocks until any other holder releases.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        assert_eq!(rc, 0, "flock(LOCK_EX) failed on {}", path.display());
    }
    // On non-Unix (Windows CI) the HIL bench never runs — the RS485 bus is
    // attached to the Unix host — so the cross-process lock is a no-op here and
    // only needs to compile for `clippy --all-targets`. A real Windows
    // implementation would lock the handle via LockFileEx.
    BusGuard { _file: file }
}

/// Locate the Python interpreter that has pymodbus + pyserial installed.
/// Mirrors `tests/modbus_integration.rs::find_python`.
pub fn find_python() -> String {
    if let Ok(p) = std::env::var("BOTHWIRE_PYMODBUS_PYTHON") {
        if !p.is_empty() {
            return p;
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cur = manifest_dir.as_path();
    while let Some(parent) = cur.parent() {
        let candidate = parent.join(".venv-pymodbus/bin/python");
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
        cur = parent;
    }
    "python3".to_string()
}

/// Path to a fixture under `tests/fixtures/`.
pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

// =========================================================================
// uhubctl per-port USB power control (issue #76)
// =========================================================================
//
// The DUT FTDI adapter sits on a `ppps`-capable hub, so `uhubctl` can cut and
// restore power to just its port — a clean, repeatable USB unplug/replug for
// the auto-reconnect test. Power control needs root, so we shell out to
// `sudo -n uhubctl`; on a bench without passwordless sudo the command fails
// fast (no hang) and the test surfaces a clear error.

/// The DUT hub location + port for uhubctl, from `BOTHWIRE_HIL_UHUB_LOCATION`
/// (e.g. `1-1.4`) and `BOTHWIRE_HIL_UHUB_PORT` (e.g. `1`). `None` (either unset)
/// means the unplug test should skip — discover the values with `uhubctl`.
pub fn uhub_target() -> Option<(String, u16)> {
    let loc = std::env::var("BOTHWIRE_HIL_UHUB_LOCATION")
        .ok()
        .filter(|s| !s.is_empty())?;
    let port = std::env::var("BOTHWIRE_HIL_UHUB_PORT")
        .ok()
        .filter(|s| !s.is_empty())?
        .parse::<u16>()
        .ok()?;
    Some((loc, port))
}

/// Power a single hub port on or off via `sudo -n uhubctl`.
pub fn usb_power(location: &str, port: u16, on: bool) -> Result<(), String> {
    let action = if on { "on" } else { "off" };
    let output = Command::new("sudo")
        .args(["-n", "uhubctl", "-l", location, "-p", &port.to_string()])
        .args(["-a", action])
        .output()
        .map_err(|e| format!("failed to run `sudo -n uhubctl`: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "uhubctl power {action} on {location} port {port} failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

/// Poll until the device path exists (`present`) or vanishes (`!present`),
/// up to `timeout`. Returns whether the desired state was reached.
pub fn wait_for_device(path: &str, present: bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if std::path::Path::new(path).exists() == present {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::path::Path::new(path).exists() == present
}

/// Serial line parameters shared by the server fixture and the DUT client so
/// both ends agree on framing.
#[derive(Debug, Clone, Copy)]
pub struct LineParams {
    pub baud: u32,
    /// 'N', 'E', or 'O'.
    pub parity: char,
    pub stop_bits: u8,
    pub data_bits: u8,
}

impl Default for LineParams {
    fn default() -> Self {
        Self {
            baud: 9600,
            parity: 'N',
            stop_bits: 1,
            data_bits: 8,
        }
    }
}

impl LineParams {
    pub fn baud(baud: u32) -> Self {
        Self {
            baud,
            ..Default::default()
        }
    }

    fn parity_word(&self) -> &'static str {
        match self.parity {
            'E' | 'e' => "even",
            'O' | 'o' => "odd",
            _ => "none",
        }
    }

    fn serial_config(&self) -> SerialConfig {
        SerialConfig {
            baud_rate: self.baud,
            data_bits: self.data_bits,
            stop_bits: self.stop_bits,
            parity: self.parity_word().into(),
            flow_control: "none".into(),
        }
    }
}

/// A pymodbus serial server child, killed + reaped on drop.
///
/// Spawns `tests/fixtures/pymodbus_serial_server.py` on the *server* adapter,
/// waits for its `READY` line, then settles briefly so the port is actually
/// serving before the first request.
pub struct SerialServer {
    child: Child,
}

impl SerialServer {
    pub fn spawn_rtu(server_port: &str, params: LineParams) -> Self {
        Self::spawn(server_port, params, "rtu")
    }

    pub fn spawn_ascii(server_port: &str, params: LineParams) -> Self {
        Self::spawn(server_port, params, "ascii")
    }

    // Child is owned here and killed+waited in Drop; clippy can't see that.
    #[allow(clippy::zombie_processes)]
    fn spawn(server_port: &str, params: LineParams, framer: &str) -> Self {
        let python = find_python();
        let fixture = fixture_path("pymodbus_serial_server.py");
        assert!(fixture.exists(), "fixture missing at {}", fixture.display());

        let mut child = Command::new(&python)
            .arg(&fixture)
            .args(["--port", server_port])
            .args(["--baud", &params.baud.to_string()])
            .args(["--parity", &params.parity.to_uppercase().to_string()])
            .args(["--stopbits", &params.stop_bits.to_string()])
            .args(["--bytesize", &params.data_bits.to_string()])
            .args(["--framer", framer])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| {
                panic!(
                    "failed to spawn pymodbus serial server via {:?}: {} — is pymodbus \
                     installed? See tests/common/hil.rs module docs.",
                    python, e
                )
            });

        let stdout = child.stdout.take().expect("child stdout missing");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("failed to read READY from server stdout");
        assert!(
            line.trim() == "READY",
            "unexpected server stdout: {:?} (pymodbus/pyserial installed?)",
            line
        );
        // Small settle: pymodbus opens the tty just after printing READY.
        std::thread::sleep(Duration::from_millis(300));

        Self { child }
    }
}

impl Drop for SerialServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Let the OS release the tty before the next test reopens it.
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Open a `SerialSession` on the DUT port with the given line parameters.
///
/// Retries briefly on "busy"/exclusive-lock errors: the OS can lag releasing the
/// FTDI port for a few ms after the previous test's session closed.
pub fn open_dut_session(dut_port: &str, params: LineParams) -> Arc<SerialSession> {
    let cfg = params.serial_config();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match SerialSession::open(dut_port, &cfg) {
            Ok(session) => return Arc::new(session),
            Err(e) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
                let _ = e;
            }
            Err(e) => panic!("failed to open DUT port {}: {}", dut_port, e),
        }
    }
}

/// RTU end-of-frame silence window for the HIL bench.
///
/// The product default is 5 ms (~3.5 char times at 9600). That is too tight on
/// a real USB-RS485 adapter: FTDI chips default to a **16 ms latency timer**
/// that batches received bytes into bursts up to 16 ms apart, so a 5 ms window
/// can fire *inside* a frame and yield `FrameTooShort`/`CrcError`. We widen the
/// window past that worst-case latency (and scale it for very low baud, where
/// 3.5 char times alone exceeds 16 ms) so the suite is reliable without needing
/// root to lower `/sys/.../latency_timer`. The CI bench lowers the latency timer
/// too (see docs/dev/ModbusHIL-TwoFTDI.md), but the tests do not depend on it.
fn rtu_framing_delay(baud: u32) -> Duration {
    const FTDI_LATENCY_MARGIN_MS: u64 = 20; // > 16 ms worst-case FTDI latency
    let char_time_ms = 11_000u64 / baud.max(1) as u64; // 11 bits per char
    Duration::from_millis(FTDI_LATENCY_MARGIN_MS.max(4 * char_time_ms))
}

/// Build a connected RTU `ModbusClient` on the DUT port.
pub fn rtu_client(dut_port: &str, params: LineParams) -> Arc<ModbusClient> {
    let session = open_dut_session(dut_port, params);
    let transport = SerialRTUTransport::new(session, rtu_framing_delay(params.baud));
    let c = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
    c.set_timeout(Duration::from_millis(1500));
    c.set_retries(0);
    c
}

/// Build a connected ASCII `ModbusClient` on the DUT port.
pub fn ascii_client(dut_port: &str, params: LineParams) -> Arc<ModbusClient> {
    let session = open_dut_session(dut_port, params);
    let transport = SerialASCIITransport::new(session);
    let c = ModbusClient::new(Box::new(transport), TransportKind::Ascii);
    c.set_timeout(Duration::from_millis(1500));
    c.set_retries(0);
    c
}

/// Unit id the fixtures respond to (`single=True` ignores it, but we set 1).
pub const UNIT: u8 = 1;

// =========================================================================
// RX-only bus sniffer (issue #77)
// =========================================================================
//
// The third FTDI adapter taps the half-duplex A+/B- pair as a passive stub, so
// one capture sees requests *and* responses interleaved. It gives byte/CRC
// ground truth ("what was physically on the wire"), decoupled from what the
// client under test *reported* — but not timing fidelity: the FTDI latency
// timer batches RX, so inter-frame gaps cannot be asserted here.

/// Passive capture of every byte crossing the RS485 bus.
///
/// Opens the sniffer port and accumulates RX on a background reader. The
/// struct exposes no write path on purpose — the sniffer must never drive the
/// bus, otherwise it stops being invisible to the DUT and server.
pub struct SnifferCapture {
    session: Arc<SerialSession>,
    captured: Arc<Mutex<Vec<u8>>>,
}

impl SnifferCapture {
    /// Open the sniffer port with the same line parameters as the bus under
    /// test and start capturing. Call *before* spawning the server / issuing
    /// the request so the whole exchange is observed.
    pub fn start(sniffer_port: &str, params: LineParams) -> Self {
        // Reuse the DUT open helper: same config mapping + busy-retry.
        let session = open_dut_session(sniffer_port, params);
        let captured = Arc::new(Mutex::new(Vec::new()));
        let sink = captured.clone();
        session.start_reader(move |data| {
            sink.lock().unwrap().extend_from_slice(data);
        });
        Self { session, captured }
    }

    /// Snapshot of everything captured so far.
    pub fn snapshot(&self) -> Vec<u8> {
        self.captured.lock().unwrap().clone()
    }

    /// Poll until `needle` appears in the capture (as a contiguous byte run)
    /// or `timeout` elapses. Returns whether it was seen. Polling (rather than
    /// a one-shot sleep) keeps the common case fast while riding out the FTDI
    /// latency-timer batching.
    pub fn wait_for(&self, needle: &[u8], timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if contains_subslice(&self.snapshot(), needle) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Stop capturing and return the full capture.
    pub fn stop(self) -> Vec<u8> {
        self.session.close();
        let bytes = self.captured.lock().unwrap().clone();
        bytes
    }
}

impl Drop for SnifferCapture {
    fn drop(&mut self) {
        self.session.close();
    }
}

/// True if `haystack` contains `needle` as a contiguous subslice.
pub fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Build a complete RTU frame: `body` + CRC16 (lo, hi) — the exact byte string
/// expected on the wire.
pub fn rtu_frame(body: &[u8]) -> Vec<u8> {
    let crc = app_lib::decoders::modbus_pdu::crc16(body);
    let mut frame = body.to_vec();
    frame.push((crc & 0xFF) as u8);
    frame.push((crc >> 8) as u8);
    frame
}
