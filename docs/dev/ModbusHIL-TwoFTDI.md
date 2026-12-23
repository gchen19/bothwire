# Modbus tests on a real RS485 bus

These tests run Bothwire's Modbus client over a real RS485 wire. A second USB
adapter on the same bus answers as the server. They are the fourth layer in
[Testing the Modbus client](ModbusTesting.md).

You do not need this to contribute. The tests are marked `#[ignore]`, so
`cargo test` leaves them out, and each one skips itself when its ports are not set.

## Wiring

```
 computer ── USB ── adapter 1 (Bothwire's client) ──┐
                                                    ├── RS485:  A+ to A+,  B- to B-
 computer ── USB ── adapter 2 (pymodbus server) ────┘
```

Both adapters can be on the same computer.

### Parts

| Item | Qty | Notes |
|------|-----|-------|
| FTDI FT232R USB-to-RS485 adapter | 2 | One is the DUT, one is the server. |
| Jumper wire (A+ to A+) | 1 | Ties the two `A` lines together. |
| Jumper wire (B- to B-) | 1 | Ties the two `B` lines together. |

A short cable needs no termination resistors. The sniffer tests
[below](#listening-on-the-wire) need a third adapter of the same kind.

## Setup

### 1. pymodbus venv

Create a Python venv with pinned pymodbus + pyserial at the repo root:

```bash
python3 -m venv .venv-pymodbus
.venv-pymodbus/bin/pip install 'pymodbus>=3.7,<3.8' pyserial
```

The harness auto-discovers `.venv-pymodbus/bin/python` by walking up from the
crate dir, or you can point at it explicitly with `BOTHWIRE_PYMODBUS_PYTHON`.

### 2. Find the stable device paths

The `/dev/ttyUSBn` numbers are **not** stable across replug. Use the
USB-serial-number-based `/dev/serial/by-id/` paths instead:

```bash
ls -l /dev/serial/by-id/
```

The examples below write `<serial-1>` and `<serial-2>` for the serial numbers of
your two adapters.

### 3. (Optional, recommended) Lower the FTDI latency timer

FTDI chips default to a **16 ms latency timer** that batches received bytes into
bursts up to 16 ms apart. That breaks tight RTU framing if the frame-silence
window is too short. The harness already widens its window past this worst case
(see `rtu_framing_delay` in `bothwire-ui/src-tauri/tests/common/hil.rs`), so **the
tests pass without changing anything**.

For best wire fidelity you can try lowering the timer to 1 ms:

```bash
echo 1 | sudo tee /sys/bus/usb-serial/devices/ttyUSB*/latency_timer
```

This is optional. Some systems refuse the write even with `sudo`, and the tests
pass at the default of 16 ms.

## How to run

From `bothwire-ui/src-tauri`, with the three env vars set. The two adapters share
one bus, so the suites **must** run single-threaded:

```bash
cd bothwire-ui/src-tauri
BOTHWIRE_HIL_PORT_DUT=/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_<serial-1>-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_<serial-2>-if00-port0 \
BOTHWIRE_PYMODBUS_PYTHON="$PWD/../../.venv-pymodbus/bin/python" \
  cargo test --test 'modbus_serial_hil_*' -- --ignored --test-threads 1
```

Every HIL test is `#[ignore]`, so it never runs in the normal `cargo test`
sweep, and each test skips cleanly (prints a `SKIP:` notice and returns) if the
two port env vars are unset. `--test-threads 1` is mandatory: one shared physical
bus means tests cannot overlap.

## What the suites cover

The target glob `modbus_serial_hil_*` runs the suites below, each mapping onto
[ModbusTestMatrix.md](ModbusTestMatrix.md):

| Suite | Covers | Matrix sections |
|-------|--------|-----------------|
| `modbus_serial_hil_rtu` | RTU function codes (FC01/02/03/04/05/06/0F/10), illegal-address exception, recovery | §2 (FCs), §3 (exceptions), §12 (recovery) |
| `modbus_serial_hil_ascii` | Modbus ASCII framing (`:`…CRLF) and LRC over the real wire | §1.2 (ASCII line params), §4.2 (ASCII frame faults) |
| `modbus_serial_hil_matrix` | Baud / parity / stop-bit / timing matrix end-to-end | §1.1 (RTU line params), §5 (timing) |
| `modbus_serial_hil_registers` | Register interpretation (u16/i16/u32/i32/float32, word order) round-tripped over the wire | §8 (data interpretation) |
| `modbus_serial_hil_faults` | Fault injection + recovery (bad CRC/LRC, truncation, timeout, no-response) | §4 (frame integrity), §5 (timeouts), §12 (recovery) |
| `modbus_serial_hil_unplug` | USB unplug mid-session → prompt transport error (no hang); replug → reconnect with same config | §7.1 (disconnect/reconnect) |
| `modbus_serial_hil_sniffer` | Wire-level ground truth via a third RX-only adapter: request/response PDUs physically on the bus, corrupted-CRC frame really transmitted, passive-decoder round-trip | §4 (frame integrity, wire side) |

## USB unplug / reconnect (`uhubctl`)

`modbus_serial_hil_unplug` automates matrix §7.1 by power-cutting **just the DUT
port** with [`uhubctl`](https://github.com/mvp/uhubctl), then restoring it — a
clean, repeatable USB unplug/replug. It needs two extra things beyond the normal
bench env, so it skips (with a `SKIP:` notice) unless both are present:

1. **A `ppps`-capable hub.** The DUT FTDI must sit on a hub whose ports support
   per-port power switching. Check with `uhubctl` (no args lists controllable
   hubs); a `ppps` flag in the hub line means yes. Put the server adapter on a
   *different* hub or port, so that cutting the client's adapter leaves it up.
2. **Passwordless sudo for `uhubctl`** — power control needs root; the test
   shells out to `sudo -n uhubctl …` (fails fast if sudo would prompt).

Find your hub location and port, in the line with your adapter's serial number:

```bash
uhubctl    # e.g. "hub 1-1.4 [… ppps]", then "Port 1: … [FTDI … <serial-1>]"
```

Then run with the two extra env vars:

```bash
BOTHWIRE_HIL_PORT_DUT=…/usb-FTDI_FT232R_USB_UART_<serial-1>-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=…/usb-FTDI_FT232R_USB_UART_<serial-2>-if00-port0 \
BOTHWIRE_HIL_UHUB_LOCATION=1-1.4 BOTHWIRE_HIL_UHUB_PORT=1 \
BOTHWIRE_PYMODBUS_PYTHON="$PWD/../../.venv-pymodbus/bin/python" \
  cargo test --test modbus_serial_hil_unplug -- --ignored --test-threads 1
```

The test connects the RTU client, reads a baseline, powers the port **off**
(asserts the by-id path vanishes and an in-flight read returns a transport error
in <3 s rather than hanging), then powers **on**, waits for re-enumeration on the
stable by-id path, and asserts a fresh client reconnects and resumes reads.

## Listening on the wire

The suites above assert *client behavior* only; they can't independently confirm
what actually crossed the wire. `modbus_serial_hil_sniffer` closes that gap with
a **third FTDI USB-RS485 adapter** used purely as a receiver.

### Wiring

Y the third adapter's `A+`/`B-` onto the existing bus and **never write to its
port** — the harness's `SnifferCapture` helper exposes no write path, so the
adapter never asserts its driver and stays a high-impedance stub, invisible to
the DUT and server:

```
  A+ ───────────────┬───────────────┬───────────────┐
                    │               │               │
               ┌─────────┐    ┌─────────┐    ┌─────────┐
               │  DUT     │    │ Server   │    │ SNIFFER  │  ← 3rd FTDI
               │(Bothwire)│    │(pymodbus)│    │ RX only  │
               └─────────┘    └─────────┘    └─────────┘
                    │               │               │
  B- ───────────────┴───────────────┴───────────────┘
```

No extra termination at the sniffer — it taps mid-bus as a short stub. Because
the bus is half-duplex, the one tap captures the request *and* the response
interleaved.

### Running

The suite needs a third env var, `BOTHWIRE_HIL_PORT_SNIFFER`, and skips cleanly
(with a `SKIP:` notice) when it is unset — so the two-adapter bench is
unaffected:

```bash
cd bothwire-ui/src-tauri
BOTHWIRE_HIL_PORT_DUT=…/usb-FTDI_FT232R_USB_UART_<serial-1>-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=…/usb-FTDI_FT232R_USB_UART_<serial-2>-if00-port0 \
BOTHWIRE_HIL_PORT_SNIFFER=…/usb-FTDI_FT232R_USB_UART_<serial-3>-if00-port0 \
BOTHWIRE_PYMODBUS_PYTHON="$PWD/../../.venv-pymodbus/bin/python" \
  cargo test --test modbus_serial_hil_sniffer -- --ignored --test-threads 1
```

### What it asserts

- A normal FC03 read puts the **exact request PDU** (`unit, fc, addr, qty` +
  CRC) and the exact response on the wire — ground truth the client-only tests
  can't give.
- The `crc_bad` fault confirms the **corrupted frame was physically
  transmitted** (and the well-formed one was not) — decoupling "what the client
  reported" from "what was on the wire".
- Captured wire bytes round-trip through Bothwire's passive `ModbusRTUDecoder`.

The capture helper itself (`SnifferCapture` in `tests/common/hil.rs`) is
validated without hardware by the non-ignored `sniffer_capture_works_on_pty`
test, which runs in the normal `cargo test` sweep.

### Limitations

This shows which bytes crossed the wire, not exactly when. The adapter collects
bytes for up to 16 ms, so the gaps between frames cannot be measured.

## What these tests do not cover

- Several servers on one bus.
- Electrical noise.
- Exact timing below a millisecond.

A [programmable test device](../design/ModbusHIL-Firmware.md) that would cover the
last one has been designed but not built.
