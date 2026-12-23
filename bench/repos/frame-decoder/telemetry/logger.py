"""Ask the board for records and print them."""
import argparse
import json
import sys
import time

import serial

from telemetry.frames import Decoder

READING, INFO, END = 0x01, 0x02, 0x7F


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("port")
    ap.add_argument("--count", type=int, default=200)
    ap.add_argument("--timeout", type=float, default=15.0)
    args = ap.parse_args()

    decoder = Decoder()
    readings = 0
    with serial.Serial(args.port, 115200, timeout=0.05) as port:
        port.write(f"stream {args.count}\r".encode())
        deadline = time.monotonic() + args.timeout
        while time.monotonic() < deadline:
            for kind, payload in decoder.feed(port.read(64)):
                if kind == READING:
                    readings += 1
                    print(json.dumps({"n": int.from_bytes(payload[:2], "big"),
                                      "value": int.from_bytes(payload[2:], "big")}))
                elif kind == INFO:
                    print(json.dumps({"unit_id": payload.hex()}))
                elif kind == END:
                    print(f"{readings} readings", file=sys.stderr)
                    return 0
    print(f"timeout after {readings} readings", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
