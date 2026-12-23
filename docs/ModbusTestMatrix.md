# Modbus Client Test Coverage Matrix

Enumeration of Modbus server behaviors that exercise interesting client code paths. Used to drive what scenarios belong in each test tier from [ModbusClientTesting-Rust.md](ModbusClientTesting-Rust.md) and what the HIL firmware from [ModbusHIL-Firmware.md](ModbusHIL-Firmware.md) must support.

## How to read this

Each row is a server behavior, configuration, or fault. Columns:

- **Tier**: which test tier should cover it (1=mock, 2=loopback, 3=pymodbus, 4=HIL).
- **Priority**: must (M) / should (S) / nice-to-have (N). Must = a client bug here is user-visible; should = catches subtle bugs; nice = completeness.

Not every row needs a dedicated test — many collapse into table-driven tests. Mark priorities to plan, not to 1:1 with test functions.

---

## 1. Transport-layer configuration

### 1.1 Serial RTU line parameters

| Parameter | Values to cover | Tier | Pri |
|-----------|-----------------|------|-----|
| Baud rate | 1200, 9600, 19200, 115200 | 2, 4 | M |
| Parity | None, Even, Odd | 2, 4 | M |
| Stop bits | 1, 2 | 2, 4 | S |
| Data bits | 8 only (RTU spec) — reject 7 | 1 | S |
| Flow control | None (RS485 has no hardware flow) | — | — |

Parity interacts with the 11-bit character time calculation used for 3.5-char inter-frame gaps — worth one end-to-end test per parity setting to confirm timing is right.

### 1.2 Serial ASCII line parameters

| Parameter | Values | Tier | Pri |
|-----------|--------|------|-----|
| Data bits | 7 (spec) and 8 (common extension) | 2, 3 | S |
| Parity | Even (spec), None, Odd | 2, 3 | S |
| Line endings | CR+LF only | 1 | M |

### 1.3 Modbus TCP

| Parameter | Coverage | Tier | Pri |
|-----------|----------|------|-----|
| Port 502 vs alternative port | Both | 1, 3 | M |
| Unit ID in MBAP header | 0, 1, 247, 255 | 1, 3 | M |
| Transaction ID | Sequential, wrap from 0xFFFF to 0x0000, random | 1 | M |
| Protocol ID | 0 (valid), non-zero (server fault) | 1 | S |
| Length field | Correct, too short, too long | 1 | S |
| Keep-alive | Long idle then request | 3, 4 | S |

### 1.4 TCP Tunnel (raw RTU over TCP)

| Scenario | Tier | Pri |
|----------|------|-----|
| No MBAP wrapping, raw RTU frames | 2, 3 | M |
| CRC validation (inherited from RTU) | 2 | M |
| TCP segment boundaries mid-frame | 2, 3 | S |

---

## 2. Function code coverage

For each FC: exercise min, typical, max valid quantity, and first-invalid. Encode as parameterized/table-driven tests.

### 2.1 Read function codes

| FC | Name | Min qty | Typical | Max qty | First invalid | Pri |
|----|------|---------|---------|---------|----|-----|
| 01 | Read Coils | 1 | 8 | 2000 | 2001 | M |
| 02 | Read Discrete Inputs | 1 | 8 | 2000 | 2001 | M |
| 03 | Read Holding Registers | 1 | 10 | 125 | 126 | M |
| 04 | Read Input Registers | 1 | 10 | 125 | 126 | S |

Additional coverage per read FC:
- **Bit-packing boundaries** (FC01/02): qty=7 (1 byte, 1 bit unused), qty=8 (1 byte, full), qty=9 (2 bytes, 7 bits unused), qty=16 (2 bytes, full).
- **Byte/word boundary** (FC03/04): qty=1 (2 bytes), qty=125 (250 bytes — max frame).

### 2.2 Write function codes

| FC | Name | Valid values | Invalid values | Pri |
|----|------|--------------|----------------|-----|
| 05 | Write Single Coil | 0xFF00, 0x0000 | 0x0001, 0xAAAA | M |
| 06 | Write Single Register | 0x0000, 0xFFFF, mid-range | — | M |
| 0F | Write Multiple Coils | 1..1968 | 0, 1969 | M |
| 10 | Write Multiple Registers | 1..123 | 0, 124 | M |
| 16 | Mask Write Register | AND/OR masks | — | N |
| 17 | Read/Write Multiple | valid overlap/non-overlap | — | N |

### 2.3 Diagnostics / meta function codes

