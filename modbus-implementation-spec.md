# Modbus Implementation Spec
## For: macOS Serial Terminal Emulator (Swift/SwiftUI)

This document describes the full Modbus implementation required for the app. It is intended as a planning and execution guide for an AI coding agent.

---

## Overview

Three transport modes must be supported, all sharing the same Modbus protocol logic above the transport layer:

| Mode | Wire Protocol | Framing | Typical Use Case |
|------|--------------|---------|-----------------|
| **Serial RTU** | RS-485 via USB-serial adapter | Raw binary + CRC16 | Direct device connection at bench |
| **Modbus TCP** | TCP socket, default port 502 | MBAP header + PDU, no CRC | Modern PLCs, Ethernet-native devices |
| **TCP Tunnel (RTU over TCP)** | TCP socket, arbitrary port | Raw RTU frames + CRC16 | Legacy RS-485 behind Moxa/Lantronix device servers |

The architecture must cleanly separate transport from protocol so that all Modbus master logic is transport-agnostic.

---

## Architecture

### Transport Abstraction

Define a protocol that all three transports implement:

```swift
protocol ModbusTransport: AnyObject {
    func connect() async throws
    func disconnect() async
    func send(_ bytes: [UInt8]) async throws
    func receive(count: Int, timeout: TimeInterval) async throws -> [UInt8]
    var isConnected: Bool { get }
}
```

### Concrete Transport Implementations

**SerialRTUTransport**
- Wraps `ORSSerialPort` (or IOKit termios directly)
- Configurable: port path, baud rate, data bits, stop bits, parity
- Must implement inter-frame gap timing per Modbus RTU spec (3.5 character times of silence between frames)
- Appends CRC16 to outgoing frames, validates and strips CRC from incoming frames

**ModbusTCPTransport**
- Opens TCP socket to host:port (default 502)
- Wraps PDU in 6-byte MBAP header on send
- Strips and validates MBAP header on receive
- Manages transaction ID counter (auto-incrementing UInt16, wraps at 0xFFFF)
- No CRC — TCP provides its own integrity
- Uses Swift's `Network.framework` (NWConnection) for socket management

**TCPTunnelTransport**
- Opens TCP socket to host:port (arbitrary port, commonly 4001, 4002, 10001 depending on device server brand)
- Sends raw RTU frames including CRC16 — identical wire format to SerialRTUTransport
- No MBAP header
- Receive uses timeout-based framing detection (same 3.5 char time heuristic, adapted for network latency)
- This is NOT the same as Modbus TCP — must be a distinct transport type, labeled clearly in UI

### MBAP Header Structure (Modbus TCP only)

```
Byte 0-1: Transaction Identifier (big-endian, auto-increment)
Byte 2-3: Protocol Identifier (always 0x0000)
Byte 4-5: Length (number of following bytes, big-endian)
Byte 6:   Unit Identifier (slave address, 0xFF if not used)
Byte 7+:  PDU (function code + data)
```

### CRC16 (RTU modes only)

Standard Modbus CRC16 — polynomial 0x8005, initial value 0xFFFF, reflected input and output. Append as little-endian (low byte first) to outgoing frames. Validate on incoming frames before processing.

```swift
func crc16(_ data: [UInt8]) -> UInt16 {
    var crc: UInt16 = 0xFFFF
    for byte in data {
        crc ^= UInt16(byte)
        for _ in 0..<8 {
            if crc & 0x0001 != 0 {
                crc = (crc >> 1) ^ 0xA001
            } else {
                crc >>= 1
            }
        }
    }
    return crc
}
```

---

## Modbus Master Logic

### ModbusMaster Class

Transport-agnostic. Takes a `ModbusTransport` at init. All public methods are async and throw on error.

```swift
class ModbusMaster {
    init(transport: ModbusTransport)

    // Coils (FC01, FC05, FC15)
    func readCoils(slave: UInt8, start: UInt16, count: UInt16) async throws -> [Bool]
    func writeSingleCoil(slave: UInt8, address: UInt16, value: Bool) async throws
    func writeMultipleCoils(slave: UInt8, start: UInt16, values: [Bool]) async throws

    // Discrete Inputs (FC02) — read only
    func readDiscreteInputs(slave: UInt8, start: UInt16, count: UInt16) async throws -> [Bool]

    // Holding Registers (FC03, FC06, FC16)
    func readHoldingRegisters(slave: UInt8, start: UInt16, count: UInt16) async throws -> [UInt16]
    func writeSingleRegister(slave: UInt8, address: UInt16, value: UInt16) async throws
    func writeMultipleRegisters(slave: UInt8, start: UInt16, values: [UInt16]) async throws

    // Input Registers (FC04) — read only
    func readInputRegisters(slave: UInt8, start: UInt16, count: UInt16) async throws -> [UInt16]

    // Diagnostics
    func readExceptionStatus(slave: UInt8) async throws -> UInt8  // FC07
}
```

