//! Tier-3.5 Modbus **RTU fault-injection** HIL suite — Bothwire's `ModbusClient`
//! against a hand-rolled pyserial fault server over a real two-adapter RS485 bus.
//!
//! Covers the fault rows of `docs/dev/ModbusTestMatrix.md` §3/§4/§5/§12: CRC errors,
//! truncated frames, response timeouts, typed server exceptions, and recovery to
//! a clean server. The faults are injected by `tests/fixtures/fault_serial_server.py`
//! (NOT pymodbus, which only emits well-formed frames).
//!
//! All tests are `#[ignore]` and skip cleanly unless `BOTHWIRE_HIL_PORT_DUT` /
//! `BOTHWIRE_HIL_PORT_SERVER` are set. Run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_faults -- --ignored --test-threads 1

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use app_lib::modbus::client::ModbusClientError;
use app_lib::modbus::transport::{ModbusException, ModbusTransportError};
use common::hil::{find_python, fixture_path, rtu_client, LineParams, SerialServer, UNIT};

/// Collect raw u16 values from a register read.
fn raws(regs: Vec<app_lib::modbus::client::RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

/// A hand-rolled fault server child, killed + reaped on drop.
///
/// Mirrors `common::hil::SerialServer` but spawns `fault_serial_server.py` with
/// a per-test `--fault` / `--fault-arg` so each test can inject a different
/// corruption against the same known-good FC03 baseline.
struct FaultServer {
    child: Child,
}

impl FaultServer {
    // Child is owned here and killed+waited in Drop; clippy can't see that.
    #[allow(clippy::zombie_processes)]
    fn spawn(server_port: &str, fault: &str, fault_arg: i64) -> Self {
        let python = find_python();
        let fixture = fixture_path("fault_serial_server.py");
        assert!(fixture.exists(), "fixture missing at {}", fixture.display());

        let params = LineParams::default();
        let mut child = Command::new(&python)
            .arg(&fixture)
            .args(["--port", server_port])
            .args(["--baud", &params.baud.to_string()])
            .args(["--parity", &params.parity.to_uppercase().to_string()])
            .args(["--stopbits", &params.stop_bits.to_string()])
            .args(["--bytesize", &params.data_bits.to_string()])
            .args(["--fault", fault])
            .args(["--fault-arg", &fault_arg.to_string()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| {
                panic!(
                    "failed to spawn fault serial server via {:?}: {} — is pyserial \
                     installed? See tests/common/hil.rs module docs.",
                    python, e
                )
            });

        let stdout = child.stdout.take().expect("child stdout missing");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("failed to read READY from fault server stdout");
        assert!(
            line.trim() == "READY",
            "unexpected fault server stdout: {:?} (pyserial installed?)",
            line
        );
        // Small settle: the port is open just after printing READY.
        std::thread::sleep(Duration::from_millis(300));

        Self { child }
    }
}

impl Drop for FaultServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Let the OS release the tty before the next test reopens it.
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
#[ignore]
fn crc_bad_surfaces_as_crc_error() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = FaultServer::spawn(&srv, "crc_bad", 0);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("crc_bad should fail CRC validation");
    match err {
        ModbusClientError::Transport(ModbusTransportError::CrcError { .. }) => {}
        other => panic!("expected Transport(CrcError), got {:?}", other),
    }
}

#[test]
#[ignore]
fn truncated_frame_errors() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = FaultServer::spawn(&srv, "truncate", 3);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("truncated frame should error");
    // Truncation can manifest as CRC failure, a short frame, or a timeout
    // depending on exactly where the cut lands relative to the framing gap.
    match err {
        ModbusClientError::Transport(ModbusTransportError::CrcError { .. })
        | ModbusClientError::Transport(ModbusTransportError::Timeout)
        | ModbusClientError::Transport(ModbusTransportError::FrameTooShort(_)) => {}
        other => panic!(
            "expected Transport(CrcError|Timeout|FrameTooShort), got {:?}",
            other
        ),
    }
}

#[test]
#[ignore]
fn no_response_times_out() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = FaultServer::spawn(&srv, "no_response", 0);
    let client = rtu_client(&dut, LineParams::default());
    // Shorter timeout so the no-response path is fast.
    client.set_timeout(Duration::from_millis(400));

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("no_response should time out");
    match err {
        ModbusClientError::Transport(ModbusTransportError::Timeout) => {}
        other => panic!("expected Transport(Timeout), got {:?}", other),
    }
}

