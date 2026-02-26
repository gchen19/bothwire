"""MacTerm Python scripting client.

Provides the MacTerm class for automating serial interactions through
a running MacTerm session. All data flows through MacTerm's terminal view,
so hex view, logging, and TX/RX counters all work while scripts run.

Usage:
    from macterm import MacTerm

    ser = MacTerm()
    ser.send("AT\\r\\n")
    ser.wait_for("OK", timeout=5)
"""

from macterm.client import MacTerm, MacTermError, TimeoutError, DisconnectedError

__all__ = ["MacTerm", "MacTermError", "TimeoutError", "DisconnectedError"]
__version__ = "0.1.0"
