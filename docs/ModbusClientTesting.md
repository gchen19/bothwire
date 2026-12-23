# Modbus Client Testing Guide

How to test the Modbus Client feature in Bothwire.

## Unit Tests (No Hardware Required)

Run the full test suite:

```bash
xcodegen generate
xcodebuild test -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS'
```

The Modbus-related test files cover:

| File | What it tests |
|------|---------------|
| `ModbusClientTests.swift` | All function codes (FC01–FC10), exception handling, retries, timeouts, register interpretation, word orders, frame construction |
| `ModbusDecoderTests.swift` | Passive RTU/ASCII decoders, CRC16/LRC, PDU field parsing |

These tests use a `MockModbusTransport` — no serial port or network required.

## Smoke Test — Local Simulator (No Hardware)

Use the built-in Decoder Simulator to verify the UI renders correctly:

1. Build and run Bothwire
2. Click **+** → select **Modbus Client** tab
3. Set Transport to **Serial RTU**
4. If no serial port is available, use `socat` to create a virtual pair:
   ```bash
   brew install socat
   socat -d -d pty,raw,echo=0 pty,raw,echo=0
   # Note the two /dev/ttys.X paths printed
   ```
5. Select one of the `socat` ports, set baud rate to 9600, click **Connect**
6. Verify the UI shows:
   - Request form with FC picker, address, quantity fields
   - Empty results table with "No Data" placeholder
   - Toolbar with Poll, Frame Log, connection status, Reconnect
7. Click **Send** — it will timeout (no server on the other end), verify the error displays in the results area

## Testing with a Real Modbus Device

### Serial RTU (Most Common)

**Hardware needed:** USB-to-RS485 adapter + any Modbus RTU device (power meter, PLC, sensor, VFD, Arduino with Modbus library)

1. Connect the USB-to-RS485 adapter
2. Wire A/B (or D+/D-) to the Modbus device's RS485 bus
3. In Bothwire: **+** → **Modbus Client**
4. Configure:
   - Transport: **Serial RTU**
   - Port: select your USB adapter (e.g., `/dev/cu.usbserial-*`)
   - Baud Rate: match the device (commonly 9600 or 19200)
   - Unit ID: match the device's configured address (commonly 1)
   - Timeout: 1.0s (increase for slow devices)
5. Click **Connect**
6. Set FC to **FC03: Read Holding Registers**, Address to **0**, Quantity to **10**
7. Click **Send** — verify register values appear in the table

**What to verify:**
- Register values update and match expected device data
- Changing Display type (UInt16/Int16/Hex/Float32) re-formats values correctly
- Frame Log shows TX request and RX response with parsed fields
- Errors (timeout, CRC error, exception) display clearly

### Modbus TCP

**Hardware needed:** Any Modbus TCP device (most modern PLCs, IoT gateways) or a software simulator

1. In Bothwire: **+** → **Modbus Client**
2. Configure:
   - Transport: **Modbus TCP**
   - Host: device IP address (e.g., `192.168.1.100`)
   - Port: 502 (default Modbus TCP port)
   - Unit ID: typically 1
3. Click **Connect**
4. Send FC03 read as above

### Serial ASCII

Same as Serial RTU but select **Serial ASCII** transport. Used with legacy devices that speak Modbus ASCII (`:` framing with hex-encoded data and LRC checksum).

## Testing with a Software Simulator

If you don't have hardware, use a free Modbus server simulator:

### Option 1: diagslave (command-line, cross-platform)

```bash
# Download from https://www.modbusdriver.com/diagslave.html
# Run as TCP server:
./diagslave -m tcp -p 502

# Or as RTU server on a socat virtual port:
socat -d -d pty,raw,echo=0,link=/tmp/modbus-server pty,raw,echo=0,link=/tmp/modbus-client
./diagslave -m rtu /tmp/modbus-server -b 9600
# Connect Bothwire to /tmp/modbus-client
```

### Option 2: pymodbus (Python)