#[test]
#[ignore]
fn server_exception_surfaces_typed() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = FaultServer::spawn(&srv, "exception", 4);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("exception fault should surface a Modbus exception");
    match err {
        ModbusClientError::Exception(ModbusException { exception_code, .. }) => {
            assert_eq!(exception_code, 4, "expected Server Device Failure (0x04)");
        }
        other => panic!("expected typed Exception, got {:?}", other),
    }
}

#[test]
#[ignore]
fn recovers_after_crc_fault() {
    let (dut, srv, _bus) = hil_ports_or_skip!();

    // First: a CRC-faulting server produces a CrcError (ignored).
    {
        let _server = FaultServer::spawn(&srv, "crc_bad", 0);
        let client = rtu_client(&dut, LineParams::default());
        let err = client
            .read_holding_registers(UNIT, 0, 2)
            .expect_err("crc_bad should fail CRC validation");
        match err {
            ModbusClientError::Transport(ModbusTransportError::CrcError { .. }) => {}
            other => panic!("expected Transport(CrcError), got {:?}", other),
        }
    } // FaultServer dropped here: killed + tty released.

    // §12 recovery: a clean server + fresh client must succeed.
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());
    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("recovery FC03");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn wrong_unit_id_is_discarded_then_times_out() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server answers as unit (UNIT+1): a well-formed frame, valid CRC, but
    // addressed to the wrong unit. The transport must discard it and keep
    // waiting for *our* unit, ultimately timing out (matrix §6) — it must NOT
    // be mistaken for our answer just because the CRC checks out.
    let _server = FaultServer::spawn(&srv, "wrong_unit_id", 0);
    let client = rtu_client(&dut, LineParams::default());
    client.set_timeout(Duration::from_millis(500));

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("wrong-unit response must not be accepted as our answer");
    match err {
        ModbusClientError::Transport(ModbusTransportError::Timeout) => {}
        other => panic!("expected Transport(Timeout), got {:?}", other),
    }
}

#[test]
#[ignore]
fn duplicate_response_accepts_first_frame() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server emits the FC03 response twice back-to-back; both frames land in one
    // silence window as [frame][frame]. Length-aware framing must accept the
    // first valid frame and ignore the duplicate, rather than CRC-failing the
    // concatenation (matrix §6 / §4.1, issue #80).
    let _server = FaultServer::spawn(&srv, "double", 0);
    let client = rtu_client(&dut, LineParams::default());

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("duplicate response must accept the first frame, not CrcError");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn delay_within_timeout_succeeds() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server delays 200 ms before replying; the default client timeout (1500 ms)
    // comfortably covers it — the response must be accepted (matrix §5).
    let _server = FaultServer::spawn(&srv, "delay_ms", 200);
    let client = rtu_client(&dut, LineParams::default());

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("delayed-but-in-time response should succeed");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn delay_beyond_timeout_times_out() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server delays 800 ms; the client gives up at 300 ms → Timeout (matrix §5).
    let _server = FaultServer::spawn(&srv, "delay_ms", 800);
    let client = rtu_client(&dut, LineParams::default());
    client.set_timeout(Duration::from_millis(300));

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("response after the timeout should not be accepted");
    match err {
        ModbusClientError::Transport(ModbusTransportError::Timeout) => {}
        other => panic!("expected Transport(Timeout), got {:?}", other),
    }
}

#[test]
#[ignore]
fn exception_illegal_function_surfaces_typed() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server replies with exception code 0x01 (Illegal Function) (matrix §3).
    let _server = FaultServer::spawn(&srv, "exception", 1);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("exception fault should surface a Modbus exception");
    match err {
        ModbusClientError::Exception(ModbusException { exception_code, .. }) => {
            assert_eq!(exception_code, 0x01, "expected Illegal Function");
        }
        other => panic!("expected typed Exception, got {:?}", other),
    }
}

#[test]
#[ignore]
fn exception_illegal_data_value_surfaces_typed() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Server replies with exception code 0x03 (Illegal Data Value) (matrix §3).
    let _server = FaultServer::spawn(&srv, "exception", 3);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("exception fault should surface a Modbus exception");
    match err {
        ModbusClientError::Exception(ModbusException { exception_code, .. }) => {
            assert_eq!(exception_code, 0x03, "expected Illegal Data Value");
        }
        other => panic!("expected typed Exception, got {:?}", other),
    }
}
