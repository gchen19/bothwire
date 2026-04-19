#!/usr/bin/env python3
"""pymodbus client driver for the Tier-3 server-side integration tests.

Spawned by `src-tauri/tests/modbus_integration.rs`. Connects to a Modbus
TCP server at `--host:port` and runs a fixed sequence of assertions
against it — writes some values, reads them back, triggers an illegal-
address exception. Exits 0 on full pass, 1 on any failure (prints the
failing assertion to stderr).

Targets `pymodbus>=3.7,<3.8` (same pin as `pymodbus_server.py`).
"""

import argparse
import asyncio
import sys

from pymodbus.client import AsyncModbusTcpClient
from pymodbus.exceptions import ModbusIOException


async def run(host: str, port: int) -> None:
    client = AsyncModbusTcpClient(host, port=port)
    ok = await client.connect()
    if not ok:
        raise RuntimeError(f"could not connect to {host}:{port}")

    # --- FC03 on a freshly-zeroed simulator returns zeros.
    r = await client.read_holding_registers(0, count=5)
    assert r.registers == [0, 0, 0, 0, 0], f"initial holding regs: {r.registers}"

    # --- FC06 write, FC03 read back.
    w = await client.write_register(100, 0x1234)
    assert not w.isError(), f"fc06 write errored: {w}"
    r = await client.read_holding_registers(100, count=1)
    assert r.registers == [0x1234], f"fc06 roundtrip got {r.registers}"

    # --- FC10 write-multiple + read back.
    w = await client.write_registers(200, [0x0001, 0x0002, 0xCAFE, 0xBABE])
    assert not w.isError(), f"fc10 write errored: {w}"
    r = await client.read_holding_registers(200, count=4)
    assert r.registers == [0x0001, 0x0002, 0xCAFE, 0xBABE], (
        f"fc10 roundtrip got {r.registers}"
    )

    # --- FC05 + FC01 coil roundtrip.
    w = await client.write_coil(42, True)
    assert not w.isError(), f"fc05 errored: {w}"
    r = await client.read_coils(42, count=1)
    assert r.bits[0] is True, f"fc05 roundtrip got {r.bits[:1]}"

    # --- FC0F + FC01 multi-coil roundtrip.
    pattern = [True, False, True, True, False, False, True, False]
    w = await client.write_coils(50, pattern)
    assert not w.isError(), f"fc0f errored: {w}"
    r = await client.read_coils(50, count=8)
    assert list(r.bits[:8]) == pattern, f"fc0f roundtrip got {r.bits[:8]}"

    # --- Illegal address produces an exception response.
    r = await client.read_holding_registers(0xFFFE, count=5)
    assert r.isError(), (
        f"out-of-range read should have been an exception, got {r}"
    )

    client.close()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, required=True)
    args = parser.parse_args()

    try:
        asyncio.run(run(args.host, args.port))
    except AssertionError as e:
        print(f"FAIL: {e}", file=sys.stderr)
        return 1
    except (ModbusIOException, RuntimeError) as e:
        print(f"FAIL (io): {e}", file=sys.stderr)
        return 1
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
