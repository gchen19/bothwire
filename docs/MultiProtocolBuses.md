# Multi-Protocol Bus Support — Design Sketch (SPI / I²C / Modbus / SDIO)

Status: **proposal**. Extends Bothwire beyond UART/RS-485 to clocked synchronous
buses. Written against the current `bothwire-ui/src-tauri/` Rust structure.

## The core problem

Everything Bothwire does today assumes an **async byte stream over a tty**:
`SerialSession` (`src/serial.rs`) opens a `/dev/cu.*` path via the `serialport`
crate, runs a background reader, and pushes `&[u8]` chunks to observers
(`HexStore`, `DecoderEngine`, `ScriptServer`, logger). `SessionBackend`
(`src/session.rs`) already generalises this to two stream backends:

```rust
pub enum SessionBackend {
    Serial(SerialSession),
    Pty(PtySession),
}
```

The protocols split into two camps relative to that model:

| Protocol | Wire | Fits the byte-stream model? | Adapter |
|----------|------|-----------------------------|---------|
| **Modbus RTU/ASCII** | RS-485/232 (async serial) | **Yes** — already a tty | USB-RS485 dongle |
| **Modbus TCP** | Ethernet | N/A (already built) | — |
| **SPI** | clocked, full-duplex, transactional | **No** — master/transfer model | FTDI FT2232H MPSSE |
| **I²C** | clocked, addressed, transactional | **No** — master/transfer model | FTDI FT2232H MPSSE |
| **SDIO** | clocked, multi-bit, high-speed | **No** — host controller needed | FPGA / VUB300 (future) |

Key consequence: **an FTDI MPSSE device in SPI/I²C mode does not enumerate as a
serial port.** It is a raw USB device driven via libftdi/libusb. So
`ports_list` won't see it, and `SerialSession` can't open it. SPI/I²C need a
*second connection backend* and a *transactional* API — not a stream.

## What's already in place (don't reinvent)

Modbus is essentially done and it shows the right pattern. `src/modbus/transport.rs`
defines a **transactional trait**, not a stream:

```rust
pub trait ModbusTransport: Send {
    fn send_request(&mut self, unit_id: u8, function_code: u8,
                    data: &[u8], timeout: Duration)
        -> Result<ModbusResponse, ModbusTransportError>;
    fn is_connected(&self) -> bool;
    fn set_on_frame_sent(&mut self, observer: Option<FrameObserver>);
    fn set_on_frame_received(&mut self, observer: Option<FrameObserver>);
}
```

`SerialRTUTransport` implements it over an `Arc<SerialSession>`, and crucially it
already bridges transactional traffic back into the stream-oriented UI via
`FrameObserver` callbacks (`set_on_frame_sent` / `set_on_frame_received`) that
feed the Raw Frame Log. **SPI and I²C should mirror this exact shape.** The
`FrameObserver` pattern is the seam that lets transactional buses reuse the hex
view, decoders, and traffic log unchanged.

## Proposed abstraction

### 1. A byte source for genuine streams (existing, formalised)

Pull the implicit contract `SerialSession`/`PtySession` already satisfy into a
small trait so stream backends are interchangeable:

```rust
/// A continuous byte-stream connection (UART, RS-485, PTY).
pub trait ByteStream: Send {
    fn write(&self, data: &[u8]) -> Result<usize, String>;
    /// Install the single reader callback (called once).
    fn start_reader(&self, on_data: impl Fn(&[u8]) + Send + 'static);
    fn is_connected(&self) -> bool;
    fn close(&self);
}
```

Modbus RTU keeps riding on this — no change. This is a *refactor*, not new
capability, and can land independently.

### 2. A transactional bus master for SPI/I²C (new — mirrors ModbusTransport)

