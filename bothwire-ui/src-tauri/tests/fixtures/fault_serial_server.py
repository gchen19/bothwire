#!/usr/bin/env python3
"""Hand-rolled Modbus RTU *fault-injection* serial server for the Tier-3.5 HIL tests.

Spawned by `src-tauri/tests/modbus_serial_hil_faults.rs` on the **server**
USB-RS485 adapter, while Bothwire's `ModbusClient` drives the **DUT** adapter on
the same physical RS485 bus (A+/A+, B-/B- shorted).

Unlike `pymodbus_serial_server.py`, this server is deliberately hand-rolled (no
pymodbus): pymodbus only ever emits well-formed frames, but the fault rows of
`docs/dev/ModbusTestMatrix.md` §3/§4/§5/§12 (CRC errors, truncation, timeouts,
recovery, wrong unit id, duplicate frames, exceptions) require emitting
*broken* frames. So we build a known-good FC03 response and then corrupt it.

Serves holding registers only (FC03 = 0x03), seeded to match
`pymodbus_serial_server.py`:
    holding registers @0..999 = [100, 200, 300, 400, 500, 0, 0, ...]

Prints `READY\\n` to stdout once the port is open, then serves until killed.

Dependency-free apart from pyserial (`serial`).
"""

import argparse
import sys
import time

import serial

# Seeded holding registers: reg0=100, reg1=200, ..., reg4=500, rest 0.
REGISTERS = [0] * 1000
for _i, _v in enumerate([100, 200, 300, 400, 500]):
    REGISTERS[_i] = _v


def crc16(data: bytes) -> int:
    """Modbus CRC16 (reflected poly 0xA001, init 0xFFFF)."""
    crc = 0xFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ 0xA001
            else:
                crc >>= 1
    return crc & 0xFFFF


def crc_bytes(data: bytes) -> bytes:
    """Return the 2-byte little-endian CRC for `data` (low byte first on wire)."""
    crc = crc16(data)
    return bytes([crc & 0xFF, (crc >> 8) & 0xFF])


def read_frame(ser: serial.Serial) -> bytes:
    """Accumulate bytes until a ~20 ms read gap signals end-of-frame."""
    buf = bytearray()
    while True:
        chunk = ser.read(256)
        if chunk:
            buf.extend(chunk)
            continue
        # No data this read; if we already have bytes, the gap ends the frame.
        if buf:
            return bytes(buf)
        # Otherwise keep waiting for the start of a frame.


def build_fc03_response(unit: int, addr: int, qty: int) -> bytes:
    """Build a correct FC03 response: [unit, 0x03, byte_count, hi,lo, ...] + CRC."""
    byte_count = qty * 2
    body = bytearray([unit, 0x03, byte_count])
    for i in range(qty):
        value = REGISTERS[(addr + i) % len(REGISTERS)]
        body.append((value >> 8) & 0xFF)  # big-endian register value
        body.append(value & 0xFF)
    return bytes(body) + crc_bytes(bytes(body))


def build_exception_response(unit: int, code: int) -> bytes:
    """Build an FC03 exception response: [unit, 0x83, code] + CRC."""
    body = bytes([unit, 0x83, code & 0xFF])
    return body + crc_bytes(body)


def apply_fault(response: bytes, unit: int, fault: str, fault_arg: int):
    """Transform a known-good response according to `fault`.

    Returns a list of byte-strings to send back-to-back (empty list = silence).
    """
    if fault == "none":
        return [response]
    if fault == "crc_bad":
        # Flip the last CRC byte so the frame fails CRC validation.
        broken = bytearray(response)
        broken[-1] ^= 0xFF
        return [bytes(broken)]
    if fault == "truncate":
        drop = fault_arg if fault_arg > 0 else 3
        drop = min(drop, len(response))
        return [response[: len(response) - drop]]
    if fault == "no_response":
        return []
    if fault == "delay_ms":
        # Caller sleeps; here we just return the correct response.
        return [response]
    if fault == "wrong_unit_id":
        broken = bytearray(response)
        broken[0] = (unit + 1) & 0xFF
        # Recompute CRC so the frame is well-formed (just wrong address).
        body = bytes(broken[:-2])
        return [body + crc_bytes(body)]
    if fault == "double":
        return [response, response]
    if fault == "exception":
        code = fault_arg if fault_arg > 0 else 4
        return [build_exception_response(unit, code)]
    # Unknown fault: behave like none.
    return [response]


def serve(ser: serial.Serial, fault: str, fault_arg: int) -> None:
    while True:
        frame = read_frame(ser)
        if len(frame) < 4:
            continue  # too short to be a request

        # Verify the request CRC; ignore corrupt requests.
        received_crc = frame[-2] | (frame[-1] << 8)
        if crc16(frame[:-2]) != received_crc:
            continue

        # Expect an 8-byte FC03 request: [unit, fc, addr_hi, addr_lo, qty_hi, qty_lo, crc_lo, crc_hi].
        if len(frame) < 8:
            continue
        req_unit = frame[0]
        fc = frame[1]
        addr = (frame[2] << 8) | frame[3]
        qty = (frame[4] << 8) | frame[5]
        if fc != 0x03:
            continue

        response = build_fc03_response(req_unit, addr, qty)
        if fault == "delay_ms":
            time.sleep((fault_arg if fault_arg > 0 else 0) / 1000.0)
        for chunk in apply_fault(response, req_unit, fault, fault_arg):
            ser.write(chunk)
            ser.flush()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", required=True, help="serial device path (tty)")
    parser.add_argument("--baud", type=int, default=9600)
    parser.add_argument("--parity", choices=("N", "E", "O"), default="N")
    parser.add_argument("--stopbits", type=int, choices=(1, 2), default=1)
    parser.add_argument("--bytesize", type=int, choices=(7, 8), default=8)
    parser.add_argument(
        "--fault",
        choices=(
            "none",
            "crc_bad",
            "truncate",
            "no_response",
            "delay_ms",
            "wrong_unit_id",
            "double",
            "exception",
        ),
        default="none",
    )
    parser.add_argument(
        "--fault-arg",
        type=int,
        default=0,
        help="truncate: bytes to drop from tail; delay_ms: ms to sleep; exception: code byte",
    )
    args = parser.parse_args()

    parity = {
        "N": serial.PARITY_NONE,
        "E": serial.PARITY_EVEN,
        "O": serial.PARITY_ODD,
    }[args.parity]
    stopbits = (
        serial.STOPBITS_TWO if args.stopbits == 2 else serial.STOPBITS_ONE
    )
    bytesize = serial.EIGHTBITS if args.bytesize == 8 else serial.SEVENBITS

    ser = serial.Serial(
        port=args.port,
        baudrate=args.baud,
        parity=parity,
        stopbits=stopbits,
        bytesize=bytesize,
        timeout=0.05,
        inter_byte_timeout=0.02,
    )

    print("READY", flush=True)
    serve(ser, args.fault, args.fault_arg)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(0)
