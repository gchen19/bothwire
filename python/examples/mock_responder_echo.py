#!/usr/bin/env python3
"""
Mock device responder — simple command-response simulator.

This script acts as a simulated serial device. It reads commands from stdin
(which is connected to the PTY master) and writes responses to stdout.

Usage:
    bothwire script run --mock-responder python/examples/mock_responder_echo.py python/examples/mock_test.py

Simulates a device with these commands:
    AT      -> OK
    AT+VER  -> +VER: MockDevice 1.0\\nOK
    AT+RST  -> OK (resets counter)
    PING    -> PONG
    Any other input is echoed back with a prompt.
"""
import sys

counter = 0

while True:
    try:
        line = sys.stdin.readline()
        if not line:
            break
        cmd = line.strip()
        if not cmd:
            sys.stdout.write("mock> ")
            sys.stdout.flush()
            continue

        counter += 1

        if cmd == "AT":
            sys.stdout.write("OK\r\n")
        elif cmd == "AT+VER":
            sys.stdout.write("+VER: MockDevice 1.0\r\nOK\r\n")
        elif cmd == "AT+RST":
            counter = 0
            sys.stdout.write("OK\r\n")
        elif cmd == "PING":
            sys.stdout.write("PONG\r\n")
        else:
            sys.stdout.write(f"ERROR: unknown command '{cmd}'\r\n")

        sys.stdout.flush()
    except (EOFError, BrokenPipeError):
        break