```rust
/// One synchronous transfer on a clocked master bus.
pub struct BusTransfer {
    /// Bytes clocked out (MOSI for SPI; addr+payload for I²C write).
    pub tx: Vec<u8>,
    /// Bytes clocked in (MISO for SPI; payload for I²C read).
    pub rx: Vec<u8>,
    pub kind: TransferKind, // SpiDuplex | I2cWrite | I2cRead | I2cWriteRead
}

pub trait BusMaster: Send {
    fn transfer(&mut self, req: &BusTransferRequest, timeout: Duration)
        -> Result<BusTransfer, BusError>;
    fn is_connected(&self) -> bool;

    // Same observer seam as ModbusTransport → feeds hex/decoder/traffic views.
    fn set_on_transfer(&mut self, observer: Option<FrameObserver>);
}
```

Implementations live under a new `src/bus/` module:

```
src/bus/
├── mod.rs
├── mpsse.rs          # libftdi/ftdi-mpsse device wrapper (open, config, GPIO)
├── spi.rs            # SpiMaster: impl BusMaster (MPSSE SPI modes 0–3)
├── i2c.rs            # I2cMaster: impl BusMaster (7-bit addr, write/read/combined)
└── discovery.rs      # libusb enumeration of FTDI VID/PID → BusDeviceInfo
```

Rust crate options: `libftdi1-sys` + a thin MPSSE layer, or the `ftdi-mpsse` /
`ftdi-embedded-hal` crates (which already give SPI/I²C `embedded-hal` traits we
can wrap). `embedded-hal` is attractive because target-chip drivers exist for it.

### 3. A passive sniffer source (maps onto the existing Router/traffic model)

MPSSE masters can't passively observe a bus between two other chips — that's the
Beagle analyzer / sigrok logic-analyzer job. Model it as a one-way frame source,
not a master:

```rust
/// A passive observer of bus traffic (Beagle, sigrok LA).
pub trait BusSniffer: Send {
    fn start(&self, on_frame: impl Fn(BusFrame) + Send + 'static);
    fn stop(&self);
}
```

`BusFrame { timestamp, direction, bytes, meta }` flows straight into the
existing `RouterTrafficStore` ring buffer and traffic-log UI, exactly like the
serial-to-serial sniffer does today.

### 4. Wiring into SessionBackend

Add a third variant. Stream backends stay as-is; the bus backend holds a boxed
`BusMaster` plus its observer-fed `HexStore`/`DecoderEngine`:

```rust
pub enum SessionBackend {
    Serial(SerialSession),
    Pty(PtySession),
    Bus(BusSession),          // NEW: owns Box<dyn BusMaster> + bus config
}
```

`BusSession::open` enumerates via `bus::discovery`, opens the MPSSE channel,
configures SPI mode / clock / I²C address width, and installs a `set_on_transfer`
observer that re-emits each transfer's bytes into the session's `HexStore` and
`DecoderEngine`. From that point **the hex view, protocol decoders, logger, and
script bridge all work without modification**, because they only ever see
`&[u8]` from an observer — which is the whole point of routing through the
`FrameObserver` seam.

### 5. Discovery & frontend

- `ports_list` (serial enumeration) is unchanged. Add a parallel
  `bus_devices_list` Tauri command backed by `bus::discovery` (libusb FTDI scan).
  The connection sheet gets a new "Bus (SPI/I²C)" tab alongside Serial/SSH/Shell/Router.
- CLI: a new `bothwire bus` command group (`bus list`, `bus spi`, `bus i2c
  read/write`) over the existing socket protocol — same shape as `bothwire direct`.
- MCP: add `bus_spi_transfer` / `bus_i2c_read` / `bus_i2c_write` tools in
  `bothwire_mcp.rs`, translating to the socket protocol like the serial tools do.

## Why this shape

- **One seam, not a rewrite.** Transactional buses reach the existing hex /
  decoder / log / script subsystems through `FrameObserver`, the same bridge
  Modbus already uses. Nothing downstream of the observer changes.
- **Honest about stream vs transaction.** SPI/I²C are not bytes-over-a-wire;
  forcing them into `ByteStream` would leak. They get a `BusMaster` transfer API
  that matches the hardware and matches `ModbusTransport`.
- **Sniffing reuses Router.** Passive capture is a different data source with the
  same destination (`RouterTrafficStore`), so the traffic-log UI is free.

