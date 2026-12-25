#!/usr/bin/env python3
"""Self-test: calls the scripting API without needing an answer from the device.

Works with any open serial session, whatever is on the other end. It sends a few
bytes, sets DTR and RTS and sends a break, so use a device that does not mind.

Open a port in Bothwire and run this file from the Script panel, or run

    bothwire script run python/examples/self_test.py

The exit code is 1 if a check failed, so a batch counts the script as failed.
"""
import sys
import time

from bothwire import Bothwire, BothwireError, TimeoutError

ser = Bothwire()
failures = []


def check(name, ok):
    ser.log(f"{'PASS' if ok else 'FAIL'}: {name}", "pass" if ok else "fail")
    if not ok:
        failures.append(name)


# The five levels of the script log. These are not results.
for level in ("info", "warning", "error", "pass", "fail"):
    ser.log(f"This is what the level '{level}' looks like", level)

start = time.monotonic()
ser.sleep(0.5)
check("sleep(0.5) takes half a second", time.monotonic() - start >= 0.4)

info = ser._command({"cmd": "session_info"})
check("the session is connected", info.get("connected") is True)
sent_before = info.get("bytes_sent", 0)

ser.send("Hello from a script\r\n")  # 21 bytes
ser.send_hex("48 65 6C 6C 6F 0D 0A")  # 7 bytes
ser.send_bytes(b"\x01\x02\x03\x04\x05")  # 5 bytes
sent = ser._command({"cmd": "session_info"}).get("bytes_sent", 0) - sent_before
check("send, send_hex and send_bytes sent 33 bytes", sent >= 33)

ser.clear_buffer()
try:
    ser.wait_for("THIS WILL NOT APPEAR", timeout=0.5)
    check("a wait for text that does not come times out", False)
except TimeoutError:
    check("a wait for text that does not come times out", True)

# Many virtual ports have no such lines, and the calls then raise an error.
try:
    ser.log(f"Modem lines: {ser.modem_status()}", "info")
    for enabled in (False, True):
        ser.set_dtr(enabled)
        ser.set_rts(enabled)
except BothwireError as e:
    ser.log(f"No modem lines: {e}", "warning")
ser.send_break()

if failures:
    sys.exit(f"{len(failures)} checks failed: {', '.join(failures)}")
print("All checks passed")
