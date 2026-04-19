# Modbus Client Testing Plan — Rust/Tauri

Companion to [ModbusClientTesting.md](ModbusClientTesting.md) (Swift). This doc covers the Tauri/Rust port's test strategy — written before the port begins so the first commits land with tests in the right places.

## Strategy: three tiers

| Tier | Substrate | Speed | CI | Purpose |
|------|-----------|-------|----|----|
| 1 | Mock transport (in-process) | ms | Yes | Logic of the client layer: FC construction, response parsing, retry, register interpretation |
| 2 | PTY + `TcpListener` loopback | ~100ms | Yes | Transport layer round-trips with real I/O, CRC/LRC/MBAP end-to-end |
| 3 | pymodbus subprocess | seconds | On-demand only | Independent-implementation spec validation |

Tiers 1 and 2 match the existing repo conventions (`#[cfg(test)] mod tests` at file bottom, blocking `#[test]`, no `tokio::test`). Tier 3 is new territory and lives in `src-tauri/tests/`.

## Repo conventions to match

Surveyed from existing code — copy these patterns, don't invent new ones:

- **Test layout**: all tests inline as `#[cfg(test)] mod tests` at bottom of the source file they cover. No `tests/` dir except for tier-3 integration. Reference: `src-tauri/src/decoders/modbus_rtu.rs:114`, `modbus_pdu.rs:356`.
- **Async**: none. Codebase is thread-based synchronous throughout. Use `std::thread::spawn` + `std::thread::sleep` for timing, not tokio.
- **PTY pattern**: see `src-tauri/src/pty_session.rs:282`. Known quirk — `test_shell_write_read` hangs under some conditions; use bounded reads + short timeouts, don't unbounded-block.
- **CI**: `.github/workflows/build.yml` runs `cargo test` on Ubuntu 24.04. ~468 tests today; Modbus port should add ~50–65.

## Tier 1 — Mock transport (primary unit-test substrate)

Defined inside `#[cfg(test)] mod tests` in `src-tauri/src/modbus/client.rs`:

```rust
struct MockModbusTransport {
    request_log: Mutex<Vec<(u8, Vec<u8>)>>,  // (unit_id, pdu)
    canned: Mutex<VecDeque<Result<ModbusResponse, ModbusTransportError>>>,
}

impl ModbusTransport for MockModbusTransport {
    fn connect(&mut self) -> Result<(), ModbusTransportError> { Ok(()) }
    fn disconnect(&mut self) -> Result<(), ModbusTransportError> { Ok(()) }
    fn request(&mut self, unit_id: u8, pdu: &[u8], _timeout: Duration)
        -> Result<ModbusResponse, ModbusTransportError>
    {
        self.request_log.lock().unwrap().push((unit_id, pdu.to_vec()));
        self.canned.lock().unwrap().pop_front()
            .unwrap_or(Err(ModbusTransportError::Timeout))
    }
}
```

**Coverage target (~40–50 tests):**

- FC01 read coils: PDU bytes, bit-unpacking, partial byte handling
- FC02 read discrete inputs: same shape as FC01
- FC03 read holding registers: PDU bytes, word-order-independent raw parsing
- FC04 read input registers: same as FC03
- FC05 write single coil: 0xFF00 / 0x0000 encoding, echo response
- FC06 write single register: request/response equality
- FC07 read exception status: 1-byte response
- FC0F write multiple coils: bit-packing into bytes, odd counts
- FC10 write multiple registers: word encoding, response address/count echo
- **Exception responses**: FC | 0x80, all exception codes (ILLEGAL_FUNCTION, ILLEGAL_DATA_ADDRESS, etc.) — verify each surfaces as a typed error, not a string
- **Retry logic**: mock returns Timeout N times, then success — assert correct retry count and eventual success
- **Retry exhaustion**: mock returns Timeout forever — assert error after max retries
- **Register interpretation**: UInt16 / Int16 / Hex / Binary / Float32 / Int32 / UInt32 × BE/LE word order (table-driven test, ~14 cases)
- **MBAP transaction ID** (TCP only): increments per request, matched on response, rejects mismatched IDs

Each test builds the mock with queued responses, calls one client method, asserts on `request_log` contents and method return value. No I/O, no timing sensitivity.

## Tier 2 — Real I/O loopback (transport layer)

Inline in `src-tauri/src/modbus/transport.rs`. Three fixtures:

### Serial RTU — PTY pair

