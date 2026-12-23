//! Tier-3 Modbus integration tests against a real `pymodbus` TCP server.
//!
//! These tests are opt-in and live outside the normal `cargo test` run because
//! they require a Python interpreter with `pymodbus` (≥3.7, <3.8) installed.
//! Later pymodbus 3.x releases rewrote the datastore layer and break the
//! server fixture — pin the version.
//!
//! # Running
//!
//! Create a venv (one-time, per-worktree), install pymodbus, then run with
//! `--ignored`:
//!
//! ```text
//! python3 -m venv .venv-pymodbus
//! .venv-pymodbus/bin/pip install 'pymodbus>=3.7,<3.8'
//! cd bothwire-ui/src-tauri
//! BOTHWIRE_PYMODBUS_PYTHON=../../.venv-pymodbus/bin/python \
//!     cargo test --test modbus_integration -- --ignored --test-threads 1
//! ```
//!
//! `--test-threads 1` is important: each test spawns its own pymodbus server
//! on a random port, but stdout-reading from the server subprocess races
//! with itself if tests run in parallel on the same fixture harness.
//!
//! If `BOTHWIRE_PYMODBUS_PYTHON` is unset, the test falls back to a sibling
//! `.venv-pymodbus/bin/python` relative to the repo root, then finally to
//! `python3` on PATH.
//!
//! # Why
//!
//! Our tier-1 and tier-2 tests are self-consistent: both sides of the wire
//! speak the same Rust code. If we encode a request and our parser misreads
//! it in exactly the same way, everything passes but a real server can't
//! talk to us. pymodbus catches that by being an independent implementation.

use app_lib::modbus::{
    client::{ModbusClient, TransportKind},
    server::{DataTable, ModbusTcpServer},
    tcp_transport::ModbusTCPTransport,
    tcp_tunnel_transport::ModbusTCPTunnelTransport,
};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Locate the Python interpreter that has pymodbus installed. Panics if
/// nothing plausible is found — the test is expected to have been invoked
/// with `--ignored` by someone who already set the environment up.
fn find_python() -> String {
    if let Ok(p) = std::env::var("BOTHWIRE_PYMODBUS_PYTHON") {
        if !p.is_empty() {
            return p;
        }
    }
    // Walk up from CARGO_MANIFEST_DIR looking for `.venv-pymodbus/bin/python`.
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cur = manifest_dir.as_path();
    while let Some(parent) = cur.parent() {
        let candidate = parent.join(".venv-pymodbus/bin/python");
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
        cur = parent;
    }
    // Last resort — pymodbus must be importable by the system python3.
    "python3".to_string()
}

/// Path to the pymodbus server fixture.
fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pymodbus_server.py")
}

/// Guard that kills the spawned server when dropped. Ensures a failing
/// assertion doesn't leave a pymodbus process holding the port.
struct ServerGuard {
    child: Child,
    pub port: u16,
}

impl ServerGuard {
    /// Spawn a Modbus TCP server (MBAP framing) on a free port.
    fn spawn() -> Self {
        Self::spawn_with_framer("socket")
    }

    /// Spawn a server with a specific wire framer. `framer="socket"` is
    /// standard Modbus TCP with MBAP; `framer="rtu"` is RTU-over-TCP (the
    /// TCP Tunnel wire format).
    // The child is owned by ServerGuard, whose Drop kills + waits it (see below);
    // clippy can't track that across the returned struct.
    #[allow(clippy::zombie_processes)]
    fn spawn_with_framer(framer: &str) -> Self {
        let python = find_python();
        let fixture = fixture_path();
        assert!(fixture.exists(), "fixture missing at {}", fixture.display());

        let mut child = Command::new(&python)
            .arg(&fixture)
            .arg("--port")
            .arg("0")
            .arg("--framer")
            .arg(framer)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| {
                panic!(
                    "failed to spawn pymodbus server via {:?}: {} — is pymodbus installed? \
                     See module-level docs in tests/modbus_integration.rs.",
                    python, e
                )
            });

