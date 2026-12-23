#!/usr/bin/env python3
"""Example: AT modem test suite.

Run this from Bothwire's "Run Script" button while connected to an AT
command-capable device (modem, cellular module, ESP32, etc.).

All serial data flows through Bothwire's terminal view, hex view, and
logging — you see everything on screen while the script runs.
"""

from bothwire import Bothwire, TimeoutError

ser = Bothwire()
ser.log("=== AT Modem Test Suite ===", "info")

# Test 1: Basic connectivity
ser.breakpoint("Ready to begin? Device should be powered on.")
try:
    ser.assert_response("AT\r\n", "OK", timeout=2)
except TimeoutError:
    ser.log("FATAL: Device not responding to AT", "fail")
    exit(1)

# Test 2: Query manufacturer info
try:
    ser.send("ATI\r\n")
    buf = ser.wait_for("OK", timeout=3)
    ser.log(f"Device info: {buf.strip()}", "info")
except TimeoutError:
    ser.log("WARNING: ATI command not supported", "warning")

# Test 3: Query firmware version
try:
    ser.send("AT+GMR\r\n")
    match, buf = ser.wait_for_regex(r"Revision:(.+)", timeout=3)
    ser.log(f"Firmware: {match}", "info")
except TimeoutError:
    ser.log("Firmware version query skipped", "warning")

# Test 4: Signal quality (for cellular modems)
try:
    ser.clear_buffer()
    ser.send("AT+CSQ\r\n")
    match, buf = ser.wait_for_regex(r"\+CSQ: (\d+),(\d+)", timeout=5)
    ser.log(f"Signal quality: {match}", "info")
except TimeoutError:
    ser.log("Signal quality not available (not a cellular modem?)", "warning")

# Test 5: Modem control signals
status = ser.modem_status()
ser.log(f"CTS={status['cts']}, DSR={status['dsr']}, DCD={status['dcd']}", "info")

# Test 6: Echo test with breakpoint
ser.breakpoint("About to test ATE commands (echo on/off)")
ser.assert_response("ATE0\r\n", "OK", timeout=2)
ser.log("Echo disabled", "pass")
ser.assert_response("ATE1\r\n", "OK", timeout=2)
ser.log("Echo re-enabled", "pass")

ser.log("=== All tests passed ===", "pass")
