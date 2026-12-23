# Modbus HIL — Two-FTDI RS485 Bench ("Tier 3.5")

A cheap, real-wire hardware-in-the-loop tier for testing Bothwire's `ModbusClient`.
Sits between the pymodbus-over-TCP suite (**Tier 3**) and the dedicated nRF52840
firmware board (**Tier 4**) in [ModbusClientTesting-Rust.md](ModbusClientTesting-Rust.md) —
hence **Tier 3.5**.

## Why this tier exists

The lower tiers can't touch a real serial wire:

- **Tier 2** (PTY + `TcpListener` loopback) round-trips real bytes, but a PTY is
  not a UART — there are no actual baud/parity/stop-bit line parameters, no RS485
  half-duplex direction control, and no inter-character timing, so 3.5-char RTU
  framing is meaningless.
- **Tier 3** (pymodbus subprocess) validates spec interpretation against an
  independent implementation, but it speaks **Modbus TCP over a socket** — again,
  no real serial line.

This tier puts Bothwire's client on an **actual RS485 bus** with a second device
answering. It catches anything that depends on real UART behavior: line-parameter
handling, RS485 turnaround, FTDI latency/burst quirks, and 3.5-char frame
detection.

It is the cheaper alternative to the [nRF52840 Zephyr HIL board](ModbusHIL-Firmware.md)
(Tier 4): ~$20 of off-the-shelf adapters and no firmware to build or flash. It
gives up the board's programmable-fault fidelity and timing determinism (see
[What this does NOT cover](#what-this-does-not-cover)).

## Topology

```
┌─ Test host (Linux, self-hosted 'binate' runner) ──────────────────────┐
│                                                                       │
│   cargo test  ──drives──►  ModbusClient (DUT)                         │
│                                  │                                     │
│                            DUT FTDI USB-RS485                         │
│                                  │ A+ / B-                             │
│                                  │                                     │
│                      ════════════╪═══════════ RS485 bus               │
│                                  │   (A+↔A+, B-↔B-)                    │
│                                  │ A+ / B-                             │
│                           Server FTDI USB-RS485                       │
│                                  │                                     │
│                            pymodbus / fault server                   │
│                            (tests/fixtures/pymodbus_serial_server.py) │
└───────────────────────────────────────────────────────────────────────┘
```

Both adapters hang off one host. The DUT adapter is the port Bothwire's client
opens; the server adapter is driven by a pymodbus server spawned by the harness.
Bidirectional RS485 is confirmed, and FTDI FT232R adapters do **not** self-echo,
so the client sees only the server's replies.

## Bench BOM (~$20)

| Item | Qty | Notes |
|------|-----|-------|
| FTDI FT232R USB-to-RS485 adapter | 2 | One is the DUT, one is the server. |
| Jumper wire (A+ to A+) | 1 | Ties the two `A` lines together. |
| Jumper wire (B- to B-) | 1 | Ties the two `B` lines together. |

That's it — no termination resistors needed for a short bench jumper, no
transceiver wiring (each adapter has its own).

Optional, for the wire-level sniffer suite (see
[RX-only sniffer](#rx-only-sniffer--wire-level-ground-truth-issue-77)): a
**third** identical FTDI USB-RS485 adapter (~$8) Y'd onto the same `A+`/`B-`
pair.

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

On the reference bench:

| Role | Path |
|------|------|
| DUT | `/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_SERIAL-if00-port0` |
| Server | `/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_SERIAL-if00-port0` |

Your adapters will have different serial-number suffixes; substitute yours.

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

Note this `/sys` write is often **not** permitted even for the CI runner
(observed `Permission denied` in practice), so treat it as strictly
**best-effort** — the suite passes regardless because the harness already
tolerates the 16 ms default.

## How to run

From `bothwire-ui/src-tauri`, with the three env vars set. The two adapters share
one bus, so the suites **must** run single-threaded:

```bash
cd bothwire-ui/src-tauri
BOTHWIRE_HIL_PORT_DUT=/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_SERIAL-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_SERIAL-if00-port0 \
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
   hubs); a `ppps` flag in the hub line means yes. On this bench the DUT
   (`SERIAL1`) is on hub `7-1.4` port 1 and the server (`SERIAL2`) is on a
   *different* hub (`7-1` port 3), so cutting the DUT leaves the server up.
2. **Passwordless sudo for `uhubctl`** — power control needs root; the test
   shells out to `sudo -n uhubctl …` (fails fast if sudo would prompt).

Find your hub location + port (match the `[…SERIAL1]` line):

```bash
uhubctl    # e.g. "hub 7-1.4 […ppps]" → Port 1: … [FTDI … SERIAL1]
```

Then run with the two extra env vars:

```bash
BOTHWIRE_HIL_PORT_DUT=…/usb-FTDI_FT232R_USB_UART_SERIAL1-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=…/usb-FTDI_FT232R_USB_UART_SERIAL2-if00-port0 \
BOTHWIRE_HIL_UHUB_LOCATION=7-1.4 BOTHWIRE_HIL_UHUB_PORT=1 \
BOTHWIRE_PYMODBUS_PYTHON="$PWD/../../.venv-pymodbus/bin/python" \
  cargo test --test modbus_serial_hil_unplug -- --ignored --test-threads 1
```

The test connects the RTU client, reads a baseline, powers the port **off**
(asserts the by-id path vanishes and an in-flight read returns a transport error
in <3 s rather than hanging), then powers **on**, waits for re-enumeration on the
stable by-id path, and asserts a fresh client reconnects and resumes reads.

## RX-only sniffer — wire-level ground truth (issue #77)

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
BOTHWIRE_HIL_PORT_DUT=…/usb-FTDI_FT232R_USB_UART_SERIAL1-if00-port0 \
BOTHWIRE_HIL_PORT_SERVER=…/usb-FTDI_FT232R_USB_UART_SERIAL2-if00-port0 \
BOTHWIRE_HIL_PORT_SNIFFER=…/usb-FTDI_FT232R_USB_UART_SERIAL3-if00-port0 \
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

Still host-USB + FTDI: this gives **byte/CRC ground truth, not timing
fidelity** — the 16 ms FTDI latency timer batches RX, so precise inter-frame
gaps cannot be asserted here. That's what the Tier-4 firmware board is for.

## What this does NOT cover

Defer these to the [nRF52840 firmware board (Tier 4)](ModbusHIL-Firmware.md),
which is purpose-built for them:

- **Exotic fault fidelity at scale** — the pymodbus fault server can do common
  faults, but the firmware's hand-rolled state machine corrupts a known-good
  baseline per-FC for the full fault table.
- **Multi-drop bus** — two FTDI adapters is a single client + single server;
  multi-server addressing needs more nodes.
- **EMI / noisy-line testing** — clean bench jumpers only.
- **Sub-millisecond timing determinism** — host-USB + FTDI latency rule out tight
  timing assertions; the firmware board has µs-timestamped wire capture.

## CI

The workflow [.github/workflows/modbus-hil.yml](../.github/workflows/modbus-hil.yml)
runs this suite on the self-hosted `binate` runner (which has the physical bench
attached). It attempts to lower the FTDI latency timer best-effort, but that
`/sys` write may be denied (it was in the first run) — the suite passes either
way because the harness tolerates the 16 ms default.

It is **`workflow_dispatch`-only** — never on push or pull_request. Two reasons:
it needs the physical two-FTDI bench, and the repo's GitHub account has hit
billing blocks that halt auto-dispatch of all Actions jobs, so keeping this job
opt-in keeps the normal push/PR CI on the free path. Trigger it manually from the
Actions tab; the two port paths default to the by-id paths above and can be
overridden via the dispatch inputs.

## See also

- [ModbusHIL-Firmware.md](ModbusHIL-Firmware.md) — the nRF52840 Zephyr HIL board (Tier 4).
- [ModbusClientTesting-Rust.md](ModbusClientTesting-Rust.md) — the full Rust test tier strategy (Tiers 1–3).
- [ModbusTestMatrix.md](ModbusTestMatrix.md) — the behavior coverage matrix the suites map onto.
