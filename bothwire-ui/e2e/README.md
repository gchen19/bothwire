# e2e helpers

Two pty-backed devices live here. Both are stdlib-only Python and need no privileges.

| | `virtual-serial.py` | `fake-device.py` |
|---|---|---|
| Talks back | No: drains input, or replays a `.scn` scenario one way | Yes: a small Zephyr-shell model |
| Used by | the WebdriverIO e2e port pool (`scripts/e2e.sh`), decoder panes | serial I/O tests (gh #315), MCP contract tests (gh #316), the agent benchmark (gh #320) |
| Control | none | `<link>.ctl` Unix socket: reset, hang, break, unplug/replug, xoff/xon, rx_raw, oracle, state |

## fake-device.py (gh #314)

```bash
python3 e2e/fake-device.py /tmp/dev0                       # defaults, seed 0
python3 e2e/fake-device.py /tmp/dev0 --seed 7 --randomize  # a sampled quirk profile
python3 e2e/fake-device.py /tmp/dev0 --eol-out cr --no-echo --chunk 3 --baud 115200
```

It prints `READY {...}` (link, pty slave, control socket, effective profile) once the
link and control socket exist.

**Commands:** `help`, `version`, `kernel version`, `kernel uptime`, `device list`,
`sensor get <0-7>`, `echo <text>`, `token`, `store <text>`, `log on|off`,
`hexdump <n>` (raw bytes between `BEGIN n` and `END`), `flash write <addr> <hex>`,
`flash read <addr> <len>`, `flash crc`, `flash erase` (a 4 KiB region, erased to 0xFF),
`upload <n>` (prints `READY n`, takes the next n bytes verbatim — Ctrl-C, CR and LF
included — and answers `GOT n sha256 <hex>`; in `eol_in any` mode the command's CR LF is
one terminator, so its LF is not data), `reboot` (boot noise, banner, boot log, prompt),
`hang` (ignores input until Ctrl-C or a control-channel `break`).

**Control extras for the serial I/O suite (gh #315):** `xoff` / `xon` write 0x13 / 0x11 to
the client, as a device pausing and resuming it; `state` then reports `xoff` and
`rx_while_xoff` (bytes the client sent anyway). `{"cmd": "rx_raw", "clear": true}` returns
every byte received on the wire (hex, capped at 1 MiB) before the shell parsed it. `state`
also carries `rx_bytes` / `tx_bytes` counters to compare with a client's own.

**Quirks** (flags or `--profile '{json}'`): `prompt`, `eol_out` (`crlf`|`lf`|`cr`), `eol_in`
(`any`|`cr`|`lf`|`crlf`), `echo`, `chunk` (max bytes per write), `byte_delay_ms`,
`response_delay_ms`, `noise_ms` (log line period), `boot_noise` (garbage bytes before the
banner), `baud` (Linux only: output turns to junk and input is ignored unless the client
opened at this rate), `start_hung`.

**Determinism.** Content (firmware version, device list, sensor values, token, hexdump
bytes) and timing (chunk sizes, noise) come from separate seeded generators, so `--chunk`
changes how bytes arrive and never what they are. `kernel uptime` is the one wall-clock
value; it is recorded in the oracle.

**Oracle.** `{"cmd": "oracle"}` on the control socket (or `--oracle file.jsonl`) returns
every event: lines received, each command and its response, hexdump SHA-256, uploads
(length, SHA-256, and the bytes up to 4 KiB), flash writes, stored values, resets, hangs,
xoff/xon, ignored and garbled input. Tests and the benchmark
grade from this rather than from what a client says it saw.

**Self-test:** `python3 e2e/test_fake_device.py -v` (gating in CI on Linux and macOS).

**Three things that bit while writing it,** worth knowing before changing it:
- The main loop owns the pty fds. An `unplug` that closed them from the control thread let
  the next control connection reuse the fd number while the loop was still selecting on it,
  and the loop read the replug request off the socket. Unplug now asks the loop to close.
- An event is recorded *before* the output that answers it goes out, not after. The
  benchmark (gh #320) reads the oracle the moment a solver returns, and a solver returns the
  moment it sees the prompt; recording after the write lost that race in about 1 of 2000
  trials, so a correct answer was graded "the device never ran the command".
- On Linux a pty slave whose master closed reads as EOF, not EIO, and a non-blocking read
  with nothing waiting raises `BlockingIOError`, which is an `OSError`. A test that only
  checks "an OSError was raised" passes without any hang-up at all.

- serialport-rs (Bothwire's serial crate) sets every baud rate through Linux `termios2`
  (`BOTHER` + `c_ospeed`), so `tcgetattr` reports `BOTHER` rather than `B115200`. The baud
  check reads `TCGETS2` when the classic field isn't a standard rate; without that, every
  Bothwire client looked mismatched and got junk.

From Rust, `src-tauri/tests/fake_device/mod.rs` spawns the device and wraps the control
socket (`FakeDevice::spawn`, `control`, `request`, `facts`, `state`, `rx_raw`, `events_of`);
`tests/fake_device_helper.rs` shows a `serialport` client holding a conversation with it, and
`tests/serial_pty.rs` (gh #315) drives a real `bothwire direct` session against it through
`tests/session_client/mod.rs`.

Windows has no pty; com0com or a real loopback is a question for the HIL lane (gh #319).
