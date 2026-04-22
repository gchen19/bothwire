"""Binate Python scripting client.

Provides the Binate class for automating serial interactions through
a running Binate session. All data flows through Binate's terminal view,
so hex view, logging, and TX/RX counters all work while scripts run.

Usage:
    from binate import Binate

    ser = Binate()
    ser.send("AT\\r\\n")
    ser.wait_for("OK", timeout=5)
"""

from binate.client import Binate, BinateError, TimeoutError, DisconnectedError

__all__ = ["Binate", "BinateError", "TimeoutError", "DisconnectedError"]
__version__ = "0.1.0"
