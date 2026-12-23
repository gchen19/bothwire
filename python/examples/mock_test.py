#!/usr/bin/env python3
"""
Mock device test — tests the scripting bridge using a virtual serial port.

Run with:
    bothwire script run --mock-echo python/examples/mock_test.py

Or with the echo responder:
    bothwire script run --mock-responder python/examples/mock_responder_echo.py python/examples/mock_test.py

Or dry-run (no echo, just tests send/buffer operations):
    bothwire script run --mock python/examples/mock_test.py

No hardware required — uses a PTY pair as a virtual serial port.
"""
import sys
import time
from bothwire import Bothwire, TimeoutError

mt = Bothwire()
failures = 0
total = 0

def test(name, func):
    global failures, total
    total += 1
    try:
        func()
        print(f"  PASS: {name}")
    except AssertionError as e:
        print(f"  FAIL: {name} -- {e}")
        failures += 1
    except Exception as e:
        print(f"  FAIL: {name} -- {type(e).__name__}: {e}")
        failures += 1

# ---------- Tests ----------

def test_session_info():
    """Verify session_info returns valid mock session."""
    info = mt._command({"cmd": "session_info"})
    assert isinstance(info, dict), f"Expected dict, got {type(info)}"
    assert info.get("type") == "Serial", f"Expected Serial, got {info.get('type')}"

def test_clear_and_get_buffer():
    """Clear buffer and verify it's empty."""
    mt.clear_buffer()
    buf = mt.get_buffer()
    assert buf == "", f"Buffer not empty: {repr(buf[:50])}"

def test_send_data():
    """Send data and verify no error."""
    mt.send("hello\r\n")
    # No exception = success

def test_send_hex():
    """Send hex data and verify no error."""
    mt.send_hex("48 45 4C 4C 4F")
    # No exception = success

def test_echo_loopback():
    """Send data and verify it comes back (only works with --mock-echo)."""
    mt.clear_buffer()
    mt.send("ECHO_TEST\r\n")
    time.sleep(0.3)
    buf = mt.get_buffer()
    if "ECHO_TEST" in buf:
        pass  # Echo is working
    else:
        # Not in echo mode — skip gracefully
        print("    (no echo — skipping loopback check)")

def test_wait_for_timeout():
    """Verify wait_for raises TimeoutError for missing pattern."""
    mt.clear_buffer()
    try:
        mt.wait_for("IMPOSSIBLE_PATTERN_XYZ", timeout=0.5)
        assert False, "Should have timed out"
    except TimeoutError:
        pass  # Expected

def test_hex_dump():
    """Verify hex_dump returns data."""
    resp = mt._command({"cmd": "hex_dump"})
    assert resp.get("ok"), f"hex_dump failed: {resp}"
    lines = resp.get("lines", [])
    assert isinstance(lines, list), f"Expected list, got {type(lines)}"

def test_decoder_list():
    """Verify decoder_list works."""
    resp = mt._command({"cmd": "decoder_list"})
    assert resp.get("ok"), f"decoder_list failed: {resp}"
    decoders = resp.get("decoders", [])
    assert isinstance(decoders, list), f"Expected list, got {type(decoders)}"

# ---------- Run ----------

print("=== Mock Device Test (no hardware required) ===\n")

test("session info", test_session_info)
test("clear and get buffer", test_clear_and_get_buffer)
test("send data", test_send_data)
test("send hex", test_send_hex)
test("echo loopback", test_echo_loopback)
test("wait_for timeout", test_wait_for_timeout)
test("hex dump", test_hex_dump)
test("decoder list", test_decoder_list)

passed = total - failures
print(f"\n=== {passed} passed, {failures} failed out of {total} ===")
sys.exit(1 if failures else 0)
