#!/usr/bin/env python3
"""DTR/RTS signal toggling for hardware reset and boot mode control.

Many microcontrollers use DTR and RTS to control reset and boot mode:
  - ESP32/ESP8266: DTR=reset, RTS=GPIO0 (boot mode)
  - Arduino: DTR toggles reset via capacitor
  - STM32: BOOT0 pin for bootloader entry

This script demonstrates the standard reset sequences. It also polls
modem status lines to show CTS/DSR/DCD state changes.

Works with any serial connection — signals are toggled even if no
device responds.
"""
import time
from bothwire import Bothwire

ser = Bothwire()
ser.log("=== Signal Toggle & Reset Sequences ===", "info")

# ── Show current modem status ───────────────────────────────────
def show_status(label=""):
    status = ser.modem_status()
    line = f"CTS={status['cts']}  DSR={status['dsr']}  DCD={status['dcd']}  RI={status['ri']}"
    if label:
        line = f"{label}: {line}"
    ser.log(line, "info")

show_status("Initial state")

# ── Arduino-style reset (DTR pulse) ────────────────────────────
ser.log("", "info")
ser.log("--- Arduino-style reset (DTR pulse) ---", "info")
ser.breakpoint("About to toggle DTR for Arduino reset. Continue?")

ser.set_dtr(False)   # release DTR (goes high)
ser.sleep(0.1)
ser.set_dtr(True)    # assert DTR (goes low → reset via cap)
ser.sleep(0.05)
ser.set_dtr(False)   # release
ser.log("DTR pulse sent (low-high-low)", "pass")
show_status("After DTR pulse")

ser.sleep(1)  # wait for device to boot

# ── ESP32 reset sequence ───────────────────────────────────────
ser.log("", "info")
ser.log("--- ESP32 reset (DTR+RTS dance) ---", "info")
ser.breakpoint("About to perform ESP32 reset sequence. Continue?")

# esptool.py classic reset sequence:
#   RTS=1,DTR=0 → EN=low (reset), GPIO0=high (normal boot)
#   RTS=1,DTR=1 → EN=low, GPIO0=low
#   RTS=0,DTR=1 → EN=high (run), GPIO0=low (download mode)
#   RTS=0,DTR=0 → EN=high, GPIO0=high

ser.log("Step 1: Assert RTS (EN=low, device in reset)", "info")
ser.set_rts(True)
ser.set_dtr(False)
ser.sleep(0.1)
show_status("RTS=1, DTR=0")

ser.log("Step 2: Assert both (EN=low, GPIO0=low)", "info")
ser.set_rts(True)
ser.set_dtr(True)
ser.sleep(0.1)
show_status("RTS=1, DTR=1")

ser.log("Step 3: Release RTS (EN=high, GPIO0=low → download mode)", "info")
ser.set_rts(False)
ser.set_dtr(True)
ser.sleep(0.1)
show_status("RTS=0, DTR=1")

ser.log("Step 4: Release both (normal operation)", "info")
ser.set_rts(False)
ser.set_dtr(False)
ser.sleep(0.1)
show_status("RTS=0, DTR=0")

ser.log("ESP32 reset sequence complete", "pass")

# ── Continuous signal monitoring ────────────────────────────────
ser.log("", "info")
ser.log("--- Signal monitoring (5 samples, 1s apart) ---", "info")
for i in range(5):
    show_status(f"Sample {i+1}")
    ser.sleep(1)

ser.log("", "info")
ser.log("=== Signal test complete ===", "pass")
