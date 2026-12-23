//! Tier-3.5 Modbus **ASCII** HIL suite — Bothwire's `ModbusClient` against a
//! pymodbus serial ASCII server over a real two-adapter RS485 bus.
//!
//! This exercises `src/modbus/ascii_transport.rs` (the `:` start marker, the
//! hex-nibble byte encoding, the LRC checksum, and the CR+LF frame terminator)
//! over the real RS485 wire — a path today only covered by PTY loopback (Tier 2).
//! It mirrors the RTU HIL suite (`modbus_serial_hil_rtu.rs`) one-for-one so the
//! two framings are validated identically on hardware.
//!
//! All tests are `#[ignore]` and skip cleanly unless `BOTHWIRE_HIL_PORT_DUT` /
//! `BOTHWIRE_HIL_PORT_SERVER` are set. Run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_ascii -- --ignored --test-threads 1

mod common;

use app_lib::modbus::client::ModbusClientError;
use app_lib::modbus::transport::ModbusException;
use common::hil::{ascii_client, LineParams, SerialServer, UNIT};

/// Collect raw u16 values from a register read.
fn raws(regs: Vec<app_lib::modbus::client::RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

#[test]
#[ignore]
fn fc03_read_holding_registers() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_ascii(&srv, LineParams::default());
    let client = ascii_client(&dut, LineParams::default());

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
fn fc06_write_single_register_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_ascii(&srv, LineParams::default());
    let client = ascii_client(&dut, LineParams::default());

    client
        .write_single_register(UNIT, 20, 0xBEEF)
        .expect("FC06 write");
    let back = client
        .read_holding_registers(UNIT, 20, 1)
        .expect("FC03 read-back");
    assert_eq!(raws(back), vec![0xBEEF]);
}

#[test]
#[ignore]
fn fc10_write_multiple_registers_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_ascii(&srv, LineParams::default());
    let client = ascii_client(&dut, LineParams::default());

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
fn illegal_address_returns_typed_exception_then_recovers() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let _server = SerialServer::spawn_ascii(&srv, LineParams::default());
    let client = ascii_client(&dut, LineParams::default());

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

#[test]
#[ignore]
fn fc03_at_7e1_line_params() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // Modbus ASCII is hex-nibble text, classically carried at 7E1 — exercise the
    // 7-data-bit + even-parity line params end-to-end (matrix §1.2). 8-bit ASCII
    // is covered by the default-params tests above.
    let params = LineParams {
        baud: 9600,
        parity: 'E',
        stop_bits: 1,
        data_bits: 7,
    };
    let _server = SerialServer::spawn_ascii(&srv, params);
    let client = ascii_client(&dut, params);

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .unwrap_or_else(|e| panic!("FC03 at 7E1 failed: {:?}", e));
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}
