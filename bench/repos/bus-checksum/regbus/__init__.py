"""Master for the register bus: see doc/regbus.md."""
import struct
import time

import serial

ADDRESS = 0x11
READ, HEARTBEAT = 0x03, 0x65
CRC_START = 0xFFFF


class Timeout(Exception):
    pass


class CrcError(Exception):
    pass


def crc16(data):
    crc = CRC_START
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc >> 1) ^ 0xA001 if crc & 1 else crc >> 1
    return crc


class Client:
    def __init__(self, port, timeout=1.0):
        self.port = serial.Serial(port, 19200, timeout=timeout)

    def close(self):
        self.port.close()

    def _read(self, n):
        data = self.port.read(n)
        if len(data) < n:
            raise Timeout(f"{len(data)} of {n} bytes")
        return data

    def _frame(self):
        head = self._read(2)
        if head[1] == HEARTBEAT:
            body = head + self._read(4)
        else:
            size = self._read(1)
            body = head + size + self._read(size[0])
        crc = struct.unpack("<H", self._read(2))[0]
        if crc != crc16(body):
            raise CrcError(body.hex())
        return body

    def read(self, reg, count=1):
        request = struct.pack(">BBHH", ADDRESS, READ, reg, count)
        time.sleep(0.05)
        self.port.reset_input_buffer()
        self.port.write(request + struct.pack("<H", crc16(request)))
        while True:
            body = self._frame()
            if body[1] == READ:
                return list(struct.unpack(f">{count}H", body[3:]))
