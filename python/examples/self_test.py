#!/usr/bin/env python3
"""Self-test: exercises every Bothwire scripting API that doesn't require
a device to be responding.

Works with ANY serial connection (including a disconnected port or a
socat virtual pair with nothing on the other end). Good for verifying
the scripting bridge is wired up correctly.

Usage:
    1. Open any serial connection in Bothwire
    2. Click Run Script -> select this file
    3. Watch the Script Output panel for results
"""
from bothwire import Bothwire, TimeoutError

ser = Bothwire()

# ── Logging levels ──────────────────────────────────────────────
ser.log("=== Bothwire Scripting Bridge Self-Test ===", "info")
ser.log("This is an info message", "info")
ser.log("This is a warning message", "warning")
ser.log("This is an error message", "error")
ser.log("This is a pass message", "pass")
ser.log("This is a fail message", "fail")
ser.log("All 5 log levels displayed", "pass")

# ── Server-side sleep ───────────────────────────────────────────
ser.log("Testing server-side sleep (0.5s)...", "info")
import time
start = time.time()
ser.sleep(0.5)
elapsed = time.time() - start
if elapsed >= 0.4:
    ser.log(f"Sleep worked: {elapsed:.2f}s elapsed", "pass")
else:
    ser.log(f"Sleep too short: {elapsed:.2f}s", "fail")

# ── Buffer operations ───────────────────────────────────────────
ser.log("Testing buffer operations...", "info")

# Clear and verify empty
ser.clear_buffer()
buf = ser.get_buffer()
if buf == "":
    ser.log("clear_buffer + get_buffer: empty as expected", "pass")
else:
    ser.log(f"Buffer should be empty but got: {repr(buf)}", "fail")

# ── Send data (will appear in terminal + hex view) ──────────────
ser.log("Sending test string...", "info")
ser.send("Hello from Bothwire script!\r\n")
ser.log("send() completed", "pass")

ser.log("Sending hex bytes...", "info")
ser.send_hex("48 65 6C 6C 6F 0D 0A")  # "Hello\r\n"
ser.log("send_hex() completed", "pass")

ser.log("Sending raw bytes...", "info")
ser.send_bytes(b"\x01\x02\x03\x04\x05")
ser.log("send_bytes() completed", "pass")

# ── wait_for with intentional timeout ───────────────────────────
ser.log("Testing wait_for timeout (should timeout in 0.5s)...", "info")
ser.clear_buffer()
try:
    ser.wait_for("THIS_WILL_NOT_APPEAR", timeout=0.5)
    ser.log("ERROR: should have timed out!", "fail")
except TimeoutError as e:
    ser.log(f"Timeout raised correctly, buffer had: {repr(e.buffer[:50])}", "pass")

# ── Modem status ────────────────────────────────────────────────
ser.log("Reading modem status...", "info")
status = ser.modem_status()
ser.log(f"CTS={status['cts']} DSR={status['dsr']} DCD={status['dcd']} RI={status['ri']}", "info")
ser.log("modem_status() completed", "pass")

# ── Control signals ─────────────────────────────────────────────
ser.log("Toggling DTR and RTS...", "info")
ser.set_dtr(True)
ser.set_dtr(False)
ser.set_rts(True)
ser.set_rts(False)
ser.log("DTR/RTS toggle completed", "pass")

# ── Send break ──────────────────────────────────────────────────
ser.log("Sending break signal...", "info")
ser.send_break()
ser.log("send_break() completed", "pass")

# ── Stdout capture ──────────────────────────────────────────────
# These print() calls appear in the Script Output panel as stdout
print("This is stdout from the Python script")
print("It should appear in the Script Output panel")

# ── Summary ─────────────────────────────────────────────────────
ser.log("", "info")
ser.log("=== Self-test complete ===", "pass")
ser.log("Check the terminal view: you should see the sent data.", "info")
ser.log("Check the hex view: TX bytes should appear.", "info")
ser.log("Check TX counter in the status bar: it should have incremented.", "info")