### Supported Function Codes

| FC | Name | Direction |
|----|------|-----------|
| 0x01 | Read Coils | Master → Slave → Response |
| 0x02 | Read Discrete Inputs | Master → Slave → Response |
| 0x03 | Read Holding Registers | Master → Slave → Response |
| 0x04 | Read Input Registers | Master → Slave → Response |
| 0x05 | Write Single Coil | Master → Slave → Echo |
| 0x06 | Write Single Register | Master → Slave → Echo |
| 0x0F (15) | Write Multiple Coils | Master → Slave → Response |
| 0x10 (16) | Write Multiple Registers | Master → Slave → Response |
| 0x07 | Read Exception Status | Master → Slave → Response |

### Exception Handling

If the slave returns a response with the high bit of the function code set (e.g. FC 0x83 for a failed FC 0x03 request), parse the exception code and throw a typed error:

```swift
enum ModbusException: UInt8, Error {
    case illegalFunction         = 0x01
    case illegalDataAddress      = 0x02
    case illegalDataValue        = 0x03
    case serverDeviceFailure     = 0x04
    case acknowledge             = 0x05
    case serverDeviceBusy        = 0x06
    case memoryParityError       = 0x08
    case gatewayPathUnavailable  = 0x0A
    case gatewayTargetFailed     = 0x0B
}
```

### Timeout and Retry

- Configurable response timeout (default 1000ms for serial, 3000ms for TCP)
- Configurable retry count (default 2 retries on timeout)
- On CRC error: do not retry — surface as a distinct error type (indicates noise/wiring problem, retrying masks the real issue)
- On timeout: retry up to configured count, then throw `ModbusError.timeout`

---

## Register Data Interpretation

Raw register values are `UInt16`. The UI must support displaying them in multiple interpretations since the meaning depends entirely on the device being queried:

| Display Format | Description |
|---------------|-------------|
| Unsigned 16-bit | Raw `UInt16`, 0–65535 |
| Signed 16-bit | Interpreted as `Int16`, -32768–32767 |
| Hex | `0x1A2B` format |
| Binary | 16-bit binary string, useful for packed bit fields |
| 32-bit Float | Two consecutive registers combined as IEEE 754 float (big-endian and little-endian word order variants) |
| 32-bit Unsigned | Two consecutive registers as UInt32 |
| 32-bit Signed | Two consecutive registers as Int32 |

Word order for 32-bit types must be configurable — some devices use big-endian word order (high register first), others use little-endian word order (low register first). This is a common source of confusion and must be explicit in the UI.

---

## UI: Modbus Master Panel

This is a structured UI panel that sits alongside (or replaces) the terminal view when in Modbus mode. It is not a raw terminal — it is a form-based instrument similar to ModScan.

### Connection Configuration

Fields required per connection type:

**Serial RTU:**
- Port (dropdown of available serial ports)
- Baud rate (dropdown: 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200)
- Data bits (7 or 8)
- Parity (None, Even, Odd)
- Stop bits (1 or 2)
- Response timeout (ms)
- Retry count

**Modbus TCP:**
- Host (IP or hostname)
- Port (default 502)
- Unit ID (default 1, range 0–255; note: 0xFF is valid for broadcast)
- Connection timeout (ms)
- Response timeout (ms)

