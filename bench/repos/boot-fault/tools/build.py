"""Turn the settings in config.h into a firmware image."""
import json
import os
import re
import struct
import sys
import zlib


def settings(text):
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    text = re.sub(r"//[^\n]*", " ", text)
    return {k: int(v, 0) for k, v in
            re.findall(r"^[ \t]*#[ \t]*define[ \t]+CFG_(\w+)[ \t]+\(?(0[xX][0-9a-fA-F]+|\d+)[uUlL]*\)?[ \t]*$",
                       text, flags=re.M)}


def check(cfg):
    if "WDT_MS" in cfg and not 1 <= cfg["WDT_MS"] <= 1000:
        return "CFG_WDT_MS must be between 1 and 1000"
    dma = [v for k, v in cfg.items() if k.startswith("DMA_CH")]
    if sum(dma) > 2304:
        return f"DMA buffers take {sum(dma)} bytes, region DMARAM has 2304"
    return None


def main():
    source, target = sys.argv[1:3]
    with open(source, encoding="utf-8") as f:
        cfg = settings(f.read())
    problem = check(cfg)
    if problem:
        sys.exit(f"{source}: error: {problem}")
    blob = b"BWFW" + json.dumps(cfg, sort_keys=True).encode()
    blob += struct.pack(">I", zlib.crc32(blob))
    os.makedirs(os.path.dirname(target) or ".", exist_ok=True)
    with open(target, "wb") as f:
        f.write(blob)
    print(f"{target}: {len(blob)} bytes")


if __name__ == "__main__":
    main()
