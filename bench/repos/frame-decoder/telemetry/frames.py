"""Record framing: see doc/protocol.md."""
import binascii

FLAG = b"\x7e"


def unescape(raw):
    return raw.replace(b"\x7d\x5d", b"\x7d").replace(b"\x7d\x5e", b"\x7e")


class Decoder:
    """Feed it bytes as they arrive; it returns the complete records in them."""

    def feed(self, data):
        records = []
        for raw in data.split(FLAG):
            body = unescape(raw)
            if len(body) < 3:
                continue
            crc = int.from_bytes(body[-2:], "little")
            if binascii.crc_hqx(body[:-2], 0xFFFF) == crc:
                records.append((body[0], bytes(body[1:-2])))
        return records
