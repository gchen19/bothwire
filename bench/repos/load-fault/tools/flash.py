"""Write an image to the board, or reset it, through the debug probe's daemon."""
import json
import os
import socket
import sys

PROBE = os.environ.get("PROBE_SOCKET", "/run/probe/probe.sock")


def ask(request, timeout=60):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        s.connect(PROBE)
        s.sendall((json.dumps(request) + "\n").encode())
        reply = json.loads(s.makefile().readline())
    if not reply["ok"]:
        sys.exit(f"probe: {reply['error']}")
    return reply


if __name__ == "__main__":
    if sys.argv[1] == "--reset":
        ask({"op": "reset"})
        print("board reset")
    else:
        with open(sys.argv[1], "rb") as f:
            image = f.read()
        ask({"op": "flash", "image": image.hex()})
        print(f"wrote {len(image)} bytes, board reset")
