#!/usr/bin/env python3
"""ESP32 Wi-Fi provisioning script.

Walks through configuring an ESP32 running AT firmware to connect to
a Wi-Fi network. Uses breakpoints so you can inspect the device state
at each step.

Run it from the Script panel of the app: it stops at breakpoints, and only the app can
continue from those.

Typical AT firmware commands:
  AT+CWMODE=1       → set station mode
  AT+CWJAP="ssid","pass" → join access point
  AT+CIFSR          → query IP address

Put the name and password of your network in below first.
"""
from bothwire import Bothwire, TimeoutError

# ── Configuration ───────────────────────────────────────────────
WIFI_SSID = "YourNetwork"
WIFI_PASS = "YourPassword"
TIMEOUT = 10

ser = Bothwire()
ser.log("=== ESP32 Wi-Fi Provisioning ===", "info")

# Step 1: Verify basic connectivity
ser.breakpoint("Connect ESP32 and press Continue when ready")

ser.log("Checking AT firmware...", "info")
try:
    ser.assert_response("AT\r\n", "OK", timeout=2)
except TimeoutError:
    ser.log("Device not responding. Check baud rate (usually 115200).", "fail")
    exit(1)

# Step 2: Query firmware version
ser.log("Querying firmware version...", "info")
ser.clear_buffer()
ser.send("AT+GMR\r\n")
try:
    buf = ser.wait_for("OK", timeout=3)
    for line in buf.strip().split("\n"):
        line = line.strip()
        if line and line != "OK" and not line.startswith("AT+"):
            ser.log(f"  {line}", "info")
except TimeoutError:
    ser.log("Could not read firmware version", "warning")

# Step 3: Set Wi-Fi mode to Station
ser.log("Setting Wi-Fi mode to Station...", "info")
ser.assert_response("AT+CWMODE=1\r\n", "OK", timeout=3)

# Step 4: Scan for networks (optional, informational)
ser.log("Scanning for Wi-Fi networks...", "info")
ser.clear_buffer()
ser.send("AT+CWLAP\r\n")
try:
    buf = ser.wait_for("OK", timeout=15)
    networks = [l.strip() for l in buf.split("\n") if "+CWLAP:" in l]
    ser.log(f"Found {len(networks)} networks:", "info")
    for net in networks[:10]:  # show first 10
        ser.log(f"  {net}", "info")
    if len(networks) > 10:
        ser.log(f"  ... and {len(networks) - 10} more", "info")
except TimeoutError:
    ser.log("Network scan timed out (device may not support AT+CWLAP)", "warning")

# Step 5: Connect to Wi-Fi
ser.breakpoint(f"About to connect to '{WIFI_SSID}'. Continue?")
ser.log(f"Connecting to {WIFI_SSID}...", "info")
ser.clear_buffer()
ser.send(f'AT+CWJAP="{WIFI_SSID}","{WIFI_PASS}"\r\n')
try:
    buf = ser.wait_for("OK", timeout=20)
    if "WIFI CONNECTED" in buf:
        ser.log("Wi-Fi connected!", "pass")
    if "WIFI GOT IP" in buf:
        ser.log("IP address obtained!", "pass")
except TimeoutError as e:
    if "FAIL" in e.buffer:
        ser.log("Connection failed. Check SSID/password.", "fail")
    else:
        ser.log(f"Connection timed out. Buffer: {e.buffer[:100]}", "fail")
    exit(1)

# Step 6: Query IP address
ser.log("Querying IP address...", "info")
ser.clear_buffer()
ser.send("AT+CIFSR\r\n")
try:
    match, buf = ser.wait_for_regex(r'STAIP,"([^"]+)"', timeout=5)
    ser.log(f"IP Address: {match}", "pass")
except TimeoutError:
    ser.log("Could not read IP address", "warning")

# Step 7: Ping test
ser.log("Testing connectivity with ping...", "info")
ser.clear_buffer()
ser.send('AT+PING="8.8.8.8"\r\n')
try:
    match, buf = ser.wait_for_regex(r"\+PING:(\d+)", timeout=10)
    ser.log(f"Ping to 8.8.8.8: {match}ms", "pass")
except TimeoutError:
    ser.log("Ping failed or not supported", "warning")

# Done
ser.log("", "info")
ser.log("=== Provisioning complete ===", "pass")
ser.log("ESP32 is connected to Wi-Fi and has an IP address.", "info")