## Hardware to build/test against

- **FT2232H board** (FTDI mini-module or MikroE FTDI Click) — primary target:
  two independent MPSSE channels → UART on one, SPI/I²C on the other.
- **Adafruit FT232H breakout** (~$15) — cheapest single-channel start; `pyftdi`
  is the reference implementation to study before writing the Rust layer.
- **Cheap I²C/SPI target chips** — e.g. an I²C EEPROM (24LC256) and an SPI
  sensor — as loopback/test devices.
- **USB-RS485 dongle** (FTDI-based) — Modbus RTU, zero architecture change.
- **Total Phase Beagle** (later) — passive SPI/I²C analyzer for the sniffer path.

## Reference test target — open-source bus-device emulator (planned)

The FT2232H/FT232H adapters above are **master-only** (MPSSE cannot act as an
I²C/SPI peripheral), so exercising Bothwire's `BusMaster` path end-to-end needs a
*secondary* on the other end of the bus. Rather than relying only on fixed silicon
(an EEPROM, an SPI flash), the plan is a small **open-source firmware emulator**
that presents a programmable I²C/SPI peripheral — so the test target can emulate an
EEPROM / SPI-RAM register map *and* inject faults a real chip never will (NAK,
clock-stretch, bad CRC, short/partial responses, bus hangs). This is what makes the
bench hardware-in-the-**loop** rather than just "a real chip on the wire."

**Platform: Zephyr RTOS.** Chosen for multi-board portability (contributors run it
on whatever board they own) and because Zephyr already ships the foundation: a
first-class `i2c_target` API plus an in-tree **EEPROM-target driver/sample** to
extend. RTOS scheduling gives the deterministic slave timing a non-real-time Linux
SBC can't (which is also why a full Raspberry Pi is the wrong tool for the
*peripheral* role — use it only for the SDIO *host* role below).

**Caveat — target mode is the patchy part of the HAL.** Zephyr's portability is
solid for I²C/SPI *master* mode, but *target/slave* mode is the least uniformly
implemented corner of the SoC drivers — strongest for I²C target, weaker for SPI
slave (driver-dependent, no in-tree SPI-target sample). So:

- Lead boards chosen to match the weak spot: **nRF52/53** (gold-standard SPI slave
  via the SPIS peripheral) + **RP2350 / Pico 2** (cheap, great I²C target + PIO; M33
  @150 MHz and 520 KB RAM raise the SPI-slave clock ceiling and back a large emulated
  device image). Verify the RP2 Zephyr I²C driver wires up the `i2c_target`
  callbacks before betting the lead board on it.
- Keep the **device model HAL-agnostic** — the register map, SPI/I²C opcode decoder,
  and fault-injection hooks are pure logic behind a thin per-backend transport shim
  (Zephyr `i2c_target` callbacks / SPI-slave buffers). This mirrors Bothwire's own
  transactional-core-behind-a-seam shape, and lets any board fall back to the bare
  Pico SDK for the shim without rewriting the emulation.

Ships as its **own repo** (permissively licensed), independent of Bothwire — the
documented counterparty for the `BusMaster` tests in Phase 7. Keep a real 24LC256 /
W25Q / 23LC1024 on the bench too, as a fidelity reference to confirm Bothwire behaves
identically against actual silicon.

## Out of scope (for now): SDIO

No cheap generic USB-to-SDIO host bridge exists. SDIO is clocked (25–50 MHz, up to
208 MHz UHS), 4-bit parallel, with CRC on the CMD/DAT lines and tight timing — you
can tunnel SDIO *transactions* over a slow link (USB CDC, a socket) but never SDIO
*signaling*, so the host controller must live in real silicon next to the bus.
Realistic paths:

