#!/bin/bash
# Quick serial terminal via screen with clean exit.
# Usage: ./serial.sh [port] [baud]
# Examples:
#   ./serial.sh                          # lists ports, prompts
#   ./serial.sh /dev/cu.usbserial-1410 115200
#
# Exit: Ctrl-A then K (or Ctrl-A then \) — screen dies cleanly.

set -euo pipefail

PORT="${1:-}"
BAUD="${2:-115200}"

# If no port given, list available ports and prompt
if [ -z "$PORT" ]; then
    echo "Available serial ports:"
    echo "---"
    ls /dev/cu.* 2>/dev/null | grep -v Bluetooth || echo "  (none found)"
    echo "---"
    read -rp "Port: " PORT
    [ -z "$PORT" ] && { echo "No port specified."; exit 1; }
    read -rp "Baud [115200]: " input_baud
    BAUD="${input_baud:-115200}"
fi

if [ ! -e "$PORT" ]; then
    echo "Error: $PORT does not exist."
    exit 1
fi

SESSION="serial-$$"

cleanup() {
    screen -S "$SESSION" -X quit 2>/dev/null || true
}
trap cleanup EXIT INT TERM HUP

echo "Connecting to $PORT @ $BAUD (session: $SESSION)"
echo "Exit: Ctrl-A then K  |  Detach: Ctrl-A then D"
echo "---"

screen -S "$SESSION" "$PORT" "$BAUD"
