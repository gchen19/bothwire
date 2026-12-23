"""Temperatures from the sensor board."""
import re

import serial

BAUD = 115200
EOL = b"\n"


class Board:
    def __init__(self, port):
        self.port = serial.Serial(port, BAUD, timeout=2)

    def close(self):
        self.port.close()

    def command(self, text):
        """Send one command, return its answer line."""
        self.port.reset_input_buffer()
        self.port.write(text.encode() + EOL)
        echo = self.port.read_until(EOL)
        answer = self.port.read_until(EOL)
        if not answer.endswith(EOL):
            raise TimeoutError(f"no answer to {text!r}, got {echo + answer!r}")
        return answer.decode("ascii").strip()

    def temperature(self, n):
        answer = self.command(f"sensor get {n}")
        found = re.fullmatch(r"sensor (\d+): temp=(-?[\d.]+) C", answer)
        if not found or int(found.group(1)) != n:
            raise ValueError(f"unexpected answer {answer!r}")
        return float(found.group(2))
