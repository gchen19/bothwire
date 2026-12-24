#!/usr/bin/env python3
"""Binary protocol test: sends frames and compares every byte that comes back.

Needs a port that returns what it receives, as loopback_test.py does; its header says
how to get one. For a real device, compare with the answer you expect instead.

    bothwire script run python/examples/protocol_stress.py

The buffer that wait_for searches is text, so it cannot hold every byte. This script
uses the session's `read` command, which returns exact bytes (see "Reading exact
bytes" in docs/PythonScriptingBridge.md).

The exit code is 1 if a check failed, so a batch counts the script as failed.
"""
import sys
import time

from bothwire import Bothwire

ser = Bothwire()
ser.log("=== Binary protocol test ===", "info")

passed = 0
failures = []


def build_frame(command, payload):
    """AA 55, length, command, payload, XOR of command and payload."""
    body = bytes([command]) + payload
    checksum = 0
    for b in body:
        checksum ^= b
    return bytes([0xAA, 0x55, len(body)]) + body + bytes([checksum])


def exchange(data, timeout=3):
    """Send bytes and return as many received ones, or fewer after the timeout."""
    # The answer to a send says where in the received data the reply starts.
    cursor = ser._command({"cmd": "send_hex", "data": data.hex(" ")})["cursor"]
    received = b""
    deadline = time.monotonic() + timeout
    while len(received) < len(data) and time.monotonic() < deadline:
        answer = ser._command(
            {"cmd": "read", "cursor": cursor, "max_bytes": len(data) - len(received)}
        )
        received += bytes.fromhex(answer["data_hex"])
        cursor = answer["next_cursor"]
        if not answer["data_hex"]:
            ser.sleep(0.02)
    return received


def check(name, data):
    global passed
    received = exchange(data)
    if received == data:
        passed += 1
        ser.log(f"PASS: {name}, {len(data)} bytes", "pass")
    else:
        failures.append(name)
        ser.log(f"FAIL: {name}: sent {data.hex(' ')}, received {received.hex(' ')}", "fail")


check("one frame", build_frame(0x01, b"\x10\x20\x30"))
check("every byte value", bytes(range(256)))
check("20 frames at once", b"".join(build_frame(0x02, bytes([i, i * 7 % 256])) for i in range(20)))
for i in range(20):
    check(f"frame {i + 1} of 20", build_frame(0x03, bytes([i]) * 50))
check("text between frames", b"".join(b"CMD%d\r\n" % i + build_frame(0x04, bytes([i])) for i in range(10)))

total = passed + len(failures)
if failures:
    sys.exit(f"{len(failures)} of {total} checks failed: {', '.join(failures)}")
print(f"All {total} checks passed")