| FC | Name | Pri |
|----|------|-----|
| 07 | Read Exception Status | S |
| 08 | Diagnostics (sub-function 0x0000..0x0014) | N |
| 0B | Get Comm Event Counter | N |
| 0C | Get Comm Event Log | N |
| 11 | Report Server ID | N |
| 14 | Read File Record | N |
| 15 | Write File Record | N |
| 18 | Read FIFO Queue | N |
| 2B | Encapsulated Interface Transport | N |

FC08 sub-functions are a rabbit hole — cover only if a specific user device uses them.

### 2.4 Unsupported FC

| Scenario | Expected response | Tier | Pri |
|----------|-------------------|------|-----|
| Request FC=0x42 (unassigned) | Exception 0x01 (Illegal Function) | 1, 3 | M |
| Request FC=0x80 (exception marker as request) | Exception 0x01 | 1 | S |
| Request FC=0x00 (invalid) | Exception 0x01 or silence | 1 | N |

---

## 3. Exception response coverage

Every valid FC × every exception code, but only in table-driven form — not 8×12 separate tests.

| Code | Name | How server elicits | Tier | Pri |
|------|------|---------------------|------|-----|
| 0x01 | Illegal Function | Unsupported FC request | 1, 3 | M |
| 0x02 | Illegal Data Address | Addr out of range, or gap | 1, 3 | M |
| 0x03 | Illegal Data Value | Qty=0, qty>max, invalid coil value | 1, 3 | M |
| 0x04 | Server Device Failure | Simulated internal error | 1, 4 | M |
| 0x05 | Acknowledge | Long-running op (rare) | 4 | N |
| 0x06 | Server Device Busy | Overloaded state | 4 | S |
| 0x07 | Negative Acknowledge | Program-mode rejection | 4 | N |
| 0x08 | Memory Parity Error | FC14/15 memory fault | 4 | N |
| 0x0A | Gateway Path Unavailable | TCP gateway only | 3, 4 | S |
| 0x0B | Gateway Target No Response | TCP gateway only | 3, 4 | S |
| 0xFF | Undefined / reserved | Server-injected garbage | 1, 4 | S |

Client-side assertions: exception surfaces as a typed enum variant, NOT a generic string. Each exception code maps to a distinct variant. Unknown codes map to a catch-all variant preserving the raw byte.

---

## 4. Frame integrity faults

### 4.1 RTU

| Fault | Expected client behavior | Tier | Pri |
|-------|--------------------------|------|-----|
| CRC bytes swapped (endianness) | CrcError | 2, 4 | M |
| CRC single-bit flip | CrcError | 4 | M |
| CRC all zeros | CrcError | 1, 2 | M |
| CRC computed over wrong range | CrcError | 1 | S |
| Frame truncated (missing CRC) | MalformedFrame or Timeout | 2, 4 | M |
| Frame truncated (missing data bytes, CRC recomputed) | CrcError or LengthMismatch | 4 | S |
| Frame has extra bytes after CRC | Accept frame, ignore trailing (per spec) | 4 | S |
| Bit flip in FC byte | CrcError (CRC covers it) | 4 | S |
| Bit flip in data bytes | CrcError | 4 | S |
| Empty frame (0 bytes in 3.5-char window) | Ignore, wait for next | 4 | N |

### 4.2 ASCII

| Fault | Tier | Pri |
|-------|------|-----|
| Missing `:` start marker | 2, 4 | M |
| Missing CR+LF end | 2, 4 | M |
| Odd number of hex digits | 2 | S |
| Non-hex character mid-frame | 2 | S |
| Lowercase hex (accept or reject — choose policy) | 2 | S |
| Bad LRC | 2, 4 | M |
| LRC bytes flipped | 4 | S |

### 4.3 TCP (MBAP)

| Fault | Tier | Pri |
|-------|------|-----|
| Protocol ID ≠ 0 | 1, 3 | M |
| Length field too short | 1 | M |
| Length field too long | 1 | S |
| Transaction ID mismatch | 1 | M |
| Unit ID in MBAP ≠ unit ID in PDU echo | 1 | S |
| Partial MBAP header split across TCP segments | 2 | S |
| Multiple frames in one TCP segment | 2 | S |
| MBAP header only, no PDU | 2 | S |

---

## 5. Timing behaviors

| Scenario | Expected client behavior | Tier | Pri |
|----------|--------------------------|------|-----|
| Response < 1ms | Accept | 3, 4 | M |
| Response at 50% of timeout | Accept | 3, 4 | M |
| Response at 99% of timeout | Accept (no flaky timeout) | 4 | S |
| Response at 100% of timeout + 1ms | Timeout error | 4 | M |
| Response at 200% of timeout | Timeout; if arrives late, discard | 4 | S |
| No response ever | Timeout + retry × N + final error | 1, 4 | M |
| Inter-char gap > 1.5 char times (RTU) | Partial frame, then CrcError or Timeout | 4 | S |
| Inter-frame gap < 3.5 char times (RTU) | Concatenated frames — reject or split? | 4 | S |
| Back-to-back requests at bus-saturation rate | All succeed, no dropped responses | 4 | S |
| 1-hour sustained polling | No memory growth, counters don't wrap catastrophically | 4 | N |

