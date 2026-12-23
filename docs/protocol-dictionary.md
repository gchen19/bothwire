# Protocol Dictionary Decoder

The Protocol Dictionary Decoder is a JSON schema-driven decoder that can describe **any** protocol: AT commands, NMEA GPS, HL7 health messages, Modbus ASCII, MQTT, protobuf, HDLC/PPP, custom sensor protocols, and more.

## Quick Start

1. Create a JSON file with `"type": "protocol-dictionary"` (see examples below)
2. In Bothwire, go to **Settings → Decoders → Import Protocol Dictionary...**
3. Select your JSON file
4. Enable the decoder in the per-session **Decoder Settings** popover

Sample dictionaries are provided in `docs/samples/`.

## JSON Schema

```json
{
  "type": "protocol-dictionary",
  "name": "Display Name",
  "description": "Optional description",
  "version": "1.0",
  "vendor": "Optional vendor name",

  "framing": { ... },
  "protocol": { ... },
  "categories": { ... },
  "messageTypes": [ ... ],
  "errors": { ... }
}
```

### Top-Level Fields

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `type` | string | Yes | Must be `"protocol-dictionary"` |
| `name` | string | Yes | Display name for the decoder |
| `description` | string | No | Description shown in settings |
| `version` | string | No | Schema version |
| `vendor` | string | No | Vendor/manufacturer (shown in UI) |
| `framing` | object | No | How message boundaries are detected (default: newline) |
| `protocol` | object | No | Protocol-level defaults |
| `categories` | object | No | Named categories with colors |
| `messageTypes` | array | Yes | Ordered array of message type definitions |
| `errors` | object | No | Error code lookup tables |

---

## Framing

Controls how the decoder detects message boundaries in the byte stream.

```json
"framing": {
  "method": "newline"
}
```

| Method | Description | Use Cases |
|--------|-------------|-----------|
| `"newline"` | Split on `\r\n` or `\n` (default) | AT commands, NMEA, HL7, FTP, SMTP |
| `"startEnd"` | Accumulate from `startPattern` to `endPattern` | Modbus ASCII (`:` to `\r\n`) |
| `"regex"` | Apply `endPattern` regex to buffer, emit matches | Custom patterns |
| `"byteFlag"` | Frame delimiter byte (e.g., `0x7E` for HDLC) | HDLC, PPP, Digi XBee API |
| `"lengthField"` | Fixed header + length field → payload | MQTT, Modbus TCP, protobuf streams |

### Byte-Flag Framing with Byte Stuffing

For binary protocols that use a flag byte as frame delimiter with escape sequences:

```json
"framing": {
  "method": "byteFlag",
  "flagByte": "0x7E",
  "byteStuffing": {
    "escapeChar": "0x7D",
    "xorMask": "0x20"
  }
}
```

The de-stuffed payload is hex-encoded (space-separated) for regex matching: `"01 03 00 00 00 01"`.

### Length-Field Framing

For length-prefixed binary protocols:

```json
"framing": {
  "method": "lengthField",
  "lengthField": {
    "headerSize": 2,
    "lengthOffset": 1,
    "lengthEncoding": "uint8",
    "lengthAdjust": 0
  }
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `headerSize` | int | Yes | Fixed header bytes to read first |
| `lengthOffset` | int | Yes | Byte offset of length field in header |
| `lengthEncoding` | string | No | `"uint8"` (default), `"uint16be"`, `"uint16le"`, `"uint32be"`, `"varint"`, `"ber"` |
| `lengthAdjust` | int | No | Value added to decoded length (default 0) |

**MQTT example** (1 byte type + varint remaining length):
```json
"lengthField": {
  "headerSize": 1,
  "lengthOffset": 1,
  "lengthEncoding": "varint",
  "lengthAdjust": 0
}
```

---

## Protocol Settings

Protocol-level defaults for field extraction:

```json
"protocol": {
  "delimiter": ",",
  "quoteChar": "\"",
  "caseSensitive": false
}
```

| Field | Default | Description |
|-------|---------|-------------|
| `delimiter` | `","` | Default field separator |
| `quoteChar` | `"\""` | Quote character for escaping delimiters |
| `caseSensitive` | `false` | Whether regex matching is case-sensitive |

---

## Categories

Named groups with colors for organizing message types:

```json
"categories": {
  "network": { "label": "Network", "color": "cyan" },
  "sim": { "label": "SIM", "color": "magenta" }
}
```

Available colors: `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `gray`.

