#!/usr/bin/env python3
"""Interactive debugging with breakpoints and stepping.

Demonstrates using breakpoints and the step feature to debug a serial
device interaction. Each command pauses for inspection, so you can:
  - Check the terminal view for raw output
  - Check the hex view for byte-level detail
  - Manually type commands while paused
  - Use Bothwire's Step button to advance one command at a time

This script works with any device that responds to text commands.
Edit the COMMANDS list for your device.

Run it from the Script panel of the app: it stops at breakpoints, and only the app can
continue from those.
"""
from bothwire import Bothwire, TimeoutError

# ── Commands to send ────────────────────────────────────────────
# Edit these for your device. Each tuple is (command, expected_response).
COMMANDS = [
    ("AT\r\n",         "OK"),
    ("ATI\r\n",        "OK"),
    ("AT+CPIN?\r\n",   "OK"),
    ("AT+CSQ\r\n",     "OK"),
    ("AT+CREG?\r\n",   "OK"),
]

ser = Bothwire()
ser.log("=== Interactive Debug Session ===", "info")
ser.log("Use the Step button (forward-frame icon) to advance one command at a time.", "info")
ser.log("Use Pause to halt, then type manually in the terminal.", "info")
ser.log("", "info")

ser.breakpoint(
    "Ready to begin interactive debug.\n\n"
    "Tip: After clicking Continue, use the Step button in the toolbar "
    "to execute commands one at a time."
)

for i, (cmd, expected) in enumerate(COMMANDS, 1):
    cmd_display = cmd.strip()
    ser.log(f"[{i}/{len(COMMANDS)}] Sending: {cmd_display}", "info")

    ser.clear_buffer()
    ser.send(cmd)

    try:
        buf = ser.wait_for(expected, timeout=5)
        # Show the full response in the log
        response_lines = [l.strip() for l in buf.strip().split("\n") if l.strip()]
        for line in response_lines:
            ser.log(f"  << {line}", "info")
        ser.log(f"  => Found '{expected}'", "pass")
    except TimeoutError as e:
        ser.log(f"  => Timed out waiting for '{expected}'", "fail")
        ser.log(f"  Buffer so far: {repr(e.buffer[:100])}", "warning")
        ser.breakpoint(
            f"Command '{cmd_display}' didn't get expected '{expected}'.\n"
            "You can type manually in the terminal to investigate.\n"
            "Click Continue to proceed to the next command, or Abort to stop."
        )

ser.log("", "info")
ser.log("=== Debug session complete ===", "info")
ser.log("Scroll up in the terminal to review the full interaction.", "info")
