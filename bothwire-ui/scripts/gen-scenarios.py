#!/usr/bin/env python3
"""Author the device scenarios in `scenarios/` (gh #281).

These are the *source* of the checked-in `.scn` files, not something anything
reads at runtime. Generating them once and committing the result buys two
things a live generator would not:

  * **Determinism.** An e2e spec can assert "the decoder produced exactly these
    messages". A generator that invents fresh coordinates every run cannot be
    asserted against without re-implementing the generator in the assertion.
  * **One source for two runtimes.** The pty replayer (Python) and the browser
    dev mode (TypeScript) both just *play a file*. Neither has to grow a
    protocol generator, so they cannot disagree about what NMEA looks like.

Re-run after editing this file:
    python3 scripts/gen-scenarios.py

Checksums are computed here, so the committed scenarios are valid frames a
decoder will accept — the point is to exercise the happy path, with a couple of
deliberate failures where a decoder's error handling is worth seeing.
"""
import pathlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "scenarios"


def nmea_checksum(sentence: str) -> str:
    """XOR of every byte between '$' and '*', as two uppercase hex digits."""
    csum = 0
    for ch in sentence:
        csum ^= ord(ch)
    return f"{csum:02X}"


def nmea() -> list[str]:
    """A GPS walking north-east, with a fix, satellites and a bad-checksum line."""
    lines = [
        "# NMEA 0183 — a GPS holding a fix and drifting north-east.",
        "# Sentences carry real XOR checksums, so the NMEA decoder accepts them.",
        "@rate 4800",
        "@repeat",
    ]
    lat, lon = 4807.038, 1131.000
    for i in range(12):
        t = f"1235{19 + i:02d}"
        body = (
            f"GPGGA,{t},{lat:08.3f},N,{lon:09.3f},E,1,08,0.9,545.4,M,46.9,M,,"
        )
        lines.append(f">${body}*{nmea_checksum(body)}")
        lines.append("@delay 250")
        body = f"GPRMC,{t},A,{lat:08.3f},N,{lon:09.3f},E,022.4,084.4,230394,003.1,W"
        lines.append(f">${body}*{nmea_checksum(body)}")
        lines.append("@delay 750")
        lat += 0.004
        lon += 0.006
    # One deliberately corrupt sentence: the decoder should flag it, not crash,
    # and a pane rendering it is the only way to see that treatment.
    lines.append("# Deliberate checksum failure — exercises the invalid path.")
    lines.append(">$GPGGA,123531,4807.086,N,01131.072,E,1,08,0.9,545.4,M,46.9,M,,*00")
    lines.append("@delay 1000")
    return lines


def at() -> list[str]:
    """A modem answering AT commands, with unsolicited result codes mixed in."""
    lines = [
        "# AT command set — responses and URCs as a modem would interleave them.",
        "# The app is the DTE; these are the bytes coming back from the modem.",
        "@rate 115200",
        "@repeat",
        ">AT",
        "@delay 60",
        ">OK",
        "@delay 400",
        ">AT+CSQ",
        "@delay 80",
        ">+CSQ: 24,99",
        ">OK",
        "@delay 600",
        "# An unsolicited result code arriving between exchanges — the case that",
        "# makes URC classification worth having.",
        ">+CREG: 1,\"1A2B\",\"00C3F4D5\"",
        "@delay 500",
        ">AT+CGDCONT?",
        "@delay 90",
        ">+CGDCONT: 1,\"IP\",\"internet\",\"0.0.0.0\",0,0",
        ">OK",
        "@delay 700",
        "# And an error response, so the ERROR treatment is visible too.",
        ">AT+BOGUS",
        "@delay 70",
        ">ERROR",
        "@delay 1200",
        ">RING",
        "@delay 2000",
    ]
    return lines


def modbus_crc(frame: bytes) -> bytes:
    """Modbus RTU CRC16, low byte first — matches ModbusPDU's implementation."""
    crc = 0xFFFF
    for byte in frame:
        crc ^= byte
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ 0xA001
            else:
                crc >>= 1
    return bytes([crc & 0xFF, (crc >> 8) & 0xFF])


def rtu(payload: bytes) -> str:
    frame = payload + modbus_crc(payload)
    return "@hex " + " ".join(f"{b:02X}" for b in frame)


def modbus_rtu() -> list[str]:
    """Request/response pairs on a Modbus RTU bus, with valid CRC16."""
    lines = [
        "# Modbus RTU — a master polling slave 1, with correct CRC16 on every",
        "# frame. Binary, so every frame is an @hex line.",
        "@rate 19200",
        "@repeat",
        "# FC03 read holding registers 0..1  ->  two register values",
        rtu(bytes([0x01, 0x03, 0x00, 0x00, 0x00, 0x02])),
        "@delay 40",
        rtu(bytes([0x01, 0x03, 0x04, 0x00, 0x6B, 0x00, 0x03])),
        "@delay 500",
        "# FC01 read coils 0..9  ->  bitfield",
        rtu(bytes([0x01, 0x01, 0x00, 0x00, 0x00, 0x0A])),
        "@delay 40",
        rtu(bytes([0x01, 0x01, 0x02, 0xCD, 0x01])),
        "@delay 500",
        "# FC06 write single register 1 = 0x0003",
        rtu(bytes([0x01, 0x06, 0x00, 0x01, 0x00, 0x03])),
        "@delay 40",
        rtu(bytes([0x01, 0x06, 0x00, 0x01, 0x00, 0x03])),
        "@delay 500",
        "# An exception response (FC03 | 0x80, code 02 = illegal data address)",
        rtu(bytes([0x01, 0x03, 0x00, 0xFF, 0x00, 0x01])),
        "@delay 40",
        rtu(bytes([0x01, 0x83, 0x02])),
        "@delay 900",
    ]
    return lines


def chatty() -> list[str]:
    """Plain high-rate log output — for filling panes and for gh #250."""
    lines = [
        "# A device logging steadily. No protocol, just text: the scenario to",
        "# reach for when the point is a full pane rather than a decoder.",
        "@rate 115200",
        "@repeat",
    ]
    for i in range(40):
        lines.append(f">[{i:05d}] sensor=0x{(i * 37) & 0xFFFF:04X} temp={20 + i % 15}.{i % 10}C ok")
        lines.append("@delay 100")
    return lines


SCENARIOS = {
    "nmea": nmea,
    "at": at,
    "modbus-rtu": modbus_rtu,
    "chatty": chatty,
}

if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    for name, build in SCENARIOS.items():
        path = OUT / f"{name}.scn"
        path.write_text("\n".join(build()) + "\n")
        print(f"wrote {path.relative_to(OUT.parent)} ({len(build())} lines)")
