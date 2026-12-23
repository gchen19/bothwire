#!/usr/bin/env python3
"""Loopback test: verifies send and receive through a serial loopback.

Requires either:
  - A USB-to-serial adapter with TX wired to RX (physical loopback)
  - A socat virtual serial pair:
      socat -d -d pty,raw,echo=0 pty,raw,echo=0
    Then connect Bothwire to one PTY and run:
      cat < /dev/ttys.XXX > /dev/ttys.XXX &
    on the other to create a software loopback.

This script sends data and verifies it echoes back, testing the full
send -> serial wire -> receive -> buffer -> pattern match pipeline.
"""
from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.log("=== Loopback Test ===", "info")
ser.log("Requires TX->RX loopback (hardware or socat)", "info")

passed = 0
failed = 0


def test(name, send_text, expect_text, timeout=3):
    """Send text, wait for it to echo back."""
    global passed, failed
    ser.clear_buffer()
    ser.send(send_text)
    try:
        buf = ser.wait_for(expect_text, timeout=timeout)
        ser.log(f"PASS: {name}", "pass")
        passed += 1
    except TimeoutError as e:
        ser.log(f"FAIL: {name} — expected {repr(expect_text)}, buffer: {repr(e.buffer[:80])}", "fail")
        failed += 1


# ── Basic echo tests ────────────────────────────────────────────
test("Single character", "A", "A")
test("Short string", "Hello", "Hello")
test("Newline", "test\r\n", "test")
test("Numbers", "12345", "12345")
test("Special chars", "!@#$%", "!@#$%")

# ── Hex byte echo ──────────────────────────────────────────────
ser.log("Testing hex byte echo...", "info")
ser.clear_buffer()
ser.send_hex("41 42 43")  # "ABC"
try:
    ser.wait_for("ABC", timeout=3)
    ser.log("PASS: Hex bytes echoed correctly", "pass")
    passed += 1
except TimeoutError:
    ser.log("FAIL: Hex bytes not echoed", "fail")
    failed += 1

# ── Regex match on echo ────────────────────────────────────────
ser.log("Testing regex match on echoed data...", "info")
ser.clear_buffer()
ser.send("Value=42\r\n")
try:
    match, buf = ser.wait_for_regex(r"Value=(\d+)", timeout=3)
    if "42" in match:
        ser.log(f"PASS: Regex matched: {match}", "pass")
        passed += 1
    else:
        ser.log(f"FAIL: Regex match unexpected: {match}", "fail")
        failed += 1
except TimeoutError:
    ser.log("FAIL: Regex match timed out", "fail")
    failed += 1

# ── Rapid-fire sends ───────────────────────────────────────────
ser.log("Testing rapid-fire sends (10 commands)...", "info")
ser.clear_buffer()
for i in range(10):
    ser.send(f"PKT{i:03d}\r\n")
ser.sleep(1)  # wait for all echoes to arrive
buf = ser.get_buffer()
all_found = all(f"PKT{i:03d}" in buf for i in range(10))
if all_found:
    ser.log("PASS: All 10 packets echoed", "pass")
    passed += 1
else:
    missing = [f"PKT{i:03d}" for i in range(10) if f"PKT{i:03d}" not in buf]
    ser.log(f"FAIL: Missing packets: {missing}", "fail")
    failed += 1

# ── Binary round-trip ──────────────────────────────────────────
ser.log("Testing binary byte round-trip...", "info")
ser.clear_buffer()
# Send bytes 0x00-0xFF (printable subset to avoid terminal issues)
test_bytes = bytes(range(0x20, 0x7F))  # printable ASCII
ser.send_bytes(test_bytes)
ser.sleep(0.5)
buf = ser.get_buffer()
expected = test_bytes.decode("ascii")
if expected in buf:
    ser.log(f"PASS: {len(test_bytes)} printable ASCII bytes round-tripped", "pass")
    passed += 1
else:
    ser.log(f"FAIL: Binary round-trip mismatch (got {len(buf)} chars)", "fail")
    failed += 1

# ── Summary ─────────────────────────────────────────────────────
ser.log("", "info")
total = passed + failed
ser.log(f"=== Results: {passed}/{total} passed, {failed} failed ===",
        "pass" if failed == 0 else "fail")
