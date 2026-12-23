# Device scenarios

Recorded device traffic that Bothwire can be pointed at, so the terminal, hex and
decoder panes can be exercised **without hardware** (gh #281).

Before this, four things could stand in for a device and none of them
transmitted anything realistic: the browser dev mode sent one fixed line, a
virtual pty never spoke on its own, the Modbus simulator only answered requests,
and jsdom has no byte stream at all. So every pane that renders device output was
designed and reviewed against an empty screen.

## Playing one

**Into a virtual serial port** — Bothwire opens it like any other device:

```bash
cd bothwire-ui
python3 e2e/virtual-serial.py /tmp/gps --scenario scenarios/nmea.scn
bothwire direct /tmp/gps --baud 4800      # or open /tmp/gps in the app
```

`--rate N` overrides the scenario's `@rate`; `--no-repeat` plays once and stops.

**Into the browser dev mode** — no pty, no Rust build:

```bash
npm run dev          # then, in the console:
bothwireMock.scenarios()
const stop = bothwireMock.play("nmea")
stop()
```

## What ships

| scenario | what it is | why it's here |
|---|---|---|
| `nmea.scn` | A GPS holding a fix and drifting NE — GGA + RMC, real XOR checksums, one deliberately corrupt sentence | The NMEA decoder's happy path *and* its invalid path |
| `at.scn` | A modem: command/response pairs, an unsolicited `+CREG`, an `ERROR`, a `RING` | The three classifications the AT decoder distinguishes |
| `modbus-rtu.scn` | Master polling slave 1 — FC03/FC01/FC06 request-response pairs plus an exception response, valid CRC16 throughout | Binary framing, and the only scenario that proves bytes survive intact |
| `chatty.scn` | Plain log lines at a steady rate | Filling a pane when the point is density, not protocol. Also the starting point for gh #250 |

## Format

Five directives, deliberately boring. The value is in having *any* realistic
stream, not in expressiveness.

```
# comment, ignored
@rate 4800          bytes/sec, paces the pty replayer (ignored in the browser)
@repeat             at EOF, loop back to this point
@delay 250          sleep this many milliseconds
>text               emit text followed by CRLF
@hex 01 03 00 0D    emit raw bytes — the only way to express binary
```

## Editing

The `.scn` files are **generated** by `scripts/gen-scenarios.py`, which computes
the NMEA checksums and Modbus CRCs. Edit that script, re-run it, and commit the
result:

```bash
python3 scripts/gen-scenarios.py
```

They are generated once and committed rather than produced live, for two
reasons. A live generator inventing fresh coordinates every run cannot be
asserted against without re-implementing the generator inside the assertion — so
an e2e spec could never say "the decoder produced exactly these messages". And
committing the output means the pty replayer (Python) and the browser dev mode
(TypeScript) both just *play a file*: neither grows a protocol generator, so
they cannot disagree about what NMEA looks like.

`src/__tests__/scenarios.test.ts` pins both parsers and re-derives every
checksum and CRC, so a scenario edited by hand without re-running the generator
fails there rather than in a decoder.

## Gotcha worth knowing

A fresh pty is in **canonical mode with input post-processing on**. `ICRNL`
rewrites a written `0x0D` to `0x0A`, and canonical mode holds bytes until a
newline — invisible for text, corrupting for binary. A Modbus frame whose CRC
happens to contain `0x0D` would arrive altered and fail validation in a way that
looks like the scenario's fault. `virtual-serial.py` therefore puts **both ends**
in raw mode. Bothwire sets raw itself when it opens a port, so this matters for
anything *else* reading the port — including a quick `cat` while debugging.