        // Read the first line from stdout — `PORT=<n>\n`.
        let stdout = child.stdout.take().expect("child stdout missing");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("failed to read port from server stdout");
        let port: u16 = line
            .trim()
            .strip_prefix("PORT=")
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("unexpected server stdout: {:?}", line));

        // Wait until the port actually accepts connections (small race between
        // "PORT=" print and asyncio.run starting the listener).
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if std::net::TcpStream::connect_timeout(
                &format!("127.0.0.1:{}", port).parse().unwrap(),
                Duration::from_millis(100),
            )
            .is_ok()
            {
                return Self { child, port };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // Leak the child into kill-on-drop path and panic — something is wrong.
        let _ = child.kill();
        panic!("pymodbus server on port {} never became reachable", port);
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Build a connected `ModbusClient` talking to the spawned server.
fn client(port: u16) -> Arc<ModbusClient> {
    let transport = ModbusTCPTransport::new("127.0.0.1", port);
    transport
        .connect(Duration::from_secs(2))
        .expect("connect to pymodbus");
    let c = ModbusClient::new(Box::new(transport), TransportKind::Tcp);
    c.set_timeout(Duration::from_secs(2));
    c.set_retries(0);
    c
}

// Unit ID the server responds to (single=True means it ignores the unit ID,
// but we still set 1 for consistency).
const UNIT: u8 = 1;

#[test]
#[ignore]
fn fc03_read_holding_registers_matches_server_seed() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let regs = c
        .read_holding_registers(UNIT, 0, 5)
        .expect("read_holding_registers");
    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn fc04_read_input_registers_matches_server_seed() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let regs = c
        .read_input_registers(UNIT, 0, 5)
        .expect("read_input_registers");
    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, vec![11, 22, 33, 44, 55]);
}

#[test]
#[ignore]
fn fc01_read_coils_matches_server_seed() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let coils = c.read_coils(UNIT, 0, 5).expect("read_coils");
    assert_eq!(coils, vec![true, false, true, false, true]);
}

#[test]
#[ignore]
fn fc02_read_discrete_inputs_matches_server_seed() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let di = c
        .read_discrete_inputs(UNIT, 0, 6)
        .expect("read_discrete_inputs");
    assert_eq!(di, vec![false, true, false, true, false, true]);
}

#[test]
#[ignore]
fn fc06_write_single_register_is_visible_via_fc03() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    c.write_single_register(UNIT, 50, 0x4242)
        .expect("write_single_register");
    let regs = c
        .read_holding_registers(UNIT, 50, 1)
        .expect("read back after write");
    assert_eq!(regs[0].raw_value, 0x4242);
}

#[test]
#[ignore]
fn fc10_write_multiple_registers_is_visible_via_fc03() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let values = vec![0x0001, 0x0002, 0x0003, 0xFFFE];
    c.write_multiple_registers(UNIT, 100, &values)
        .expect("write_multiple_registers");
    let regs = c
        .read_holding_registers(UNIT, 100, 4)
        .expect("read back after write");
    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, values);
}

#[test]
#[ignore]
fn fc05_write_single_coil_is_visible_via_fc01() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    c.write_single_coil(UNIT, 60, true).expect("set coil");
    let bits = c.read_coils(UNIT, 60, 1).expect("read back");
    assert_eq!(bits, vec![true]);

    c.write_single_coil(UNIT, 60, false).expect("clear coil");
    let bits = c.read_coils(UNIT, 60, 1).expect("read back after clear");
    assert_eq!(bits, vec![false]);
}

#[test]
#[ignore]
fn fc0f_write_multiple_coils_is_visible_via_fc01() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    let pattern = vec![true, false, true, true, false, false, true, false];
    c.write_multiple_coils(UNIT, 200, &pattern)
        .expect("write_multiple_coils");
    let bits = c.read_coils(UNIT, 200, 8).expect("read back");
    assert_eq!(bits, pattern);
}

#[test]
#[ignore]
fn illegal_address_returns_exception() {
    let server = ServerGuard::spawn();
    let c = client(server.port);

    // Seeded data blocks are length 1000; asking past the end must produce
    // an Illegal Data Address exception (0x02), not a transport-level error.
    let result = c.read_holding_registers(UNIT, 9_999, 5);
    let err = result.expect_err("should have been an exception");
    let s = err.to_string();
    // The display format for exceptions varies slightly but always contains
    // "Illegal" for this exception code on either side. The client's
    // Exception error variant includes the FC name plus the human-readable
    // exception description.
    assert!(
        s.to_lowercase().contains("illegal") || s.contains("0x02"),
        "expected illegal-address exception, got: {}",
        s
    );
}

// ─── TCP Tunnel (RTU-over-TCP) ──────────────────────────────────────────────
//
// These tests spawn the fixture with `--framer rtu`, so the server speaks
// raw RTU frames over the TCP socket — no MBAP header, CRC16 like serial
// RTU. They validate that ModbusTCPTunnelTransport interops with a real
// third-party RTU-over-TCP endpoint the same way ModbusTCPTransport does
// for plain Modbus TCP.

