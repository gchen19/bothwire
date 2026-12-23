//! Tier-3.5 Modbus **RTU baud/parity/stop-bit matrix + timing** HIL suite.
//!
//! Validates real UART line parameters and real inter-frame timing — the part
//! PTY loopback cannot exercise (matrix §1.1, §5 of `docs/dev/ModbusTestMatrix.md`).
//! Each test drives Bothwire's `ModbusClient` over a real USB-RS485 adapter (the
//! DUT) against a pymodbus serial RTU server on a second adapter sharing the
//! same bus, with both ends configured to the same `LineParams` so framing
//! agrees. The harness's `rtu_client` already widens the RTU frame-silence
//! window to be FTDI-latency-safe and scales it for low baud.
//!
//! All tests are `#[ignore]` and skip cleanly unless `BOTHWIRE_HIL_PORT_DUT` /
//! `BOTHWIRE_HIL_PORT_SERVER` are set. Run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_matrix -- --ignored --test-threads 1

mod common;

use app_lib::modbus::client::ModbusClientError;
use app_lib::modbus::transport::ModbusTransportError;
use common::hil::{rtu_client, LineParams, SerialServer, UNIT};

/// Collect raw u16 values from a register read.
fn raws(regs: Vec<app_lib::modbus::client::RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

#[test]
#[ignore]
fn baud_parity_grid() {
    let (dut, srv, _bus) = hil_ports_or_skip!();

    let grid: Vec<LineParams> = vec![
        LineParams {
            baud: 9600,
            parity: 'N',
            stop_bits: 1,
            data_bits: 8,
        },
        LineParams {
            baud: 9600,
            parity: 'E',
            stop_bits: 1,
            data_bits: 8,
        },
        LineParams {
            baud: 9600,
            parity: 'O',
            stop_bits: 1,
            data_bits: 8,
        },
        LineParams {
            baud: 19200,
            parity: 'N',
            stop_bits: 1,
            data_bits: 8,
        },
        LineParams {
            baud: 19200,
            parity: 'E',
            stop_bits: 1,
            data_bits: 8,
        },
        LineParams {
            baud: 115200,
            parity: 'N',
            stop_bits: 1,
            data_bits: 8,
        },
    ];

    for params in grid {
        // Inner scope: the previous iteration's `_server` must drop (releasing
        // the server tty) before the next baud reopens it.
        {
            let _server = SerialServer::spawn_rtu(&srv, params);
            let client = rtu_client(&dut, params);

            let regs = client
                .read_holding_registers(UNIT, 0, 5)
                .unwrap_or_else(|e| panic!("FC03 failed at {:?}: {:?}", params, e));
            assert_eq!(
                raws(regs),
                vec![100, 200, 300, 400, 500],
                "unexpected holding registers at {:?}",
                params
            );
        }
    }
}

#[test]
#[ignore]
fn stop_bits_two_at_9600() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    let params = LineParams {
        baud: 9600,
        parity: 'N',
        stop_bits: 2,
        data_bits: 8,
    };
    let _server = SerialServer::spawn_rtu(&srv, params);
    let client = rtu_client(&dut, params);

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .unwrap_or_else(|e| panic!("FC03 failed at {:?}: {:?}", params, e));
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn low_baud_1200_roundtrip() {
    let (dut, srv, _bus) = hil_ports_or_skip!();
    // 1200 baud stresses the 3.5-char inter-frame gap far more than 9600 — one
    // character is ~9 ms, so 3.5 chars (~32 ms) exceeds the FTDI 16 ms latency.
    // The harness's baud-scaled frame-silence window must still detect framing.
    let params = LineParams {
        baud: 1200,
        parity: 'N',
        stop_bits: 1,
        data_bits: 8,
    };
    let _server = SerialServer::spawn_rtu(&srv, params);
    let client = rtu_client(&dut, params);

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .unwrap_or_else(|e| panic!("FC03 failed at {:?}: {:?}", params, e));
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}

#[test]
#[ignore]
fn no_server_times_out() {
    let (dut, _srv, _bus) = hil_ports_or_skip!();

    // No server is spawned, so nothing answers on the bus. The real port must
    // surface a transport-level timeout (not hang) — proving the timeout path
    // on actual hardware. (pymodbus `single=True` answers any unit id, so a
    // unit-id mismatch can't be used to force a timeout; absence of a server
    // is the robust way.)
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 5)
        .expect_err("expected a timeout with no server on the bus");
    assert!(
        matches!(
            err,
            ModbusClientError::Transport(ModbusTransportError::Timeout)
        ),
        "expected Transport(Timeout), got {:?}",
        err
    );
}
