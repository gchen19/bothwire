# Protocol Dictionary Decoder — Manual Testing & Coverage Guide

## How to Test

All tests use the **Decoder Simulator** ("Try It" button). For each dictionary:

1. **Settings → Decoders** tab → **Import Protocol Dictionary...** → select the JSON file from `docs/samples/`
2. **Decoder Settings** popover (per-session) → enable the decoder checkbox + **ANSI Color Injection**
3. Click **"Try It"** next to the decoder to open the simulator
4. Switch the simulator to **Text** or **Hex** mode as noted below
5. Paste the test data from this guide and verify the expected output

> **Note:** The auto-generated "Sample Messages" preset in the simulator won't match real protocol patterns — always use the test data below.

---

## Tier 1 — Full Coverage (dictionary handles everything)

These protocols are fully described by the JSON schema. Every message type is recognized, fields are extracted and labeled, value maps provide human-readable descriptions, and summary templates show at-a-glance information.

---

### 1. AT Commands (`at-modem.json`)

**Mode:** Text | **Framing:** Newline

**Why full coverage:** AT commands are line-based text with simple comma-delimited fields. The dictionary describes every command/response pattern, field meaning, and error code.

#### Test Data (paste into simulator, one message per line)

| Direction | Input | Expected Summary | Expected Color |
|-----------|-------|------------------|----------------|
| TX | `AT+CSQ` | `AT Command` | cyan |
| RX | `+CSQ: 15,99` | `Signal: RSSI=15, BER=99 (Unknown)` | green (network) |
| RX | `OK` | `OK` | green |
| TX | `AT+CREG=1` | `Set CREG` — Mode: 1 (Enable URC) | green (network) |
| RX | `+CREG: 1` | `URC: +CREG status=1 (Registered, home)` | green (network) |
| TX | `AT+CMGF=1` | `SMS Format` — Mode: 1 (Text mode) | magenta (sms) |
| RX | `+CPIN: READY` | `PIN Status` — Code: READY (SIM ready) | yellow (config) |
| RX | `+CME ERROR: 10` | `CME Error` — Code: 10 | red |
| RX | `ERROR` | `Error: ERROR` | red |

