# Testing the Modbus client

The Modbus code is in `bothwire-ui/src-tauri/src/modbus/`. It is tested in four
layers. The first two run with `cargo test` and need nothing installed.

| Layer | Tests against | Where | Runs |
|---|---|---|---|
| 1. Client logic | a mock transport in the same process | `client.rs`, at the bottom of the file | always |
| 2. Transports | a pty (serial) and a `TcpListener` (TCP) | `transport.rs`, `ascii_transport.rs`, `tcp_transport.rs`, `tcp_tunnel_transport.rs` | always |
| 3. Another implementation | [pymodbus](https://github.com/pymodbus-dev/pymodbus) over TCP | `tests/modbus_integration.rs` | on request |
| 4. A real RS485 bus | pymodbus behind a second USB adapter | `tests/modbus_serial_hil_*.rs` | on request, with [two adapters](ModbusHIL-TwoFTDI.md) |

Layers 1 and 2 test Bothwire against itself, so a misread specification passes.
Layer 3 catches that. Run it before you change how a request is built or an answer
is read. Layer 4 adds what only a real wire has: baud rate, parity, direction
switching and the silence between frames.

What each layer covers, row by row, is in the [test matrix](ModbusTestMatrix.md).

## Run layer 3

From the repository root:

```bash
python3 -m venv .venv-pymodbus
.venv-pymodbus/bin/pip install 'pymodbus>=3.7,<3.8' pyserial
cd bothwire-ui/src-tauri
cargo test --test modbus_integration -- --ignored --test-threads 1
```

The tests find that virtual environment by themselves. To use another Python, set
`BOTHWIRE_PYMODBUS_PYTHON`.

## Conventions

- Tests for a module go at the bottom of its file. Only layers 3 and 4 live in
  `tests/`.
- The code uses threads, not async, and so do its tests.
- Never read from a pty without a timeout. The test hangs when nothing arrives.

## Try it by hand

`bothwire modbus serve --seed-holding 0=100,200,300` starts a Modbus TCP simulator
on `127.0.0.1:1502`. Read from it with
`bothwire modbus read-holding --help`, or with the Modbus panel in the app, which
can also run a simulator.
