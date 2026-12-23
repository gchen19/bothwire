"""Write an image to the board through its serial bootloader."""
import sys

import serial


def main():
    port, path = sys.argv[1:3]
    with open(path, "rb") as f:
        image = f.read()
    try:
        s = serial.Serial(port, 115200, timeout=5, exclusive=True)
    except serial.SerialException as exc:
        sys.exit(f"flash: cannot open {port}: {exc}")
    with s:
        s.write(b"\x03\rbootloader\r")
        if b"BOOT READY" not in s.read_until(b"BOOT READY"):
            sys.exit("flash: no answer from the bootloader")
        s.read_until(b"\n")
        s.write(len(image).to_bytes(4, "big") + image)
        answer = s.read_until(b"BOOT OK")
        if b"BOOT OK" not in answer:
            sys.exit(f"flash: failed: {answer!r}")
    print(f"wrote {len(image)} bytes, board is restarting")


if __name__ == "__main__":
    main()
