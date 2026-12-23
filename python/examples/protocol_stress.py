#!/usr/bin/env python3
"""Protocol stress test: sends structured frames and validates responses.

Simulates a master/slave binary protocol where the host sends command
frames and the device responds with status frames. Tests throughput,
error handling, and timeout recovery.

This script is designed for a loopback connection (TX→RX) so it can
validate that what it sends is what it receives. With a real device,
modify the expected response patterns.

Requires: loopback adapter or socat virtual pair.
"""
from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.log("=== Protocol Stress Test ===", "info")
ser.log("Requires TX->RX loopback", "info")

passed = 0
failed = 0
total_bytes = 0


def build_frame(cmd_id, payload):
    """Build a simple frame: [0xAA] [0x55] [len] [cmd] [payload...] [xor_checksum]"""
    data = bytes([cmd_id]) + payload
    length = len(data)
    frame = bytes([0xAA, 0x55, length]) + data
    checksum = 0
    for b in data:
        checksum ^= b
    frame += bytes([checksum])
    return frame


def hex_str(data):
    """Format bytes as hex string for display."""
    return " ".join(f"{b:02X}" for b in data)


# ── Test 1: Single frame send/receive ───────────────────────────
ser.log("Test 1: Single frame echo", "info")
frame = build_frame(0x01, b"\x10\x20\x30")
ser.clear_buffer()
ser.send_bytes(frame)
try:
    # In loopback, we should see our own frame echoed back
    ser.wait_for("\xaa\x55", timeout=3)
    ser.log(f"  Sent: {hex_str(frame)}", "info")
    ser.log("  Frame echoed", "pass")
    passed += 1
    total_bytes += len(frame)
except TimeoutError:
    ser.log("  No echo received", "fail")
    failed += 1

# ── Test 2: Multiple frame burst ───────────────────────────────
ser.log("Test 2: Burst of 20 frames", "info")
ser.clear_buffer()

for i in range(20):
    payload = bytes([i & 0xFF, (i * 7) & 0xFF])
    frame = build_frame(0x02, payload)
    ser.send_bytes(frame)
    total_bytes += len(frame)

ser.sleep(1)  # wait for all echoes
buf = ser.get_buffer()
# Count how many frame headers we see in the buffer
echo_count = buf.count("\xaa\x55") if "\xaa\x55" in buf else buf.count("\xaa")
if echo_count >= 15:  # allow some tolerance
    ser.log(f"  {echo_count}/20 frames echoed", "pass")
    passed += 1
else:
    ser.log(f"  Only {echo_count}/20 frames echoed", "fail" if echo_count < 10 else "warning")
    failed += 1

# ── Test 3: Large payload ──────────────────────────────────────
ser.log("Test 3: Large payload (200 bytes)", "info")
ser.clear_buffer()
big_payload = bytes(range(200))
frame = build_frame(0x03, big_payload)
ser.send_bytes(frame)
total_bytes += len(frame)
ser.sleep(1)
buf = ser.get_buffer()
if len(buf) >= 100:
    ser.log(f"  Received {len(buf)} chars back", "pass")
    passed += 1
else:
    ser.log(f"  Only received {len(buf)} chars", "fail")
    failed += 1

# ── Test 4: Rapid alternating text and binary ───────────────────
ser.log("Test 4: Mixed text and binary", "info")
ser.clear_buffer()
for i in range(10):
    # Text command
    ser.send(f"CMD{i}\r\n")
    total_bytes += len(f"CMD{i}\r\n")
    # Binary frame
    frame = build_frame(0x04, bytes([i]))
    ser.send_bytes(frame)
    total_bytes += len(frame)

ser.sleep(1)
buf = ser.get_buffer()
text_found = sum(1 for i in range(10) if f"CMD{i}" in buf)
if text_found >= 8:
    ser.log(f"  {text_found}/10 text commands echoed", "pass")
    passed += 1
else:
    ser.log(f"  Only {text_found}/10 text commands echoed", "fail")
    failed += 1

# ── Test 5: Timeout recovery ──────────────────────────────────
ser.log("Test 5: Timeout and recovery", "info")
ser.clear_buffer()
try:
    # This should timeout (nothing sends "IMPOSSIBLE_PATTERN")
    ser.wait_for("IMPOSSIBLE_PATTERN", timeout=0.5)
    ser.log("  ERROR: Should have timed out", "fail")
    failed += 1
except TimeoutError:
    ser.log("  Timeout detected correctly", "pass")
    passed += 1

# Verify we can still send/receive after a timeout
ser.clear_buffer()
ser.send("RECOVERY\r\n")
total_bytes += len("RECOVERY\r\n")
try:
    ser.wait_for("RECOVERY", timeout=3)
    ser.log("  Recovery after timeout: working", "pass")
    passed += 1
except TimeoutError:
    ser.log("  Recovery failed", "fail")
    failed += 1

# ── Summary ─────────────────────────────────────────────────────
ser.log("", "info")
total = passed + failed
ser.log(f"Total bytes sent: {total_bytes}", "info")
ser.log(f"=== Results: {passed}/{total} passed, {failed} failed ===",
        "pass" if failed == 0 else "fail")
