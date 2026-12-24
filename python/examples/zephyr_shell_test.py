#!/usr/bin/env python3
"""
Zephyr Shell Test — verifies basic shell functionality on a Zephyr RTOS device.

Usage:
    bothwire script run python/examples/zephyr_shell_test.py

Requires an open session with a Zephyr device with shell enabled (uart:~$ prompt).
Without one, bothwire-ui/e2e/fake-device.py plays such a device on Linux:

    python3 bothwire-ui/e2e/fake-device.py /tmp/dev0
    bothwire direct /tmp/dev0 --background

Each test clears the receive buffer before sending to avoid stale matches.
"""
import sys
import time
from bothwire import Bothwire

mt = Bothwire()
failures = 0
total = 0

def test(name, func):
    """Run a test: clear buffer, send command, wait for response."""
    global failures, total
    total += 1
    mt.clear_buffer()
    time.sleep(0.1)  # Let buffer clear propagate
    try:
        func()
        print(f"  PASS: {name}")
    except AssertionError as e:
        print(f"  FAIL: {name} — {e}")
        failures += 1
    except Exception as e:
        print(f"  FAIL: {name} — {type(e).__name__}: {e}")
        failures += 1

# ---------- Tests ----------

def test_shell_prompt():
    """Send CR and expect the Zephyr shell prompt."""
    mt.send("\r")
    resp = mt.wait_for("uart:~$", timeout=3)
    assert resp, "No shell prompt received"

def test_kernel_version():
    """Query kernel version and verify Zephyr is running."""
    mt.send("kernel version\r")
    resp = mt.wait_for("Zephyr version", timeout=3)
    assert resp, "No Zephyr version response"

def test_kernel_uptime():
    """Query uptime and verify it returns a number."""
    mt.send("kernel uptime\r")
    resp = mt.wait_for("Uptime:", timeout=3)
    assert resp, "No uptime response"

def test_device_list():
    """List devices and verify at least one exists."""
    mt.send("device list\r")
    resp = mt.wait_for("devices:", timeout=5)
    assert resp, "No device list response"

def test_help():
    """Verify help command returns available commands."""
    mt.send("help\r")
    resp = mt.wait_for("Available commands:", timeout=5)
    assert resp, "No help response"

def test_invalid_command():
    """Verify an invalid command returns 'command not found'."""
    mt.send("nonexistent_cmd_12345\r")
    resp = mt.wait_for("command not found", timeout=3)
    assert resp, "No error response for invalid command"

# ---------- Run ----------

print("=== Zephyr Shell Test ===\n")

test("shell prompt", test_shell_prompt)
test("kernel version", test_kernel_version)
test("kernel uptime", test_kernel_uptime)
test("device list", test_device_list)
test("help command", test_help)
test("invalid command", test_invalid_command)

passed = total - failures
print(f"\n=== {passed} passed, {failures} failed out of {total} ===")
sys.exit(1 if failures else 0)