**Timeout + retry interactions** are subtle:
- First try times out → retry (1 of N); what if retry's response arrives while we're already starting retry 2?
- Stale response after timeout: must be discarded (not associated with new request).
- On TCP, stale MBAP transaction ID prevents cross-contamination; on RTU, nothing prevents it structurally — the client must guard by flushing RX buffer before each new request.

---

## 6. Multi-response and unsolicited frames

| Scenario | Expected behavior | Tier | Pri |
|----------|-------------------|------|-----|
| Double response (same frame twice) | Accept first, discard second | 4 | S |
| Two different responses to one request | Accept first, flag second? Or error? | 4 | S |
| Response arrives with no matching request (RTU) | Discard (flush buffer on next request) | 4 | S |
| Response with wrong unit ID | Discard, continue waiting for correct | 4 | M |
| Response with wrong FC | Report FcMismatch error | 1, 4 | M |
| Unsolicited frame from server | Discard (or surface to sniffer callback) | 4 | S |
| Out-of-order TCP responses (pipelined) | Match by transaction ID | 1 | N (no pipelining today) |

---

## 7. Connection lifecycle

### 7.1 Serial

| Scenario | Expected behavior | Tier | Pri |
|----------|-------------------|------|-----|
| Port doesn't exist | Open fails with clear error | 1 | M |
| Port permission denied | Open fails with distinct error (not generic) | 1 | M |
| USB-serial unplugged mid-request | Disconnected error, not hang | 2, 4 | M |
| USB-serial replugged → reconnect | Reconnect succeeds with same config | 4 | S |
| DTR/RTS toggles mid-session | No impact on RTU (not used) | 4 | N |

### 7.2 TCP

| Scenario | Expected behavior | Tier | Pri |
|----------|-------------------|------|-----|
| Server refuses connection (ECONNREFUSED) | ConnectionFailed error | 2 | M |
| Server unreachable (no route) | ConnectionFailed or timeout | 2 | S |
| DNS resolution failure | Distinct error | 1 | S |
| Server accepts then immediately FINs | Disconnected | 2 | M |
| Server RSTs mid-request | Disconnected, don't hang | 2 | M |
| Server RSTs mid-response | Disconnected + PartialResponse | 2 | S |
| Network partition mid-session | Timeout then disconnect | 2, 4 | S |
| Very slow accept (3-way handshake delay) | Respects connect timeout | 2 | S |
| Reconnect after disconnect | Fresh session, transaction ID reset | 2, 4 | S |
| Many rapid connect/disconnect cycles | No fd leak, no port exhaustion | 3 | N |

---

## 8. Register value coverage (for client-side interpretation)

Server populates registers with known patterns; client reads and interprets.

### 8.1 Single-register types

| Register value | UInt16 | Int16 | Hex | Binary | Pri |
|----------------|--------|-------|-----|--------|-----|
| 0x0000 | 0 | 0 | 0x0000 | 0b0…0 | M |
| 0xFFFF | 65535 | -1 | 0xFFFF | 0b1…1 | M |
| 0x8000 | 32768 | -32768 | 0x8000 | 0b10…0 | M |
| 0x7FFF | 32767 | 32767 | 0x7FFF | 0b01…1 | M |
| 0x5555 | — | — | — | alternating | S |
| 0xAAAA | — | — | — | alternating | S |

### 8.2 Two-register types (Float32, Int32, UInt32) × word order

Values to test at each of 4 word/byte orders (AB CD, CD AB, BA DC, DC BA):

| Meaning | Float32 bytes | Pri |
|---------|---------------|-----|
| +1.0 | 3F 80 00 00 | M |
| -1.0 | BF 80 00 00 | M |
| +0.0 | 00 00 00 00 | M |
| -0.0 | 80 00 00 00 | S |
| NaN | 7F C0 00 00 | S |
| +Inf | 7F 80 00 00 | S |
| -Inf | FF 80 00 00 | S |
| Subnormal | 00 00 00 01 | N |
| Pi | 40 49 0F DB | M |

Matrix: 9 values × 4 word orders = 36 — table-driven single test function.

### 8.3 Four-register types (Int64, UInt64, Float64)