**What to verify:**
- [ ] TX lines classified as commands (cyan), RX as responses
- [ ] `+CSQ` response shows RSSI and BER fields with value map lookups
- [ ] `+CREG: 1` shows "Registered, home" in value map
- [ ] `+CME ERROR: 10` shows error code field (check error lookup: "SIM not inserted")
- [ ] ANSI color injection applies correct colors per category/message type
- [ ] Direction filtering: `+CSQ: 15,99` sent as TX should NOT match csq-resp (it's rx-only)

---

### 2. NMEA 0183 GPS (`nmea-gps.json`)

**Mode:** Text | **Framing:** Newline

**Why full coverage:** NMEA sentences are line-based, comma-delimited with a fixed prefix per sentence type. Field positions are standardized.

#### Test Data

| Direction | Input |
|-----------|-------|
| RX | `$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*47` |
| RX | `$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A` |
| RX | `$GPVTG,054.7,T,034.4,M,005.5,N,010.2,K*48` |

**Expected results:**

| Sentence | Summary | Key Fields |
|----------|---------|------------|
| GPGGA | `Fix: 4807.038N 01131.000E Q=1 (GPS Fix) Sats=08` | Time=123519, Alt=545.4 |
| GPRMC | `RMC: A (Active) Speed=022.4kn Course=084.4°` | Lat=4807.038, NS=N |
| GPVTG | (no template) | CourseTrue=054.7, SpeedKn=005.5 |

**What to verify:**
- [ ] Each sentence type recognized by `$GPxxx,` prefix
- [ ] Fields extracted by comma delimiter with correct indices
- [ ] Summary templates interpolate field values
- [ ] Quality field shows "GPS Fix" for value "1"
- [ ] Status field shows "Active" for value "A"

> **Note:** The built-in NMEA decoder already handles checksum validation. The dictionary decoder does NOT validate NMEA checksums — it focuses on field naming/labeling. Both can run simultaneously (the built-in decoder validates integrity; the dictionary decoder adds rich field names and value maps).

---

### 3. HL7 v2 (`hl7v2.json`)

**Mode:** Text | **Framing:** Newline

**Why full coverage:** HL7 v2 is pipe-delimited text with standardized segment types. Field positions are fixed per segment.

#### Test Data

| Direction | Input |
|-----------|-------|
| RX | `MSH\|^~\\&\|SendingApp\|SendingFac\|ReceivingApp\|ReceivingFac\|20230101120000\|\|ADT^A01\|MSG001\|P\|2.5` |
| RX | `PID\|1\|12345\|67890\|\|Doe^John\|\|19800101\|M` |
| RX | `OBX\|1\|NM\|8310-5^Body Temperature\|\|36.6\|Cel\|36.1-37.2\|N` |

**Expected results:**

| Segment | Summary | Key Fields |
|---------|---------|------------|
| MSH | `MSH: ADT^A01 from SendingApp` | Version=2.5, ProcessingID=P |
| PID | `PID: Doe^John` | Sex=M (Male), DOB=19800101 |
| OBX | `OBX: 8310-5^Body Temperature = 36.6 Cel` | RefRange=36.1-37.2, AbnormalFlags=N |

**What to verify:**
- [ ] Pipe delimiter works correctly (not comma)
- [ ] Summary templates interpolate across pipe-separated fields
- [ ] Sex field value map: "M" → "Male"
- [ ] OBX observation value and units extracted

---

### 4. Custom Sensor (`custom-sensor.json`)

**Mode:** Text | **Framing:** Newline

**Why full coverage:** Regex extraction with named capture groups — the most flexible text extraction method.

#### Test Data

| Direction | Input |
|-----------|-------|
| RX | `TEMP: 23.5 C` |
| RX | `HUM: 65.2%` |
| RX | `PRES: 1013.25` |
| RX | `STATUS: 0 All systems nominal` |
| RX | `STATUS: 2 Sensor fault on channel 3` |

**Expected results:**

| Message | Summary | Key Fields |
|---------|---------|------------|
| TEMP | `Temp: 23.5C` | value=23.5, unit=C (Celsius) |
| HUM | `Humidity: 65.2%` | value=65.2 |
| PRES | `Pressure: 1013.25 hPa` | value=1013.25 |
| STATUS (0) | (no template) | code=0 (OK), msg=All systems nominal |
| STATUS (2) | (no template) | code=2 (Error), msg=Sensor fault on channel 3 |

**What to verify:**
- [ ] Regex named groups extract values correctly
- [ ] Unit value map: "C" → "Celsius"
- [ ] Status code value map: "0" → "OK", "2" → "Error"
- [ ] Free-form text captured in `msg` group

---

## Tier 2 — Partial Coverage (works but has gaps)

These protocols are recognized at the message-type level — the decoder identifies what kind of message it is and extracts basic fields. However, certain protocol features (checksums, nested structures, variable-length option lists) are beyond what a static dictionary can describe.

---

### 5. Digi XBee API (`digi-xbee-api.json`)

**Mode:** Hex | **Framing:** ByteFlag (0x7E) with byte stuffing (0x7D/0x20)

**What works:** Frame type identification, basic field extraction from de-stuffed payload, byte stuffing/de-stuffing.

**What's missing:**
- No checksum validation (XBee frames end with a checksum byte; the decoder ignores it)
- Address fields not fully parsed (64-bit + 16-bit addresses are just raw hex)
- Payload data not decoded (application-layer content is opaque)

#### Test Data (paste as hex)

```
7E 00 05 08 01 44 4C 05 6C
```

This is an AT Command frame: frame type `0x08`, frame ID `0x01`, AT command "DL" (`0x44 0x4C`), parameter `0x05`.

**Expected:** Recognized as "AT Command", FrameType=08 (AT Command), FrameID=01

#### Test with byte stuffing

```
7E 00 04 08 01 7D 5E 7D 5D B5
```

After de-stuffing: `08 01 7E 7D` — the `7D 5E` becomes `0x7E` and `7D 5D` becomes `0x7D`.

**Expected:** Recognized as "AT Command" with de-stuffed payload

**What to verify:**
- [ ] Flag byte `0x7E` correctly delimits frames
- [ ] Byte de-stuffing: `7D 5E` → `7E`, `7D 5D` → `7D`
- [ ] Frame type byte matches correct message type
- [ ] Fields extracted by space-delimited hex byte index

#### Limitations to consider for dedicated importer

| Gap | Impact | Alternative |
|-----|--------|-------------|
| No checksum validation | Can't detect corrupted frames | Dedicated XBee decoder with checksum |
| No address parsing | 64-bit/16-bit addresses shown as raw hex | Dedicated decoder with address formatting |
| No payload interpretation | Application data is opaque bytes | Would need XBee profile definitions |
| No frame length validation | Length field in header not cross-checked | Dedicated decoder |

---

### 6. MQTT 3.1.1 (`mqtt-iot.json`)

**Mode:** Hex | **Framing:** LengthField (varint remaining length)

**What works:** Packet type identification via first-byte pattern, CONNECT/CONNACK fully parsed with sequential extraction (protocol name, level, flags, keep-alive, client ID).

**What's missing:**
- PUBLISH topic/payload not extracted (would need variable-length topic + QoS-dependent packet ID)
- SUBSCRIBE topic filters not parsed (variable-length topic list with QoS per topic)
- No QoS flag extraction from the fixed header nibble (defined but no bitfield extraction on hex data)
- Will message, username/password fields in CONNECT not parsed
- No session state tracking (QoS delivery requires stateful logic)

#### Test Data — CONNECT (paste as hex)

```
10 11 00 04 4D 51 54 54 04 02 00 3C 00 05 68 65 6C 6C 6F
```

Breakdown: `10` = CONNECT, `11` = remaining length 17, `00 04 4D 51 54 54` = "MQTT", `04` = level 4, `02` = clean session, `00 3C` = keepalive 60s, `00 05 68 65 6C 6C 6F` = client ID "hello"

**Expected:** `CONNECT: hello` — Protocol=MQTT, Level=4, Flags=0x02, Keep Alive=60, Client ID=hello

#### Test Data — CONNACK

```
20 02 00 00
```

**Expected:** `CONNACK` — Ack Flags=0, Return Code=0 (Accepted)

#### Test Data — PINGREQ / PINGRESP

```
C0 00
D0 00
```

**Expected:** `PINGREQ` (gray), `PINGRESP` (gray)

**What to verify:**
- [ ] Varint remaining length decoded correctly
- [ ] CONNECT sequential extraction: skip fixed header, decode varint, utf8_prefixed protocol name, uint8 level, uint8 flags, uint16be keepalive, utf8_prefixed client ID
- [ ] CONNACK return code value map: 0 → "Accepted"
- [ ] PUBLISH/SUBSCRIBE identified by pattern but no field extraction

#### Limitations to consider for dedicated importer

| Gap | Impact | Alternative |
|-----|--------|-------------|
| No PUBLISH topic/payload extraction | Most useful MQTT messages not fully decoded | Dedicated MQTT decoder |
| No QoS bitfield from fixed header | Can't distinguish QoS 0/1/2 | Bitfield on first byte (possible but not in sample) |
| No variable header parsing for SUB/UNSUB | Topic filter lists opaque | Dedicated decoder with loop/list support |
| No session state | Can't track QoS delivery lifecycle | Stateful engine beyond dictionary scope |
| No Will message parsing | CONNECT flags indicate Will but payload not extracted | Conditional field parsing needed |

---

### 7. Protobuf Sensor (`protobuf-sensor.json`)

**Mode:** Hex | **Framing:** LengthField (uint8 length prefix)

**What works:** Fixed-structure protobuf messages with known field order — varint tags and zigzag-encoded values decoded correctly.

**What's missing:**
- Only works for **known, fixed-structure** messages (must know field order ahead of time)
- No `.proto` file parsing — field names/types must be manually transcribed into the dictionary
- No repeated fields (protobuf arrays)
- No nested messages (embedded message types)
- No map fields
- No oneof support
- No packed repeated fields
- No unknown field skipping (if an unexpected tag appears, parsing breaks)
- No wire type awareness (varint vs fixed32 vs length-delimited determined solely by `encoding` in JSON, not by protobuf wire type)

#### Test Data (paste as hex)

```
06 08 4E 10 82 01
```

Breakdown: `06` = 6 bytes payload, `08` = field 1 varint tag, `4E` = zigzag value 39 (raw varint 78, zigzag decode: 39), `10` = field 2 varint tag, `82 01` = varint 130

Wait — let me recalculate. Zigzag: varint `4E` = 78, zigzag decode = `(78 >> 1) ^ -(78 & 1)` = `39 ^ 0` = 39.

**Expected:** `Sensor: temp=39 humidity=130` — Tag 1=8, Temperature=39 (zigzag), Tag 2=16, Humidity=130 (varint)

#### Test with negative temperature (zigzag)

```
06 08 09 10 37
```

`09` = varint 9, zigzag decode = `(9 >> 1) ^ -(9 & 1)` = `4 ^ -1` = -5

**Expected:** Temperature=-5, Humidity=55

**What to verify:**
- [ ] Length-prefixed framing: first byte = payload length
- [ ] Sequential extraction consumes fields in order
- [ ] Varint decoding (multi-byte: `82 01` = 130)
- [ ] Zigzag decoding (signed integers)
- [ ] Skip encoding consumes the length byte without output

#### Limitations to consider for `.proto` file importer

| Gap | Impact | Alternative |
|-----|--------|-------------|
| No `.proto` parsing | Must manually write dictionary JSON for each message type | Import `.proto` file → auto-generate dictionary |
| No repeated fields | Can't decode arrays/lists | `.proto` importer with loop unrolling or dedicated decoder |
| No nested messages | Embedded messages are opaque bytes | Recursive decoder needed |
| No map fields | Key-value maps not supported | Dedicated protobuf decoder |
| No oneof | Conditional fields break sequential parsing | Wire-type-aware parser needed |
| No unknown field skipping | Unexpected fields corrupt parse state | Wire-type-based skip logic needed |
| No packed encoding | Packed repeated primitives treated as single varint | Dedicated decoder |

**Recommendation:** For real protobuf usage, import `.proto` files and compile them into dictionary definitions (handling only the known message types with fixed field orders), or build a dedicated protobuf decoder that uses the `.proto` schema for full wire-type-aware parsing.

---

## Tier 3 — Identification Only (recognizes messages, minimal extraction)

These protocols can be framed and message types identified, but the dictionary schema lacks features needed for deep field extraction.

---

### 8. Modbus ASCII (not in samples, but supportable)

**What would work:** `startEnd` framing (`:` to `\r\n`), function code identification, basic address/value fields.

**What's missing:** LRC checksum validation (the built-in Modbus ASCII decoder already handles this). Use the built-in decoder; a dictionary would add nothing over it.

### 9. LDAP / SNMP (ASN.1 BER-encoded)

**What would work:** `lengthField` framing with `ber` encoding can frame top-level messages. `ber_tlv` field encoding can extract the first level of TLV.

**What's missing:**
- Multi-byte BER tags (only 1-byte tags supported)
- Recursive TLV nesting (LDAP messages are deeply nested)
- OID decoding (SNMP OIDs need special parsing)
- Constructed vs primitive type awareness

**Recommendation:** Dedicated ASN.1/BER decoder that understands the recursive structure. Dictionary could identify message types (e.g., LDAP BindRequest vs SearchRequest) but not extract nested fields.

### 10. TLS/SSL Records

**What would work:** `lengthField` framing (5-byte header: content type + version + uint16be length). Content type and version identification.

**What's missing:** Everything after the record header is encrypted. Decoding TLS requires key material and cipher state — fundamentally beyond any passive decoder.

**Recommendation:** Only useful for identifying record types (handshake/application data/alert/change cipher spec) and TLS version. A dictionary can do this, but there's nothing more to extract.

---

## Coverage Summary

| Protocol | Tier | Framing | Extraction | What Works | What's Missing |
|----------|------|---------|------------|------------|----------------|
| **AT Commands** | 1 — Full | newline | delimiter | Commands, responses, fields, value maps, error codes | Nothing |
| **NMEA 0183** | 1 — Full | newline | delimiter | All sentence types, all fields, value maps | Checksum validation (use built-in decoder alongside) |
| **HL7 v2** | 1 — Full | newline | delimiter (pipe) | MSH/PID/OBX segments, all fields | Sub-component parsing (HL7 has `^` sub-delimiters) |
| **Custom text** | 1 — Full | newline | regex | Any text protocol with named capture groups | Nothing (regex is very flexible) |
| **FTP/SMTP/POP3** | 1 — Full | newline | delimiter (space) | Commands + response codes | Multi-line responses (e.g., `354` data mode) |
| **Digi XBee API** | 2 — Partial | byteFlag + stuffing | delimiter (hex) | Frame type ID, basic fields, de-stuffing | Checksum, address parsing, payload decode |
| **MQTT** | 2 — Partial | lengthField (varint) | sequential | CONNECT/CONNACK fully parsed | PUBLISH topic, SUBSCRIBE filters, QoS flags |
| **Protobuf** | 2 — Partial | lengthField | sequential (varint/zigzag) | Fixed-structure messages with known field order | `.proto` parsing, repeated/nested/map fields, wire types |
| **Modbus ASCII** | 3 — Use built-in | startEnd | index | Frame detection | LRC validation (built-in decoder does this) |
| **Modbus RTU/TCP** | 3 — Use built-in | lengthField/binary | index | Frame detection | CRC validation (built-in decoder does this) |
| **LDAP/SNMP** | 3 — ID only | lengthField (ber) | ber_tlv (1 level) | Message-level framing | Recursive TLV, multi-byte tags, OID decode |
| **TLS/SSL** | 3 — ID only | lengthField | index | Record type + version | Encrypted payload (fundamentally opaque) |

---

## Protocols That Would Benefit from Dedicated Import/Decode

These are the protocols where the dictionary approach hits structural limitations, and an alternative import mechanism would provide significantly better coverage:

### 1. Protocol Buffers — Import `.proto` files

**Why:** Protobuf's wire format is self-describing (wire types encode how to skip unknown fields), and `.proto` files define the complete schema. A `.proto` importer could:
- Parse field numbers, types, and names automatically
- Handle repeated fields, nested messages, oneofs, maps
- Generate dictionary entries for each message type
- Use wire-type-aware parsing instead of blind sequential consumption

**Approach:** `protoc --descriptor_set_out` generates a binary descriptor, or parse `.proto` text directly. Convert to dictionary entries for known messages; use wire-type skipping for unknown fields.

### 2. MQTT — Dedicated stateful decoder

**Why:** MQTT packet structures vary by packet type (PUBLISH has variable topic length + optional packet ID based on QoS; SUBSCRIBE has a list of topic/QoS pairs). A dedicated decoder could:
- Parse the fixed header byte for packet type + flags (DUP, QoS, RETAIN)
- Handle variable headers per packet type
- Decode PUBLISH topic + payload
- Decode SUBSCRIBE/UNSUBSCRIBE topic filter lists
- Track QoS delivery state (optional)

**Approach:** Built-in `MQTTDecoder` class (like the existing Modbus decoders) with per-packet-type parsing logic.

### 3. XBee / Digi API — Import device profile

**Why:** XBee API frames have a fixed structure per frame type, but the full set of frame types and their field layouts is large. A device profile import could:
- Define all frame types with complete field layouts
- Validate checksums
- Format 64-bit and 16-bit addresses
- Decode AT command names and parameter values

**Approach:** Import a Digi device XML profile (or simplified JSON equivalent) that maps frame type IDs to field definitions. The dictionary approach could work if samples were more complete, but checksum validation requires code.

### 4. ASN.1/BER protocols (LDAP, SNMP, X.509) — Dedicated BER decoder

**Why:** ASN.1 BER encoding is recursive — tags, lengths, and values can nest arbitrarily deep. The dictionary's `ber_tlv` encoding only handles one level.

**Approach:** Dedicated `BERDecoder` that recursively walks the TLV tree, with optional MIB/schema files for SNMP OID resolution.

---

## Simulator Limitations

The "Try It" simulator's auto-generated "Sample Messages" preset creates test data from message labels (e.g., `"Signal Quality: sample"`), which **won't match the actual regex patterns** (e.g., `^\\+CSQ:\\s*`). Always paste real protocol data manually using the test data in this guide.

For hex-mode protocols (MQTT, protobuf, XBee), switch the simulator to **Hex mode** before pasting test data.