```bash
pip install pymodbus
```

```python
# modbus_server.py
from pymodbus.server import StartTcpServer
from pymodbus.datastore import ModbusSequentialDataBlock, ModbusSlaveContext, ModbusServerContext

# Create data store with some test values
store = ModbusSlaveContext(
    hr=ModbusSequentialDataBlock(0, [100, 200, 300, 400, 500, 0, 0, 0, 0, 0]),  # Holding registers
    ir=ModbusSequentialDataBlock(0, [1000, 2000, 3000, 0, 0, 0, 0, 0, 0, 0]),   # Input registers
    co=ModbusSequentialDataBlock(0, [1, 0, 1, 1, 0, 0, 0, 0]),                   # Coils
    di=ModbusSequentialDataBlock(0, [0, 1, 0, 1, 0, 0, 0, 0]),                   # Discrete inputs
)
context = ModbusServerContext(slaves=store, single=True)

print("Starting Modbus TCP server on port 502...")
StartTcpServer(context=context, address=("0.0.0.0", 502))
```

```bash
python modbus_server.py
# Then connect Bothwire Modbus Client to localhost:502
```

### Option 3: socat loopback (quick & dirty)

For testing the transport layer without a real server — just verify frames are sent:

```bash
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Connect Bothwire to one port
# Use `screen` or `hexdump` on the other to see raw frames:
hexdump -C < /dev/ttys.XXX
```

## Polling Test

1. Connect to a Modbus server (real or simulated)
2. Set FC03, Address 0, Quantity 10
3. Click **Send** to verify a single read works
4. Set Poll interval to **1.0** seconds
5. Click **Start Polling** in the toolbar
6. Verify:
   - Register values refresh every second
   - "Last" timestamp updates in the request form
   - Frame Log accumulates TX/RX pairs
7. Click **Stop Polling**

## Write Operations Test

1. Connect to a writable Modbus server
2. **FC05: Write Single Coil**
   - Address: 0, Value: 1 (ON)
   - Click Send, verify no error
   - Read back with FC01 to confirm
3. **FC06: Write Single Register**
   - Address: 0, Value: 12345
   - Click Send, verify no error
   - Read back with FC03 to confirm
4. **FC0F: Write Multiple Coils**
   - Address: 0, Values: `1,0,1,1,0`
   - Click Send, verify no error
5. **FC10: Write Multiple Registers**
   - Address: 0, Values: `100,200,300`
   - Click Send, verify no error

## Register Interpretation Test

1. Read holding registers that contain known values
2. Switch Display type and verify:
   - **UInt16**: unsigned decimal (0–65535)
   - **Int16**: signed decimal (-32768 to 32767)
   - **Hex**: `0xNNNN` format
   - **Binary**: `0b` + 16 bits
   - **Float32**: IEEE 754 float from two consecutive registers
   - **Int32/UInt32**: 32-bit integer from two consecutive registers
3. For 32-bit types, toggle **Word Order**:
   - Big Endian (AB CD): high register first
   - Little Endian (CD AB): low register first
   - Verify the interpreted value changes

## Error Handling Test

1. **Timeout**: Connect to a port with nothing on the other end, send a request — should show "Response timeout"
2. **CRC Error**: Corrupt data on the wire (hard to test without hardware) — the transport layer validates CRC and reports errors
3. **Modbus Exception**: Send a request to an invalid address — the server should respond with an exception code, displayed as e.g., "Read Holding Registers: Illegal Data Address (0x02)"
4. **Not Connected**: Disconnect the serial cable during polling — should show connection error and stop polling
5. **Reconnect**: After disconnecting, click Reconnect in toolbar — verify it re-establishes the connection

## Profile Save/Load Test

1. Configure a Modbus Client connection
2. Click **Save & Connect**
3. Close the session
4. In the sidebar under Saved Profiles, click the saved profile
5. Verify it opens with the same settings (transport, port, baud, unit ID, timeout, retries)