Only if the client supports these. 8 byte-orders possible but usually only 2 are sane (AB CD EF GH, GH EF CD AB). Priority: N unless explicitly required.

### 8.4 String / ASCII in registers

| Scenario | Pri |
|----------|-----|
| ASCII string "Hello" in 3 registers with char-packing order AB | S |
| ASCII string with swapped packing (BA) | S |
| Embedded null | N |
| Non-ASCII high-bit bytes | N |

### 8.5 Bitfield decoding within a register

| Scenario | Pri |
|----------|-----|
| Status byte in low 8 bits, counter in high 8 bits | N |
| Individual flag bits at known positions | N |

---

## 9. Address notation and edge cases

| Scenario | Tier | Pri |
|----------|------|-----|
| Address 0 (0-based spec) | 1 | M |
| Address 1 (first in 1-based display) | 1 | M |
| Max valid address for FC type | 1, 3 | S |
| Gap in register map → Illegal Data Address | 3, 4 | M |
| Qty=0 → Illegal Data Value (per spec) | 1, 3 | S |
| Qty causing overflow past max address | 1, 3 | M |
| Client displays 4xxxx notation correctly for FC03 | 1 (UI) | S |
| Client displays 3xxxx for FC04 | 1 (UI) | S |
| Client displays 1xxxx for FC02 | 1 (UI) | S |
| Client displays 0xxxx for FC01 | 1 (UI) | S |

---

## 10. Broadcast (unit ID 0)

| Scenario | Expected behavior | Tier | Pri |
|----------|-------------------|------|-----|
| Write FC with unit ID 0 | No response expected; client doesn't wait | 1, 4 | M |
| Read FC with unit ID 0 | Invalid per spec; client rejects before sending | 1 | S |
| Multiple servers on bus hear broadcast | All apply writes (not testable from single client) | — | N |
| Broadcast immediately followed by targeted request | Target responds; client doesn't confuse broadcast echo | 4 | S |

---

## 11. Multi-drop / multi-server on one bus (RTU only)

| Scenario | Tier | Pri |
|----------|------|-----|
| Target unit ID 1, other slave at unit ID 2 stays silent | 4 (needs 2nd server) | N |
| Target unit ID 2 with unit ID 1 responding to broadcasts | 4 | N |
| Client addresses unknown unit ID → Timeout (no server answers) | 4 | M |

Multi-drop is low priority unless Bothwire explicitly advertises multi-server support; needs two HIL boards or a second software server on the bus.

---

## 12. Recovery

After any failure, the next request must succeed. Every fault scenario gets a paired "recovery" assertion:

| After | Next request works? | Tier | Pri |
|-------|---------------------|------|-----|
| CrcError response | Yes | 4 | M |
| Timeout | Yes | 4 | M |
| Exception response | Yes | 1 | M |
| Disconnect + reconnect | Yes | 2, 4 | M |
| Truncated response | Yes, buffer flushed | 4 | M |
| Server resets mid-session | Yes, after reconnect | 2, 4 | S |

---

## 13. Polling interactions

| Scenario | Pri |
|----------|-----|
| Start polling, immediate stop — no orphan request in flight | M |
| Polling survives one transient timeout without stopping | M |
| Polling halts on persistent error (N consecutive failures) | S |
| Polling interval honored (no drift past ±10%) | S |
| Polling interval < request round-trip → backs off or overlaps? (policy decision) | S |
| Polling continues across a reconnect | S |

---

## 14. Priority summary — minimum viable test matrix

If everything above is aspirational, this is what **must** be covered before shipping:

1. All M rows from §2 (FCs) — mock transport (Tier 1), ~25 tests.
2. All M rows from §3 (exceptions) — mock (Tier 1), ~8 tests.
3. RTU CRC and ASCII LRC roundtrip — loopback (Tier 2), ~5 tests.
4. TCP MBAP roundtrip + transaction ID + length mismatch — loopback (Tier 2), ~5 tests.
5. Timeout + retry logic — mock (Tier 1), ~4 tests.
6. Single register value range (§8.1 all) — mock (Tier 1), 1 table-driven test.
7. Float32/Int32 × 4 word orders — mock (Tier 1), 1 table-driven test.
8. Disconnect → reconnect → next request works — loopback (Tier 2), 2 tests.
9. Broadcast semantics (§10) — mock (Tier 1), 2 tests.
10. One pymodbus end-to-end per FC (§Tier 3), ~9 tests.

**Total MVP: ~60 tests.** Matches the rollout estimate in `ModbusClientTesting-Rust.md`.

Everything in S and N priority rows lands incrementally as real bugs turn up or the HIL board comes online. Don't front-load N-tier work.
