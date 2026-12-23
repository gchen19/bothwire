//! Tier-3.5 Modbus **wire-level sniffer** HIL suite (issue #77) — a third,
//! RX-only FTDI USB-RS485 adapter Y'd onto the same A+/B- pair captures what
//! was *physically transmitted*, independent of what Bothwire's `ModbusClient`
//! or the server *reported*. Because the bus is half-duplex, one tap sees the
//! request and the response interleaved.
//!
//! The HIL tests are `#[ignore]` and skip cleanly unless `BOTHWIRE_HIL_PORT_DUT`,
//! `BOTHWIRE_HIL_PORT_SERVER` **and** `BOTHWIRE_HIL_PORT_SNIFFER` are set, so the
//! suite is a no-op on the two-adapter bench. Run single-threaded (shared bus):
//!   cargo test --test modbus_serial_hil_sniffer -- --ignored --test-threads 1
//!
//! `sniffer_capture_works_on_pty` is NOT ignored — it validates the capture
//! helper against a PTY pair, so the helper itself is covered without hardware.

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use app_lib::decoders::modbus_rtu::ModbusRTUDecoder;
use app_lib::decoders::Direction;
use app_lib::modbus::client::ModbusClientError;
use app_lib::modbus::transport::ModbusTransportError;
use common::hil::{
    contains_subslice, find_python, fixture_path, rtu_client, rtu_frame, LineParams, SerialServer,
    SnifferCapture, UNIT,
};

/// How long the sniffer waits for a frame to show up in its capture. Generous:
/// covers server settle, client retry-free round-trip, and FTDI RX batching.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(3);

/// A hand-rolled fault server child, killed + reaped on drop.
/// Mirrors the `FaultServer` in `modbus_serial_hil_faults.rs`.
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

/// Expected FC03 request frame as it must appear on the wire.
fn fc03_request(unit: u8, addr: u16, qty: u16) -> Vec<u8> {
    rtu_frame(&[
        unit,
        0x03,
        (addr >> 8) as u8,
        addr as u8,
        (qty >> 8) as u8,
        qty as u8,
    ])
}

/// Expected FC03 response frame for the fixtures' seeded registers
/// (reg0=100, reg1=200, ..., reg4=500).
fn fc03_response(unit: u8, addr: u16, qty: u16) -> Vec<u8> {
    const SEEDED: [u16; 5] = [100, 200, 300, 400, 500];
    let mut body = vec![unit, 0x03, (qty * 2) as u8];
    for i in 0..qty {
        let value = SEEDED[(addr + i) as usize % SEEDED.len()];
        body.push((value >> 8) as u8);
        body.push(value as u8);
    }
    rtu_frame(&body)
}

/// The request PDU physically went out, and the response physically came back:
/// exact unit/fc/addr/qty + CRC bytes on the wire, not just a successful
/// client-side decode.
#[test]
#[ignore]
fn request_and_response_pdus_hit_the_wire() {
    let (dut, srv, sniffer, _bus) = hil_sniffer_or_skip!();
    let capture = SnifferCapture::start(&sniffer, LineParams::default());
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    let regs = client
        .read_holding_registers(UNIT, 0, 5)
        .expect("FC03 read over the sniffed bus");
    let raws: Vec<u16> = regs.into_iter().map(|r| r.raw_value).collect();
    assert_eq!(raws, vec![100, 200, 300, 400, 500]);

    let expected_request = fc03_request(UNIT, 0, 5);
    let expected_response = fc03_response(UNIT, 0, 5);
    assert!(
        capture.wait_for(&expected_request, CAPTURE_TIMEOUT),
        "request frame {:02X?} not seen on the wire; capture: {:02X?}",
        expected_request,
        capture.snapshot()
    );
    assert!(
        capture.wait_for(&expected_response, CAPTURE_TIMEOUT),
        "response frame {:02X?} not seen on the wire; capture: {:02X?}",
        expected_response,
        capture.snapshot()
    );
}

