# SPI and I²C support

> **Status: proposal, barely started.** Bothwire cannot talk to SPI or I²C devices.
> The code has the traits and can list suitable USB adapters. Nothing opens one.

This note says how Bothwire could grow from serial ports to clocked buses, and why
the code in `bothwire-ui/src-tauri/src/bus/` looks the way it does.

## The problem

Everything Bothwire does today assumes an **async byte stream over a tty**:
`SerialSession` (`src/serial.rs`) opens a `/dev/cu.*` path via the `serialport`
crate, runs a background reader, and pushes `&[u8]` chunks to observers
(`HexStore`, `DecoderEngine`, `ScriptServer`, logger). `SessionBackend`
(`src/session.rs`) generalises this to two stream backends:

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

## The approach

Modbus has the same shape as these buses: one request, one answer. Its transports
implement a transactional trait, `ModbusTransport` in `src/modbus/transport.rs`, and
pass the bytes of every frame to an observer, which feeds the frame log.

SPI and I²C should do the same. A `BusMaster` performs one transfer at a time, and an
observer passes the bytes to the hex view, the decoders, the log and scripts. Those
only ever see bytes, so they need no change. Forcing the buses into the byte-stream
trait instead would hide what they are.

```rust
pub trait BusMaster: Send {
    fn transfer(&mut self, req: &BusTransferRequest, timeout: Duration)
        -> Result<BusTransfer, BusError>;
    fn is_connected(&self) -> bool;
    fn set_on_transfer(&mut self, observer: Option<TransferObserver>);
}
```

An FTDI adapter is always the master. It cannot listen to two other chips talking.
That needs a bus analyser, which would be a separate, one-way source of frames into
the router's traffic log.

## What exists

| Piece | Where | State |
|---|---|---|
| `ByteStream` trait for serial and pty sessions | `src/stream.rs` | done |
| `BusMaster`, transfer and error types | `src/bus/mod.rs` | done, with tests against a mock |
| `SpiMaster`, `I2cMaster` traits and settings | `src/bus/spi.rs`, `src/bus/i2c.rs` | traits only |
| Finding FT232H, FT2232H and FT4232H adapters | `src/bus/discovery.rs`, command `list_bus_devices` | done |
| Opening an adapter | `src/bus/mpsse.rs` | stub; returns "unsupported" |

## What is missing

1. An MPSSE driver behind `mpsse.rs`. Candidates: `libftdi1-sys` with a thin layer, or
   the `ftdi-mpsse` and `ftdi-embedded-hal` crates.
2. A `SessionBackend::Bus` variant that sends each transfer to the hex view, decoders,
   log and scripts.
3. A tab in the New Connection dialog, a `bothwire bus` command and MCP tools.
4. Tests on hardware: an FT232H board is the cheapest start, with an I²C EEPROM
   (24LC256) and an SPI sensor as the other side.
5. Listening to a bus, through a Total Phase Beagle or a logic analyser that sigrok
   supports.

## SDIO: not planned

There is no cheap general USB adapter for an SDIO host. The clock is 25 to 208 MHz
on up to four data lines with tight timing, so the host controller has to sit next
to the bus: a single-board computer, a microcontroller with SDMMC hardware, or an
FPGA. The `BusMaster` trait could carry it if somebody needs it.