/// Build a connected `ModbusClient` using the RTU-over-TCP transport.
fn tunnel_client(port: u16) -> Arc<ModbusClient> {
    let transport = ModbusTCPTunnelTransport::new("127.0.0.1", port);
    transport
        .connect(Duration::from_secs(2))
        .expect("connect to pymodbus RTU-over-TCP");
    // TcpTunnel carries RTU frames — TransportKind::Rtu matches the wire.
    let c = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
    c.set_timeout(Duration::from_secs(2));
    c.set_retries(0);
    c
}

#[test]
#[ignore]
fn tunnel_fc03_read_holding_registers_matches_server_seed() {
    let server = ServerGuard::spawn_with_framer("rtu");
    let c = tunnel_client(server.port);

    let regs = c
        .read_holding_registers(UNIT, 0, 5)
        .expect("tunnel read_holding_registers");
    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn tunnel_fc01_read_coils_matches_server_seed() {
    let server = ServerGuard::spawn_with_framer("rtu");
    let c = tunnel_client(server.port);

    let coils = c.read_coils(UNIT, 0, 5).expect("tunnel read_coils");
    assert_eq!(coils, vec![true, false, true, false, true]);
}

#[test]
#[ignore]
fn tunnel_fc06_write_single_register_roundtrip() {
    let server = ServerGuard::spawn_with_framer("rtu");
    let c = tunnel_client(server.port);

    c.write_single_register(UNIT, 42, 0xC0DE)
        .expect("tunnel write_single_register");
    let regs = c
        .read_holding_registers(UNIT, 42, 1)
        .expect("tunnel read back");
    assert_eq!(regs[0].raw_value, 0xC0DE);
}

#[test]
#[ignore]
fn tunnel_fc10_write_multiple_registers_roundtrip() {
    let server = ServerGuard::spawn_with_framer("rtu");
    let c = tunnel_client(server.port);

    let values = vec![0x0011, 0x0022, 0x0033, 0xCAFE];
    c.write_multiple_registers(UNIT, 50, &values)
        .expect("tunnel write_multiple_registers");
    let regs = c
        .read_holding_registers(UNIT, 50, 4)
        .expect("tunnel read back");
    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, values);
}

#[test]
#[ignore]
fn tunnel_illegal_address_returns_exception() {
    let server = ServerGuard::spawn_with_framer("rtu");
    let c = tunnel_client(server.port);

    let err = c
        .read_holding_registers(UNIT, 9_999, 5)
        .expect_err("out-of-range read must exception");
    let s = err.to_string();
    assert!(
        s.to_lowercase().contains("illegal") || s.contains("0x02"),
        "expected illegal-address exception, got: {}",
        s
    );
}

// ─── Server-side (our simulator exercised by pymodbus) ──────────────────────
//
// Inverse of the client-side tests: start our `ModbusTcpServer` in-process
// and drive it with the pymodbus AsyncModbusTcpClient fixture. Validates
// that our server speaks MBAP correctly from the wire perspective of a
// third-party client — the complement to the existing `ServerGuard` tests
// that use pymodbus's server.

fn pymodbus_client_fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pymodbus_client.py")
}

#[test]
#[ignore]
fn pymodbus_client_drives_our_server_full_suite() {
    let table = DataTable::new();
    // Pre-seed nothing — the fixture starts from zeros and writes values
    // to establish state, then reads them back. This exercises FC05, FC06,
    // FC0F, FC10 on the simulator side in the same run as FC01, FC03.
    let server = ModbusTcpServer::start("127.0.0.1:0", table, None).expect("start ModbusTcpServer");
    let addr = server.local_addr();

    let python = find_python();
    let fixture = pymodbus_client_fixture_path();
    assert!(fixture.exists(), "fixture missing at {}", fixture.display());

    let output = Command::new(&python)
        .arg(&fixture)
        .arg("--host")
        .arg(addr.ip().to_string())
        .arg("--port")
        .arg(addr.port().to_string())
        .output()
        .unwrap_or_else(|e| panic!("spawn pymodbus client fixture: {}", e));

    server.stop();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "pymodbus client fixture failed:\n--- stdout ---\n{}\n--- stderr ---\n{}",
        stdout,
        stderr,
    );
    // Sanity: the fixture prints "OK" on full pass.
    assert!(
        stdout.trim().ends_with("OK"),
        "expected trailing OK, got stdout {:?}",
        stdout
    );

    // The fixture runs ≥ 6 operations; counters should reflect that.
    assert!(
        server.request_count() >= 6,
        "expected ≥6 requests handled, got {}",
        server.request_count()
    );
}
