"""Bothwire Python scripting client.

Provides the Bothwire class for automating serial interactions through
a running Bothwire session. All data flows through Bothwire's terminal view,
so hex view, logging, and TX/RX counters all work while scripts run.

Usage:
    from bothwire import Bothwire

    ser = Bothwire()
    ser.send("AT\\r\\n")
    ser.wait_for("OK", timeout=5)
"""

from bothwire.client import Bothwire, BothwireError, TimeoutError, DisconnectedError

__all__ = ["Bothwire", "BothwireError", "TimeoutError", "DisconnectedError"]
__version__ = "0.1.0"