/// The `crc_bad` fault test's ground truth (the issue's example assertion):
/// the client reporting `CrcError` is only half the story — the sniffer
/// confirms the *corrupted* frame was what physically crossed the bus, and
/// that the well-formed frame never did.
#[test]
#[ignore]
fn corrupted_crc_frame_hits_the_wire() {
    let (dut, srv, sniffer, _bus) = hil_sniffer_or_skip!();
    let capture = SnifferCapture::start(&sniffer, LineParams::default());
    let _server = FaultServer::spawn(&srv, "crc_bad", 0);
    let client = rtu_client(&dut, LineParams::default());

    let err = client
        .read_holding_registers(UNIT, 0, 2)
        .expect_err("crc_bad should fail CRC validation");
    match err {
        ModbusClientError::Transport(ModbusTransportError::CrcError { .. }) => {}
        other => panic!("expected Transport(CrcError), got {:?}", other),
    }

    // fault_serial_server.py's crc_bad flips the last CRC byte with ^ 0xFF.
    let good_response = fc03_response(UNIT, 0, 2);
    let mut corrupted = good_response.clone();
    *corrupted.last_mut().unwrap() ^= 0xFF;

    assert!(
        capture.wait_for(&corrupted, CAPTURE_TIMEOUT),
        "corrupted frame {:02X?} not seen on the wire; capture: {:02X?}",
        corrupted,
        capture.snapshot()
    );
    let full = capture.stop();
    assert!(
        !contains_subslice(&full, &good_response),
        "well-formed response {:02X?} must NOT have been on the wire; capture: {:02X?}",
        good_response,
        full
    );
}

/// Bonus from the issue: the captured wire bytes round-trip through Bothwire's
/// passive RTU decoder — a real-HIL exercise of the decode path.
#[test]
#[ignore]
fn captured_frames_decode_with_passive_decoder() {
    let (dut, srv, sniffer, _bus) = hil_sniffer_or_skip!();
    let capture = SnifferCapture::start(&sniffer, LineParams::default());
    let _server = SerialServer::spawn_rtu(&srv, LineParams::default());
    let client = rtu_client(&dut, LineParams::default());

    client
        .read_holding_registers(UNIT, 0, 5)
        .expect("FC03 read over the sniffed bus");

    let request = fc03_request(UNIT, 0, 5);
    let response = fc03_response(UNIT, 0, 5);
    assert!(
        capture.wait_for(&response, CAPTURE_TIMEOUT),
        "exchange not fully captured: {:02X?}",
        capture.snapshot()
    );

    let decoder = ModbusRTUDecoder::new();
    let req_msgs = decoder.decode_immediate(&request, Direction::Tx);
    assert_eq!(req_msgs.len(), 1);
    assert!(req_msgs[0].summary.contains("Read Holding Registers"));
    assert!(req_msgs[0].summary.contains("Request"));
    assert!(!req_msgs[0].summary.contains("CRC ERROR"));

    let resp_msgs = decoder.decode_immediate(&response, Direction::Rx);
    assert_eq!(resp_msgs.len(), 1);
    assert!(resp_msgs[0].summary.contains("Response"));
    assert!(!resp_msgs[0].summary.contains("CRC ERROR"));
}

/// Software-only validation of `SnifferCapture` against a PTY pair — runs in
/// normal CI (not `#[ignore]`), so the helper's reader wiring, `wait_for`
/// polling, and `stop` teardown are covered without the bench.
#[cfg(target_os = "linux")]
#[test]
fn sniffer_capture_works_on_pty() {
    use std::ffi::CStr;
    use std::io::Write;
    use std::os::fd::FromRawFd;

    // Create a PTY pair; SnifferCapture opens the slave like a serial port.
    let (mut master, slave_path) = unsafe {
        let mut master_fd: libc::c_int = 0;
        let mut slave_fd: libc::c_int = 0;
        let mut name_buf = [0u8; 256];
        let ret = libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            name_buf.as_mut_ptr() as *mut libc::c_char,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert_eq!(ret, 0, "openpty failed");
        let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
            .to_str()
            .unwrap()
            .to_string();
        libc::close(slave_fd);
        (std::fs::File::from_raw_fd(master_fd), slave_name)
    };

    let capture = SnifferCapture::start(&slave_path, LineParams::baud(9600));

    // Two "frames" written with a gap, as a half-duplex exchange would appear.
    let request = rtu_frame(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x02]);
    let response = rtu_frame(&[0x01, 0x03, 0x04, 0x00, 0x64, 0x00, 0xC8]);
    master.write_all(&request).unwrap();
    master.flush().unwrap();
    assert!(
        capture.wait_for(&request, Duration::from_secs(2)),
        "request bytes did not reach the capture"
    );
    master.write_all(&response).unwrap();
    master.flush().unwrap();
    assert!(
        capture.wait_for(&response, Duration::from_secs(2)),
        "response bytes did not reach the capture"
    );

    let full = capture.stop();
    assert!(contains_subslice(&full, &request));
    assert!(contains_subslice(&full, &response));
    assert!(!contains_subslice(&full, &[0xDE, 0xAD, 0xBE, 0xEF]));
}
