#!/usr/bin/env python3
"""Loopback test: checks that what goes out comes back unchanged.

Needs a port that returns what it receives. Either wire TX to RX on a USB-to-serial
adapter, or, on Linux, make a virtual port with socat:

    socat PTY,link=/tmp/loopback,raw,echo=0 EXEC:cat

Open that port in Bothwire and run this file from the Script panel, or use two
terminals:

    bothwire direct /tmp/loopback --background
    bothwire script run python/examples/loopback_test.py

The exit code is 1 if a check failed, so a batch counts the script as failed.
"""
import sys

from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.log("=== Loopback test ===", "info")

passed = 0
failures = []


def report(name, ok, detail=""):
    global passed
    if ok:
        passed += 1
        ser.log(f"PASS: {name}", "pass")
    else:
        failures.append(name)
        ser.log(f"FAIL: {name} {detail}", "fail")


def check_echo(name, text, timeout=3):
    """Send text and wait for it to come back."""
    try:
        ser.send_and_expect(text, text, timeout=timeout)
        report(name, True)
    except TimeoutError as e:
        report(name, False, f"received {e.buffer[:80]!r}")


# Text
check_echo("one character", "A")
check_echo("a word", "Hello")
check_echo("a line with its ending", "test\r\n")
check_echo("punctuation", "!@#$%")

# Bytes given as hex
ser.clear_buffer()
ser.send_hex("41 42 43")
try:
    ser.wait_for("ABC", timeout=3)
    report("hex bytes", True)
except TimeoutError as e:
    report("hex bytes", False, f"received {e.buffer[:80]!r}")

# A regular expression
ser.clear_buffer()
ser.send("Value=42\r\n")
try:
    match, _ = ser.wait_for_regex(r"Value=\d+", timeout=3)
    report("regular expression", match == "Value=42", f"matched {match!r}")
except TimeoutError as e:
    report("regular expression", False, f"received {e.buffer[:80]!r}")

# Ten sends without waiting in between
expected = "".join(f"PKT{i:03d}\r\n" for i in range(10))
ser.clear_buffer()
for line in expected.splitlines(keepends=True):
    ser.send(line)
try:
    ser.wait_for(expected, timeout=3)
    report("ten sends in a row", True)
except TimeoutError as e:
    report("ten sends in a row", False, f"received {e.buffer!r}")

# Every printable character
printable = bytes(range(0x20, 0x7F))
ser.clear_buffer()
ser.send_bytes(printable)
try:
    ser.wait_for(printable.decode("ascii"), timeout=3)
    report("printable characters", True)
except TimeoutError as e:
    report("printable characters", False, f"received {e.buffer!r}")

total = passed + len(failures)
if failures:
    sys.exit(f"{len(failures)} of {total} checks failed: {', '.join(failures)}")
print(f"All {total} checks passed")