---

## Message Types

Ordered array — **first match wins**. Each entry defines how to recognize and parse a message.

```json
"messageTypes": [
  {
    "id": "csq-resp",
    "label": "Signal Quality",
    "pattern": "^\\+CSQ:\\s*",
    "direction": "rx",
    "category": "network",
    "color": "green",
    "summaryTemplate": "Signal: {RSSI} dBm",
    "extraction": {
      "method": "delimiter",
      "prefixPattern": "^\\+CSQ:\\s*",
      "delimiter": ","
    },
    "fields": [
      {
        "name": "RSSI",
        "label": "Signal Strength",
        "index": 0,
        "values": { "0": "≤ -113 dBm", "99": "Unknown" }
      },
      {
        "name": "BER",
        "index": 1,
        "values": { "99": "Unknown" }
      }
    ]
  }
]
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `id` | string | Yes | Unique ID within dictionary |
| `label` | string | Yes | Display label |
| `pattern` | string | Yes | Regex to match the message |
| `direction` | string | No | `"tx"`, `"rx"`, or null (both) |
| `category` | string | No | References a key in `categories` |
| `color` | string | No | Override color |
| `summaryTemplate` | string | No | Template with `{fieldName}` and `{__raw__}` |
| `extraction` | object | No | How to extract fields |
| `fields` | array | No | Field definitions |

---

## Extraction Methods

### Delimiter Extraction (default)

Split the message by a delimiter after stripping a prefix:

```json
"extraction": {
  "method": "delimiter",
  "prefixPattern": "^\\+CSQ:\\s*",
  "delimiter": ","
}
```

### Regex Extraction

Use named capture groups:

```json
"extraction": {
  "method": "regex",
  "pattern": "TEMP=(?P<temp>[\\d.]+)C\\s+HUM=(?P<hum>[\\d.]+)%"
}
```

### Sequential Extraction

For binary protocols — fields are consumed in order by their encoding:

```json
"extraction": { "method": "sequential" },
"fields": [
  { "name": "tag1", "encoding": "varint" },
  { "name": "temperature", "encoding": "varint" },
  { "name": "tag2", "encoding": "varint" },
  { "name": "humidity", "encoding": "varint" }
]
```

---

## Fields

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `name` | string | Yes | Machine name (for `{name}` in templates) |
| `label` | string | No | Display label (defaults to name) |
| `index` | int | Yes* | 0-based position (* ignored for sequential) |
| `description` | string | No | Detail text |
| `values` | dict | No | Value → description lookup |
| `color` | string | No | Field-level color override |
| `byteCount` | int | No | Bytes to combine (default 1, big-endian) |
| `bits` | object | No | Bitfield extraction: `{ "offset": N, "length": N }` |
| `format` | string | No | Display: `"decimal"`, `"hex"`, `"binary"`, `"ascii"` |
| `encoding` | string | No | Byte interpretation (see below) |

### Field Encodings

| Encoding | Size | Description |
|----------|------|-------------|
| `"raw"` | varies | Raw string value (default) |
| `"uint8"` | 1 byte | Unsigned 8-bit integer |
| `"uint16be"` / `"uint16le"` | 2 bytes | Unsigned 16-bit integer |
| `"uint32be"` / `"uint32le"` | 4 bytes | Unsigned 32-bit integer |
| `"varint"` | 1-10 bytes | Protobuf-style variable-length integer |
| `"zigzag"` | 1-10 bytes | Protobuf ZigZag signed integer |
| `"float32le"` | 4 bytes | IEEE 754 single-precision float |
| `"float64le"` | 8 bytes | IEEE 754 double-precision float |
| `"utf8"` | `byteCount` bytes | UTF-8 string |
| `"utf8_prefixed"` | 2+N bytes | Length-prefixed UTF-8 string (2-byte BE length + N bytes) |
| `"ber_tlv"` | variable | ASN.1 BER Tag-Length-Value |
| `"skip"` | `byteCount` bytes | Consume bytes without output |

### Bitfield Extraction

Extract specific bits from a byte:

```json
{
  "name": "type",
  "index": 0,
  "bits": { "offset": 4, "length": 4 },
  "format": "hex",
  "values": { "1": "CONNECT", "2": "CONNACK" }
}
```

| Example | `bits` | Extracts |
|---------|--------|----------|
| High nibble | `{"offset": 4, "length": 4}` | Bits 7-4 → 0x0-0xF |
| Low nibble | `{"offset": 0, "length": 4}` | Bits 3-0 → 0x0-0xF |
| Single bit | `{"offset": 2, "length": 1}` | 0 or 1 |

---

## Error Codes

Optional error code lookup tables organized by family:

```json
"errors": {
  "CME": {
    "10": "SIM not inserted",
    "11": "SIM PIN required",
    "30": "No network service"
  },
  "CMS": {
    "500": "Unknown error"
  }
}
```

---

## Examples

### AT Modem (text, newline-framed)

See `docs/samples/at-modem.json` — Hayes AT commands with +CSQ/+CREG field extraction, OK/ERROR classification, CME/CMS error codes.

### NMEA GPS (text, comma-delimited)

See `docs/samples/nmea-gps.json` — GPGGA/GPRMC/GPVTG sentences with field names and summary templates.

### HL7 v2 (text, pipe-delimited)

See `docs/samples/hl7v2.json` — MSH/PID/OBX segments with pipe delimiter.

### Digi XBee API (binary, byte-flag framed)

See `docs/samples/digi-xbee-api.json` — 0x7E flag byte, 0x7D/0x20 byte stuffing, API frame types.

### MQTT (binary, length-field framed)

See `docs/samples/mqtt-iot.json` — Varint remaining length, packet type bitfields, utf8_prefixed topics.

### Protobuf Sensor (binary, sequential extraction)

See `docs/samples/protobuf-sensor.json` — Varint/zigzag field encodings, sequential consumption.

### Custom Sensor (text, regex extraction)

See `docs/samples/custom-sensor.json` — Named capture groups for temperature/humidity readings.

---

## Legacy AT Dictionary Migration

Files with `"type": "at-dictionary"` (from the older AT Dictionary Decoder) are automatically converted to the new format at load time. The conversion:

- `commands` dict entries become `messageTypes` array entries
- Direction detection: patterns starting with `^AT` → TX, `^\\+` responses → RX
- Fields are mapped from the legacy format
- Error codes are preserved

No manual conversion needed — just import the old file.

---

## Protocol Coverage

| Protocol | Framing | Extraction | Notes |
|----------|---------|------------|-------|
| AT commands | newline | delimiter | Full: named fields, value maps, error codes |
| NMEA 0183 | newline | delimiter | Full: sentence parsing, field names |
| HL7 v2 | newline | delimiter (pipe) | Full: MSH/PID/OBX segments |
| Modbus ASCII | startEnd | index | Full: `:` to `\r\n` framing |
| Modbus TCP | lengthField | index + bitfields | Full: MBAP header + PDU |
| HDLC/PPP | byteFlag + stuffing | index + bitfields | Full: byte de-stuffing, CRC field |
| Digi XBee API | byteFlag + stuffing | sequential | Full: API frame types |
| MQTT | lengthField (varint) | bitfields + utf8_prefixed | Full: packet types, QoS, topics |
| Protobuf | lengthField | sequential + varint | Known structures only |
| FTP/POP3/SMTP | newline | delimiter | Full: commands + response codes |
| Custom binary | byteFlag or lengthField | index + bitfields | Any fixed-structure binary |
| Custom text | newline or startEnd | delimiter or regex | Any text protocol |
