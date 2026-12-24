#!/usr/bin/env python3
"""Production test template: structured test runner with pass/fail reporting.

This is a template for writing production hardware test scripts. It
provides a simple test runner framework that:
  - Runs each test in sequence
  - Logs pass/fail with clear formatting
  - Continues on failure (doesn't abort the whole suite)
  - Prints a summary report at the end
  - Uses breakpoints between test groups for operator intervention

Adapt the test functions for your specific device. The exit code is 1 if one failed.

Run it from the Script panel of the app: it stops at breakpoints, and only the app can
continue from those.
"""
import sys
from bothwire import Bothwire, TimeoutError

ser = Bothwire()

# ── Test Runner ─────────────────────────────────────────────────

results = []  # list of (name, passed: bool, detail: str)


def run_test(name, fn):
    """Execute a test function and record the result."""
    ser.log(f"  [{name}]", "info")
    try:
        detail = fn()
        results.append((name, True, detail or ""))
        ser.log(f"    PASS: {detail}", "pass")
    except TimeoutError as e:
        results.append((name, False, f"Timeout: {e.buffer[:60]}"))
        ser.log(f"    FAIL: Timeout (buffer: {e.buffer[:60]})", "fail")
    except Exception as e:
        results.append((name, False, str(e)))
        ser.log(f"    FAIL: {e}", "fail")


# ── Test Definitions ────────────────────────────────────────────
# Replace these with tests for your actual device.

def test_power_on():
    """Verify device responds after power-on."""
    ser.assert_response("AT\r\n", "OK", timeout=3)
    return "Device responding"


def test_firmware_version():
    """Read and validate firmware version."""
    ser.clear_buffer()
    ser.send("AT+GMR\r\n")
    match, buf = ser.wait_for_regex(r"(\d+\.\d+\.\d+)", timeout=3)
    # Example: validate minimum version
    parts = match.split(".")
    major = int(parts[0])
    if major < 1:
        raise Exception(f"Firmware too old: {match} (need >= 1.0.0)")
    return f"Version {match}"


def test_serial_number():
    """Read device serial number."""
    ser.clear_buffer()
    ser.send("AT+GSN\r\n")
    match, buf = ser.wait_for_regex(r"(\d{10,})", timeout=3)
    return f"S/N: {match}"


def test_signal_quality():
    """Check signal quality is within acceptable range."""
    ser.clear_buffer()
    ser.send("AT+CSQ\r\n")
    match, buf = ser.wait_for_regex(r"\+CSQ: (\d+),", timeout=5)
    rssi = int(match.split(":")[1].strip().split(",")[0])
    if rssi == 99:
        raise Exception("No signal detected (RSSI=99)")
    if rssi < 5:
        raise Exception(f"Signal too weak: RSSI={rssi} (need >= 5)")
    return f"RSSI={rssi}"


def test_modem_signals():
    """Verify modem control signals are in expected state."""
    status = ser.modem_status()
    issues = []
    # Example: DSR should be asserted when device is ready
    # Uncomment and adapt for your device:
    # if not status['dsr']:
    #     issues.append("DSR not asserted")
    if issues:
        raise Exception(", ".join(issues))
    return f"CTS={status['cts']} DSR={status['dsr']} DCD={status['dcd']}"


def test_echo_loopback():
    """Send a test pattern and verify echo (if echo is enabled)."""
    test_string = "TEST_ECHO_12345"
    ser.clear_buffer()
    ser.send(f"{test_string}\r\n")
    try:
        ser.wait_for(test_string, timeout=2)
        return "Echo verified"
    except TimeoutError:
        return "No echo (ATE0 may be set — this is OK)"


# ── Test Execution ──────────────────────────────────────────────

ser.log("=" * 50, "info")
ser.log("  PRODUCTION TEST", "info")
ser.log("=" * 50, "info")
ser.log("", "info")

# Group 1: Basic connectivity
ser.breakpoint(
    "PRODUCTION TEST\n\n"
    "1. Connect the device under test\n"
    "2. Verify the correct serial port is selected\n"
    "3. Click Continue to begin testing"
)

ser.log("--- Group 1: Basic Connectivity ---", "info")
run_test("Power-on response", test_power_on)
run_test("Firmware version", test_firmware_version)
run_test("Serial number", test_serial_number)

# Group 2: RF/Signal (skip if not applicable)
ser.log("", "info")
ser.log("--- Group 2: Signal Quality ---", "info")
run_test("Signal quality", test_signal_quality)
run_test("Modem signals", test_modem_signals)

# Group 3: Data path
ser.log("", "info")
ser.log("--- Group 3: Data Path ---", "info")
run_test("Echo loopback", test_echo_loopback)

# ── Summary Report ──────────────────────────────────────────────
ser.log("", "info")
ser.log("=" * 50, "info")
ser.log("  TEST SUMMARY", "info")
ser.log("=" * 50, "info")

pass_count = sum(1 for _, p, _ in results if p)
fail_count = sum(1 for _, p, _ in results if not p)
total = len(results)

for name, passed, detail in results:
    status = "PASS" if passed else "FAIL"
    icon = "pass" if passed else "fail"
    ser.log(f"  [{status}] {name}: {detail}", icon)

ser.log("", "info")
if fail_count == 0:
    ser.log(f"RESULT: ALL {total} TESTS PASSED", "pass")
else:
    ser.log(f"RESULT: {fail_count}/{total} TESTS FAILED", "fail")
    sys.exit(1)