**TCP Tunnel (RTU over TCP):**
- Host (IP or hostname)
- Port (no default — user must know their device server's configured port)
- Slave address (equivalent to serial RTU slave address)
- Response timeout (ms, suggest higher default ~3000ms for network latency)
- Label clearly in UI as "TCP Tunnel (Raw RTU)" to distinguish from Modbus TCP

### Request Form

- Slave address / Unit ID (1–247 for RTU; 0–255 for TCP)
- Function code (dropdown showing FC name + number)
- Start address (decimal or hex input, user-selectable)
- Quantity (number of coils or registers to read/write)
- For write operations: value input(s)

Address display convention: many Modbus tools display addresses with a 1-based offset (so register 0 is shown as "40001" in the traditional 5-digit notation). Support both raw 0-based addressing and the traditional 4xxxx/3xxxx/0xxxx/1xxxx notation, with a toggle to switch.

### Register Table

Display read results in a scrollable table with columns:

| Address | Raw (Hex) | Raw (Dec) | Interpreted Value | Notes |
|---------|-----------|-----------|-------------------|-------|
| 40001 | 0x1A2B | 6699 | 66.99 (÷100) | — |

- Interpreted value column uses the selected display format
- Allow inline editing of holding register values — click a cell, enter value, sends FC06 or FC16
- Allow user to annotate register addresses with a label (stored per device profile)
- Highlight changed values between polls (flash or color indicator)

### Polling

- Manual poll (single request on button press)
- Auto-poll at configurable interval (100ms minimum to avoid bus flooding)
- Poll multiple address ranges in sequence (add multiple "scan groups" per connection)
- Display last poll timestamp and response time (ms)

### Raw Frame Log

Below the register table, a collapsible panel showing the raw bytes of each request and response in hex, with parsed field annotations:

```
TX: 01 03 00 6B 00 03 F6 0E
    [SA][FC][  Start  ][ Qty ][  CRC  ]

RX: 01 03 06 02 2B 00 00 00 64 B3 57
    [SA][FC][BC][  Reg1  ][  Reg2  ][  Reg3  ][  CRC  ]
```

This is critical for debugging — it lets the user see exactly what's on the wire.

---

## Device Profiles

Save and recall all connection parameters plus register annotations as named profiles. Stored as JSON in the app's Application Support directory. Fields:

```json
{
  "name": "Pump Controller #3",
  "transport": "serial_rtu",
  "connection": {
    "port": "/dev/tty.usbserial-A10JFGL4",
    "baud": 9600,
    "parity": "none",
    "dataBits": 8,
    "stopBits": 1
  },
  "slaveAddress": 3,
  "scanGroups": [
    { "fc": 3, "start": 0, "count": 10, "pollIntervalMs": 1000 }
  ],
  "registerLabels": {
    "0": "Motor Speed RPM",
    "1": "Motor Current A",
    "2": "Fault Code"
  },
  "displayFormat": "signed16"
}
```

---

## Modbus Slave Simulator

A companion mode (separate tab or window) that makes the app respond to incoming Modbus requests. Required for testing the master implementation without hardware, and useful as a standalone tool.

- Configurable slave address
- Supports all four data tables: coils, discrete inputs, holding registers, input registers
- Pre-populate register values manually or via a simple import (CSV: address, value)
- Respond correctly to all supported function codes
- Return configurable exception codes for specific addresses (for error handling tests)
- Available over serial (RTU) and TCP — useful for running master on one virtual port, slave on the other via socat pair
- Display a live log of received requests and sent responses

---

## Testing Plan

### Unit Tests (no hardware required)

- CRC16 calculation: test vectors from the Modbus spec
- MBAP header construction and parsing
- PDU encoding for each function code
- Exception response parsing
- Register value interpretation (float word order variants especially)

### Integration Tests (socat virtual serial pair)

```bash
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Output: /dev/ttys004 and /dev/ttys005
```

- Connect app master to one PTY, slave simulator (built-in or diagslave) to the other
- Test each function code round-trip
- Test timeout behavior (close slave, verify master throws timeout after configured interval)
- Test CRC error handling (inject corrupt bytes via a Python script in the middle)
- Test retry logic

### Integration Tests (Modbus TCP — localhost)

- Run pymodbus server on localhost:502
- Connect app TCP transport to 127.0.0.1:502
- Same functional tests as serial
- Test transaction ID wrapping at 0xFFFF

### pymodbus simulator snippet for testing

```python
from pymodbus.server import StartTcpServer
from pymodbus.datastore import ModbusSlaveContext, ModbusServerContext
from pymodbus.datastore import ModbusSequentialDataBlock

store = ModbusSlaveContext(
    di=ModbusSequentialDataBlock(0, [1]*100),
    co=ModbusSequentialDataBlock(0, [1]*100),
    hr=ModbusSequentialDataBlock(0, list(range(100))),
    ir=ModbusSequentialDataBlock(0, list(range(100)))
)
context = ModbusServerContext(slaves=store, single=True)
StartTcpServer(context=context, address=("localhost", 5020))
```

Use port 5020 for testing (avoids needing sudo for port 502).

### Hardware Validation (before shipping)

Minimum required:
- USB-RS485 adapter (FTDI-based recommended) + any real Modbus RTU slave device, or
- ESP32 running a Modbus RTU slave sketch (cheap, controllable, good for edge case testing)
- Validate all three transport modes against real devices
- Test with at least two different device brands (response timing and quirks vary)

---

## Dependencies

| Dependency | Purpose | Notes |
|-----------|---------|-------|
| `ORSSerialPort` | Serial port I/O | Swift-friendly wrapper around IOKit; well maintained |
| `Network.framework` | TCP socket management | Apple native, no third-party needed |
| None for Modbus protocol | Implement from spec | The protocol itself is simple enough to implement directly; third-party Modbus libraries for Swift are sparse and not worth the dependency |

---

## Implementation Order (Suggested)

1. CRC16 utility function + unit tests
2. `ModbusTransport` protocol definition
3. PDU encoder/decoder for FC01–FC07, FC0F, FC10
4. Exception response parser
5. `ModbusMaster` class wiring it together with timeout/retry
6. `SerialRTUTransport` (can test immediately with socat)
7. `ModbusTCPTransport` (can test immediately with pymodbus on localhost)
8. `TCPTunnelTransport` (shares RTU framing with serial transport)
9. Register table UI + polling loop
10. Raw frame log panel
11. Device profile save/load
12. Slave simulator mode
13. Address notation toggle (raw vs 4xxxx style)
14. 32-bit float / multi-register interpretation
