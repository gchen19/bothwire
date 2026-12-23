//! Tier-3.5 Modbus **RTU** HIL suite — Bothwire's `ModbusClient` against a
//! pymodbus serial RTU server over a real two-adapter RS485 bus.
//!
//! Covers the M-priority function codes from `docs/dev/ModbusTestMatrix.md` §2 plus
//! the illegal-address exception (§3) and recovery (§12). Mirrors the
//! assertions in `tests/modbus_integration.rs` but over the real serial wire.
//!
//! All tests are `#[ignore]` and skip cleanly unless `BOTHWIRE_HIL_PORT_DUT` /
//! `BOTHWIRE_HIL_PORT_SERVER` are set. Run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_rtu -- --ignored --test-threads 1

mod common;

use std::time::{Duration, Instant};

use app_lib::modbus::client::ModbusClientError;
use app_lib::modbus::transport::ModbusException;
use common::hil::{rtu_client, LineParams, SerialServer, UNIT};

/// Collect raw u16 values from a register read.
fn raws(regs: Vec<app_lib::modbus::client::RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

#[test]
#[ignore]
fn fc03_read_holding_registers() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let regs = client.read_holding_registers(UNIT, 0, 5).expect("FC03");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);

    // qty=1 (smallest valid frame).
    let one = client
        .read_holding_registers(UNIT, 1, 1)
        .expect("FC03 qty=1");
    assert_eq!(raws(one), vec![200]);
}

#[test]
#[ignore]
fn fc04_read_input_registers() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let regs = client.read_input_registers(UNIT, 0, 5).expect("FC04");
    assert_eq!(raws(regs), vec![11, 22, 33, 44, 55]);
}

#[test]
#[ignore]
fn fc01_read_coils_bit_boundaries() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    // Seeded: coils @0..4 = [T,F,T,F,T], rest false.
    assert_eq!(
        client.read_coils(UNIT, 0, 5).expect("FC01 qty=5"),
        vec![true, false, true, false, true]
    );
    // qty=8 -> exactly one packed byte; qty=9 -> two bytes (7 unused bits).
    assert_eq!(client.read_coils(UNIT, 0, 8).expect("FC01 qty=8").len(), 8);
    assert_eq!(client.read_coils(UNIT, 0, 9).expect("FC01 qty=9").len(), 9);
    assert_eq!(
        client.read_coils(UNIT, 0, 16).expect("FC01 qty=16").len(),
        16
    );
}

#[test]
#[ignore]
fn fc02_read_discrete_inputs() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    // Seeded: discrete inputs @0..5 = [F,T,F,T,F,T].
    assert_eq!(
        client.read_discrete_inputs(UNIT, 0, 6).expect("FC02"),
        vec![false, true, false, true, false, true]
    );
}

#[test]
#[ignore]
fn fc06_write_single_register_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    client
        .write_single_register(UNIT, 20, 0xBEEF)
        .expect("FC06 write");
    let back = client
        .read_holding_registers(UNIT, 20, 1)
        .expect("FC03 read-back");
    assert_eq!(raws(back), vec![0xBEEF]);
}

// Broadcast (unit 0) write must return promptly without waiting for a reply,
// and the write must actually land — confirmed by a targeted read at the real
// unit (matrix §10, issue #82).
#[test]
#[ignore]
fn broadcast_write_lands_and_does_not_wait() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    // A broadcast write returns without blocking on the (absent) response.
    // The default client timeout is well over a second, so a sub-300ms return
    // proves we didn't sit waiting for a reply.
    let start = Instant::now();
    client
        .write_single_register(0, 25, 0x1234)
        .expect("broadcast write should return Ok");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(300),
        "broadcast must not wait for a reply, took {elapsed:?}"
    );

    // The broadcast landed in the (single-context) server: read it back at the
    // real unit id.
    let back = client
        .read_holding_registers(UNIT, 25, 1)
        .expect("targeted read-back after broadcast");
    assert_eq!(raws(back), vec![0x1234]);
}

// Read function codes addressed to unit 0 are rejected by the client before
// anything is written to the wire (matrix §10, issue #82).
#[test]
#[ignore]
fn broadcast_read_is_rejected() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(0, 0, 1)
        .expect_err("broadcast read must be rejected");
    assert!(
        matches!(err, ModbusClientError::BroadcastReadRejected),
        "expected BroadcastReadRejected, got {err:?}"
    );

    // A normal read at the real unit still works afterward (nothing was left
    // on the wire by the rejected broadcast).
    client
        .read_holding_registers(UNIT, 0, 1)
        .expect("targeted read still works after a rejected broadcast");
}

#[test]
#[ignore]
fn fc10_write_multiple_registers_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let values = [1u16, 2, 3, 4, 5];
    client
        .write_multiple_registers(UNIT, 30, &values)
        .expect("FC10 write");
    let back = client
        .read_holding_registers(UNIT, 30, 5)
        .expect("FC03 read-back");
    assert_eq!(raws(back), values.to_vec());
}

#[test]
#[ignore]
fn fc05_write_single_coil_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    client
        .write_single_coil(UNIT, 50, true)
        .expect("FC05 write on");
    assert_eq!(
        client.read_coils(UNIT, 50, 1).expect("read-back"),
        vec![true]
    );
    client
        .write_single_coil(UNIT, 50, false)
        .expect("FC05 write off");
    assert_eq!(
        client.read_coils(UNIT, 50, 1).expect("read-back"),
        vec![false]
    );
}

#[test]
#[ignore]
fn fc0f_write_multiple_coils_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let pattern = [true, true, false, true, false, false, true, false, true];
    client
        .write_multiple_coils(UNIT, 60, &pattern)
        .expect("FC0F write");
    let back = client
        .read_coils(UNIT, 60, pattern.len() as u16)
        .expect("read-back");
    assert_eq!(back, pattern.to_vec());
}

#[test]
#[ignore]
fn illegal_address_returns_typed_exception_then_recovers() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    // Read far past the seeded 1000-register block -> Illegal Data Address (0x02).
    let err = client
        .read_holding_registers(UNIT, 0xFFF0, 16)
        .expect_err("should be a Modbus exception");
    match err {
        ModbusClientError::Exception(ModbusException { exception_code, .. }) => {
            assert_eq!(exception_code, 0x02, "expected Illegal Data Address");
        }
        other => panic!("expected typed Exception, got {:?}", other),
    }

    // §12 recovery: the very next clean request must succeed.
    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("recovery FC03");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}