```rust
fn open_pty_pair() -> (RawFd, RawFd) {
    // nix::pty::openpty() returns (master, slave)
    // Client opens the slave path as a serial device
    // Test thread writes canned frames to the master
}
```

Target tests (~5):
- Well-formed RTU frame round-trip (CRC valid, response parses)
- Corrupted CRC on response → `CrcError`
- Short response (< 2 bytes CRC) → `MalformedFrame`
- Timeout when master writes nothing → `Timeout`
- Disconnect detection when master closes → `Disconnected`

**PTY hazard**: do NOT do `read()` with no timeout. Use `set_nonblock` + poll loop with deadline, or the test will hang like `pty_session::test_shell_write_read` (known-flaky per repo memory).

### Modbus TCP — `std::net::TcpListener`

No existing pattern in the repo — establish fresh:

```rust
fn spawn_fake_tcp_server(response: Vec<u8>) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 256];
        let n = stream.read(&mut buf).unwrap();
        // Echo first 2 bytes (transaction ID), then response PDU with correct length field
        let txn_id = &buf[0..2];
        let mut out = Vec::new();
        out.extend_from_slice(txn_id);
        out.extend_from_slice(&[0x00, 0x00]); // protocol id
        // ... length + unit id + response pdu
        out.extend_from_slice(&response);
        stream.write_all(&out).unwrap();
    });
    (addr, handle)
}
```

Target tests (~5):
- MBAP header parsing: 7-byte header correctly stripped
- Transaction ID echo
- Length field mismatch → `MalformedFrame`
- Connection refused (bind but don't accept) → `ConnectionFailed`
- Mid-stream disconnect → `Disconnected`

### TCP Tunnel (raw RTU over TCP) — same `TcpListener` pattern, no MBAP

Target tests (~3): frame round-trip, CRC validation on TCP, disconnect.

## Tier 3 — pymodbus integration (opt-in)

New file: `src-tauri/tests/modbus_integration.rs`. New fixture: `src-tauri/tests/fixtures/pymodbus_server.py`.

```rust
#[test]
#[ignore] // Run with: cargo test --test modbus_integration -- --ignored
fn read_holding_registers_against_pymodbus() {
    let mut server = Command::new("python3")
        .arg("tests/fixtures/pymodbus_server.py")
        .arg("--port").arg("0")
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 + pymodbus required");

    // Read "PORT=N\n" from server stdout
    let port = read_port_from_stdout(&mut server);

    let mut client = ModbusClient::new_tcp("127.0.0.1", port, 1);
    client.connect().unwrap();
    let regs = client.read_holding_registers(0, 10).unwrap();
    assert_eq!(regs, vec![100, 200, 300, 400, 500, 0, 0, 0, 0, 0]);

    server.kill().ok();
}
```

Target: ~5–8 tests covering every FC once against a real third-party implementation. Catches spec-interpretation bugs (bit ordering, exception encoding, etc.) that a self-consistent mock cannot.

**Not on every PR.** Either gate the CI step with a workflow_dispatch input, or document "run locally before merging Modbus changes" and skip CI entirely.

## Rollout — what lands with each commit

Follows the port sequence in the kickoff memory:

1. **Transport commit**: tier 2 PTY + TCP fixtures + ~13 tests
2. **Client commit**: tier 1 mock + ~45 tests
3. **Config commit**: inline serde round-trip tests (~5)
4. **IPC commit**: inline command-handler tests with a mocked client (~5)
5. **UI commit**: vitest for the React panel (separate from Rust, not covered here)
6. **Post-merge**: tier 3 pymodbus suite as a follow-up PR

Expected total new Rust tests: **~60–70**. Gets lib tests from ~468 → ~530.

## What NOT to do

- **No `#[tokio::test]`** — don't drag tokio testing into a sync codebase just for Modbus. If the client needs async, encapsulate it; expose a sync API to tests.
- **No pymodbus as primary substrate** — pip drift and Python-version skew make it brittle in CI. Tier 3 only, opt-in.
- **No GUI simulators (Modbus Slave, ModRSsim2) in tests** — Windows-only, non-scriptable. Leave those for manual bench testing, documented in the Swift testing doc.
- **No `tests/` dir for tier 1 or 2** — stay inline per repo convention.
- **No real hardware in CI** — obvious, but: the existing `docs/ModbusClientTesting.md` manual flows (USB-to-RS485 + real device) stay as human-bench procedures and do not migrate into automated tests.
