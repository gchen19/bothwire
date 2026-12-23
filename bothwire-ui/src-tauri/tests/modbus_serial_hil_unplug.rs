//! Tier-3.5 Modbus **USB unplug / reconnect** HIL test — covers
//! `docs/dev/ModbusTestMatrix.md` §7.1 (issue #76): the DUT USB-serial adapter is
//! power-cut mid-session via `uhubctl`, asserting (a) an in-flight request
//! returns a transport error promptly instead of hanging, and (b) after power
//! is restored and the adapter re-enumerates, a fresh client reconnects with
//! the same config and resumes I/O.
//!
//! The DUT FTDI sits on a `ppps`-capable hub, so `uhubctl` cuts just its port
//! while the server adapter stays up. Gated on three env vars in addition to
//! the usual bench ports — discover the hub location/port with `uhubctl`:
//!   BOTHWIRE_HIL_PORT_DUT=/dev/serial/by-id/usb-FTDI_..._<serial-1>-if00-port0 \
//!   BOTHWIRE_HIL_PORT_SERVER=/dev/serial/by-id/usb-FTDI_..._<serial-2>-if00-port0 \
//!   BOTHWIRE_HIL_UHUB_LOCATION=1-1.4 BOTHWIRE_HIL_UHUB_PORT=1 \
//!   BOTHWIRE_PYMODBUS_PYTHON=…/.venv-pymodbus/bin/python \
//!   cargo test --test modbus_serial_hil_unplug -- --ignored --test-threads 1
//!
//! Requires passwordless sudo for `uhubctl` (power control needs root).

mod common;

use std::time::{Duration, Instant};

use app_lib::modbus::client::ModbusClientError;
use common::hil::{
    rtu_client, uhub_target, usb_power, wait_for_device, LineParams, SerialServer, UNIT,
};

/// Collect raw u16 values from a register read.
fn raws(regs: Vec<app_lib::modbus::client::RegisterValue>) -> Vec<u16> {
    regs.into_iter().map(|r| r.raw_value).collect()
}

/// Skip unless both the bench ports *and* the uhubctl target are configured.
macro_rules! unplug_setup_or_skip {
    () => {{
        let (dut, srv, bus) = hil_ports_or_skip!();
        match uhub_target() {
            Some((hub, port)) => (dut, srv, bus, hub, port),
            None => {
                eprintln!(
                    "SKIP: set BOTHWIRE_HIL_UHUB_LOCATION and BOTHWIRE_HIL_UHUB_PORT \
                     (the DUT's ppps hub location + port; find with `uhubctl`)"
                );
                return;
            }
        }
    }};
}

#[test]
#[ignore]
fn usb_unplug_midsession_then_reconnect() {
    let (dut, srv, _bus, hub, port) = unplug_setup_or_skip!();

    // The server adapter (on a different hub) stays powered the whole time.
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());

    // Make sure we start powered on, even if a prior aborted run left it off.
    usb_power(&hub, port, true).expect("power on DUT (pre-test)");
    assert!(
        wait_for_device(&dut, true, Duration::from_secs(15)),
        "DUT not present at test start"
    );
    std::thread::sleep(Duration::from_millis(500));

    let client = rtu_client(&dut, LineParams::default());

    // --- Baseline: a normal read works before the unplug. -----------------
    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("baseline read before unplug");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);

    // --- Unplug: cut power to just the DUT port. --------------------------
    usb_power(&hub, port, false).expect("power off DUT");
    assert!(
        wait_for_device(&dut, false, Duration::from_secs(5)),
        "DUT did not disconnect after power off"
    );

    // (a) A request against the now-dead port must return a transport error
    //     promptly — not hang. The write to the vanished fd fails fast.
    let start = Instant::now();
    let err = client
        .read_holding_registers(UNIT, 0, 5)
        .expect_err("request after unplug must error, not hang");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "request after unplug must not hang (took {elapsed:?})"
    );
    assert!(
        matches!(err, ModbusClientError::Transport(_)),
        "expected a transport-level disconnect error, got {err:?}"
    );

    // Drop the stale client so its fd releases the (defunct) port before the
    // adapter re-enumerates — avoids an exclusive-open clash if the kernel
    // reuses the same ttyUSB node.
    drop(client);

    // --- Replug: restore power and wait for re-enumeration. ---------------
    usb_power(&hub, port, true).expect("power on DUT");
    assert!(
        wait_for_device(&dut, true, Duration::from_secs(15)),
        "DUT did not re-enumerate after power on"
    );
    // Let udev finish applying permissions to the new node.
    std::thread::sleep(Duration::from_millis(500));

    // (b) Reconnect with the same config and confirm I/O resumes.
    let client2 = rtu_client(&dut, LineParams::default());
    let regs = client2
        .read_holding_registers(UNIT, 0, 5)
        .expect("read after reconnect");
    assert_eq!(raws(regs), vec![100, 200, 300, 400, 500]);
}
