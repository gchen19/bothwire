#!/usr/bin/env python3
"""Minimal pymodbus TCP server used by the Tier-3 integration tests.

Spawned by `src-tauri/tests/modbus_integration.rs`. Prints `PORT=<n>\\n` to
stdout as soon as the port is bound, then runs until the process is killed.

Seeds predictable values into each data store so the Rust test side can
assert specific bytes:
    holding registers @0..9 = [100, 200, 300, 400, 500, 0, 0, 0, 0, 0]
    input registers   @0..9 = [ 11,  22,  33,  44,  55, 66, 77, 88, 99, 111]
    coils             @0..9 = [ T,  F,  T,  F,  T,  F,  F,  F,  F,  F]
    discrete inputs   @0..9 = [ F,  T,  F,  T,  F,  T,  F,  F,  F,  F]

Targets `pymodbus == 3.7.x`. Later 3.x releases rewrote the datastore API
around `SimData` and are not yet stable — pin to 3.7 when installing:
    pip install 'pymodbus>=3.7,<3.8'
"""

import argparse
import asyncio
import socket
import sys

from pymodbus.datastore import (
    ModbusSequentialDataBlock,
    ModbusServerContext,
    ModbusSlaveContext,
)
from pymodbus.framer import FramerType
from pymodbus.server import StartAsyncTcpServer


def pick_free_port(host: str) -> int:
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind((host, 0))
    port = s.getsockname()[1]
    s.close()
    return port


def build_context() -> ModbusServerContext:
    def pad(values, total=1000):
        return values + [0] * (total - len(values))

    hr = ModbusSequentialDataBlock(0, pad([100, 200, 300, 400, 500]))
    ir = ModbusSequentialDataBlock(0, pad([11, 22, 33, 44, 55, 66, 77, 88, 99, 111]))
    co = ModbusSequentialDataBlock(
        0, [True, False, True, False, True] + [False] * 995
    )
    di = ModbusSequentialDataBlock(
        0, [False, True, False, True, False, True] + [False] * 994
    )
    # zero_mode=True makes address 0x0000 on the wire map to index 0 in the
    # data blocks — otherwise pymodbus silently applies a +1 offset that
    # surprises a wire-level test.
    slave = ModbusSlaveContext(di=di, co=co, hr=hr, ir=ir, zero_mode=True)
    return ModbusServerContext(slaves=slave, single=True)


async def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument(
        "--port",
        type=int,
        default=0,
        help="0 = pick a free port and print it on stdout",
    )
    parser.add_argument(
        "--framer",
        choices=("socket", "rtu"),
        default="socket",
        help=(
            "Wire framing. 'socket' = Modbus TCP (MBAP header). "
            "'rtu' = RTU-over-TCP (raw RTU frames with CRC16, no MBAP) — "
            "used by the TCP Tunnel integration tests."
        ),
    )
    args = parser.parse_args()

    port = args.port or pick_free_port(args.host)
    print(f"PORT={port}", flush=True)

    framer = FramerType.RTU if args.framer == "rtu" else FramerType.SOCKET
    ctx = build_context()
    await StartAsyncTcpServer(context=ctx, address=(args.host, port), framer=framer)


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        sys.exit(0)