- **SBC with a native SDIO host** (Raspberry Pi / BeagleBone) running a **headless
  Bothwire agent** against the Linux MMC/SDIO stack — lowest-effort first step; the
  kernel does the hard real-time part. (This is the only role a full Linux SBC is
  good for here — it's the wrong tool for the *peripheral* role above.)
- **MCU with USB + hardware SDMMC** (STM32H7, NXP i.MX RT, ESP32) bridging SDIO
  transactions over a serial/CDC link — structurally the Modbus pattern
  (transaction-over-stream), i.e. a `BusMaster` over a `ByteStream`, no new backend
  category. Essentially VUB300-in-firmware.
- **FPGA host/analyzer** (OpenVizsla, LambdaConcept) — full control, most work.
- **VUB300** USB-SDIO host-controller chip (niche, Linux `vub300` driver).

Defer behind an `FpgaBus` backend until there's a concrete need — the
`BusMaster`/`BusSniffer` traits above are the extension point when that day comes.

---

## Roadmap entries (paste into `CLAUDE.md`)

### Phase 7 — Multi-Protocol Bus Support (SPI / I²C)

USB-to-clocked-bus support via FTDI MPSSE. SPI/I²C devices enumerate as raw USB
(libftdi), not as serial ports, so this adds a new connection backend and a
transactional bus-master API mirroring the existing `ModbusTransport` pattern.

- [ ] `ByteStream` trait — formalise the existing `SerialSession`/`PtySession`
      stream contract (refactor, no behaviour change)
- [ ] `src/bus/mpsse.rs` — libftdi/`ftdi-mpsse` device wrapper (open, clock/mode
      config, GPIO), with `embedded-hal` SPI/I²C under the hood
- [ ] `BusMaster` trait + `BusTransfer`/`BusError` types (transactional, with
      `set_on_transfer` `FrameObserver` seam matching `ModbusTransport`)
- [ ] `src/bus/spi.rs` — `SpiMaster` (MPSSE SPI modes 0–3, configurable clock)
- [ ] `src/bus/i2c.rs` — `I2cMaster` (7-bit addr, write / read / write-read)
- [x] `src/bus/discovery.rs` — FTDI VID/PID enumeration → `BusDeviceInfo` (pure-Rust
      `nusb` scan, MPSSE-capable parts only; hardware-free classifier + tests)
- [ ] `SessionBackend::Bus(BusSession)` variant — owns `Box<dyn BusMaster>` and
      re-emits each transfer into the session `HexStore` + `DecoderEngine` via the
      observer seam (hex/decoder/log/script subsystems unchanged)
- [x] `list_bus_devices` Tauri command (parallel to `list_ports`) — done
- [ ] "Bus (SPI/I²C)" tab in the connection sheet (frontend; needs the MPSSE
      backend to actually connect)
- [ ] CLI: `bothwire bus list | spi | i2c read | i2c write` (socket protocol, same
      shape as `bothwire direct`)
- [ ] MCP: `bus_spi_transfer`, `bus_i2c_read`, `bus_i2c_write` tools in `bothwire_mcp.rs`
- [ ] Tests: PTY-style loopback against a real FT2232H + I²C EEPROM / SPI sensor;
      unit tests for transfer framing and observer fan-out

### Phase 7.5 — Bus Sniffer (passive SPI/I²C capture)

- [ ] `BusSniffer` trait — one-way `BusFrame { timestamp, direction, bytes, meta }`
      source (MPSSE masters can't sniff; needs an analyzer)
- [ ] Total Phase Beagle backend (royalty-free C API) and/or sigrok logic-analyzer
      backend
- [ ] Route `BusFrame`s into the existing `RouterTrafficStore` + traffic-log UI
      (reuse the serial-to-serial sniffer destination)

### Phase 8 — SDIO / High-Speed Buses (FPGA-backed, future)

- [ ] `FpgaBus` backend behind the `BusMaster`/`BusSniffer` traits
- [ ] Evaluate VUB300 USB-SDIO host controller (Linux driver) vs FPGA host
      (OpenVizsla / LambdaConcept / miniSpartan6+)
- [ ] Scope as research spike before committing — no cheap generic USB-SDIO bridge exists

> **Note:** Modbus RTU/ASCII/TCP is **already implemented** (Phase 5, `src/modbus/`).
> Extending Modbus to more devices needs only a USB-RS485 dongle — no architecture
> change, since RTU rides on the existing `SerialSession`.

---

## Implementation status — first increment (issue #28)

The foundational scaffolding has landed. **No behaviour change** to existing
serial/PTY paths; all existing tests stay green.

### DONE (this PR)

- **`ByteStream` trait** (`src/stream.rs`) — formalises the stream contract.
  Implemented for both `SerialSession` and `PtySession` as a thin adapter over
  their existing inherent `write` / `start_reader` / `is_connected` /`is_running` /
  `close` methods. **Non-breaking by design:** the inherent methods are
  untouched, so every existing call site (router, `lib.rs` commands, script
  server) compiles and behaves exactly as before. The trait is intentionally
  not object-safe (`start_reader` is generic over its callback, matching the
  existing signatures); backends are dispatched through the `SessionBackend`
  enum, not `dyn ByteStream`.
- **`bus/` module skeleton** (`src/bus/`):
  - `mod.rs` — `BusMaster` trait + `BusTransfer` / `BusTransferRequest` /
    `TransferKind` / `BusError` types and the `TransferObserver` seam
    (mirrors `modbus::transport::FrameObserver`).
  - `spi.rs` — `SpiConfig` + `SpiMaster` trait (with `transfer_duplex` default).
  - `i2c.rs` — `I2cConfig` + `I2cMaster` trait (with `write` / `read` /
    `write_read` defaults).
  - `mpsse.rs` — `MpsseDevice` stub (`open` returns `BusError::Unsupported`).
  - `discovery.rs` — `BusDeviceInfo` + **real** `available_bus_devices()`: a
    pure-Rust `nusb` USB scan filtered to MPSSE-capable FTDI VID/PIDs
    (FT2232H/FT4232H/FT232H/FT4232HA → channel count), with a hardware-free
    unit-tested classifier. Returns empty when no adapter is attached.
  - `list_bus_devices` Tauri command (parallel to `list_ports`) exposes the
    scan to the frontend.
  - Unit tests: a mock `BusMaster` exercises the SPI/I²C default helpers and
    the observer fan-out; serde round-trips for the config/device types.

### DEFERRED (needs hardware + later sub-issues)

These are **not** in this PR — they require physical FTDI hardware
(FT2232H / FT232H) and/or analyzers to develop and test:

1. **FTDI MPSSE backing impls** — flesh out `mpsse.rs` over libftdi /
   `ftdi-mpsse` (or `ftdi-embedded-hal`); concrete `SpiMaster` / `I2cMaster`
   structs implementing `BusMaster`. (Device *discovery* is already implemented —
   `discovery::available_bus_devices` does a real `nusb` FTDI VID/PID scan; only
   *opening/driving* a discovered device still needs the MPSSE backend + hardware.)
2. **`SessionBackend::Bus(BusSession)` variant** — owns a `Box<dyn BusMaster>`
   and installs a `set_on_transfer` observer that re-emits each transfer's bytes
   into the session `HexStore` + `DecoderEngine` + logger. Downstream
   hex/decoder/log/script subsystems then work unchanged (the whole point of the
   observer seam).
3. **Bus sniffer** (`BusSniffer` trait, Phase 7.5) — passive capture via Total
   Phase Beagle / sigrok, routed into the existing `RouterTrafficStore`.
4. **SDIO / high-speed buses** (Phase 8) — `FpgaBus` behind the same traits;
   research spike (VUB300 vs FPGA host). No cheap generic USB-SDIO bridge exists.
5. **Connection-dialog adapter selection** — `bus_devices_list` Tauri command +
   a "Bus (SPI/I²C)" tab in the connection sheet (clock / mode / addressing).
6. **CLI + MCP integration** — `bothwire bus list | spi | i2c read|write` and
   `bus_spi_transfer` / `bus_i2c_read` / `bus_i2c_write` MCP tools, both over the
   existing socket protocol.
7. **Hardware-in-the-loop tests** — loopback against a real FT2232H + I²C EEPROM
   / SPI sensor, plus the planned Zephyr bus-device emulator as the programmable
   counterparty.
