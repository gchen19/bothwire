#!/usr/bin/env python3
"""Resets a board with the DTR and RTS lines, and shows CTS, DSR, DCD and RI.

What the two lines do depends on how the board is wired:
  - Arduino Uno and similar: setting DTR resets the board, through a capacitor.
  - ESP32 and ESP8266 boards with the usual auto-reset circuit: RTS pulls EN low
    (reset) and DTR pulls GPIO0 low (download mode). Two transistors make the lines
    cancel out, so setting both, as many programs do on opening a port, does nothing:

        DTR    RTS    EN     GPIO0
        off    off    high   high     runs
        off    on     low    high     held in reset
        on     off    high   low      runs; in download mode if it was just reset
        on     on     high   high     runs

Run this from the Script panel of the app. It stops at breakpoints, and only the app
can continue from those. Without a board, the lines are set all the same. Many
virtual ports have no such lines, and the script then ends with an error.
"""
from bothwire import Bothwire

ser = Bothwire()


def show_lines(label):
    status = ser.modem_status()
    ser.log(f"{label}: " + "  ".join(f"{k.upper()}={v}" for k, v in status.items()), "info")


show_lines("At the start")

ser.breakpoint("Arduino: reset the board with DTR?")
ser.set_dtr(False)
ser.sleep(0.1)
ser.set_dtr(True)  # the change from off to on is what resets
ser.log("Arduino reset sent", "info")
show_lines("After the Arduino reset")

ser.breakpoint("ESP32: reset the board, so that it runs its program?")
ser.set_dtr(False)  # GPIO0 high: a normal start
ser.set_rts(True)  # EN low: in reset
ser.sleep(0.1)
ser.set_rts(False)  # EN high: starts
ser.log("ESP32 reset sent", "info")

ser.breakpoint("ESP32: restart it in download mode?")
ser.set_dtr(False)
ser.set_rts(True)  # EN low: in reset
ser.sleep(0.1)
# No pause between the next two. With both lines on, EN is released, and only the
# capacitor on EN keeps the chip in reset until GPIO0 is low.
ser.set_dtr(True)
ser.set_rts(False)  # GPIO0 low while EN rises: download mode
ser.sleep(0.05)
ser.set_dtr(False)  # GPIO0 is read only at the start
ser.log("Look for 'waiting for download' at 115200 baud", "info")

ser.breakpoint("ESP32: back to its program?")
ser.set_rts(True)
ser.sleep(0.1)
ser.set_rts(False)
ser.log("ESP32 reset sent", "info")

for i in range(5):
    show_lines(f"Sample {i + 1} of 5")
    ser.sleep(1)
