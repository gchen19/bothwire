#!/usr/bin/env python3
"""Minimal pymodbus *serial* (RTU/ASCII) server for the Tier-3.5 HIL tests.

Spawned by `src-tauri/tests/common/hil.rs` on the **server** USB-RS485 adapter,
while Bothwire's `ModbusClient` drives the **DUT** adapter on the same physical
RS485 bus (A+/A+, B-/B- shorted). Unlike the TCP fixture this binds a real tty,
so it exercises real UART timing, RS485 direction control, and 3.5-char framing.

Seeds the same predictable values the TCP fixture (`pymodbus_server.py`) uses so
the Rust assertions line up:
    holding registers @0..9 = [100, 200, 300, 400, 500, 0, 0, 0, 0, 0]
    input registers   @0..9 = [ 11,  22,  33,  44,  55, 66, 77, 88, 99, 111]
    coils             @0..9 = [ T,  F,  T,  F,  T,  F,  F,  F,  F,  F]
    discrete inputs   @0..9 = [ F,  T,  F,  T,  F,  T,  F,  F,  F,  F]

Prints `READY\\n` to stdout once the port is open, then serves until killed.

Targets `pymodbus == 3.7.x` + pyserial (see the venv setup in hil.rs).
"""

import argparse
import asyncio
import sys

from pymodbus.datastore import (
    ModbusSequentialDataBlock,
    ModbusServerContext,
    ModbusSlaveContext,
)
from pymodbus.framer import FramerType
from pymodbus.server import StartAsyncSerialServer


def build_context() -> ModbusServerContext:
    def pad(values, total=1000):
        return values + [0] * (total - len(values))

    hr = ModbusSequentialDataBlock(0, pad([100, 200, 300, 400, 500]))
    ir = ModbusSequentialDataBlock(0, pad([11, 22, 33, 44, 55, 66, 77, 88, 99, 111]))
    co = ModbusSequentialDataBlock(0, [True, False, True, False, True] + [False] * 995)
    di = ModbusSequentialDataBlock(
        0, [False, True, False, True, False, True] + [False] * 994
    )
    # zero_mode=True: wire address 0x0000 maps to index 0 (no silent +1 offset).
    slave = ModbusSlaveContext(di=di, co=co, hr=hr, ir=ir, zero_mode=True)
    return ModbusServerContext(slaves=slave, single=True)


async def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", required=True, help="serial device path (tty)")
    parser.add_argument("--baud", type=int, default=9600)
    parser.add_argument("--parity", choices=("N", "E", "O"), default="N")
    parser.add_argument("--stopbits", type=int, choices=(1, 2), default=1)
    parser.add_argument("--bytesize", type=int, choices=(7, 8), default=8)
    parser.add_argument(
        "--framer", choices=("rtu", "ascii"), default="rtu", help="RTU or ASCII framing"
    )
    args = parser.parse_args()

    framer = FramerType.ASCII if args.framer == "ascii" else FramerType.RTU
    ctx = build_context()

    print("READY", flush=True)
    await StartAsyncSerialServer(
        context=ctx,
        framer=framer,
        port=args.port,
        baudrate=args.baud,
        parity=args.parity,
        stopbits=args.stopbits,
        bytesize=args.bytesize,
        timeout=0.1,
    )


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        sys.exit(0)
