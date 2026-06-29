#!/usr/bin/env bash
# Binate UI end-to-end test runner.
#
# Flow: build the Tauri debug binary if needed, start a virtual X display
# (Xvfb), then run WebdriverIO. tauri-driver is started/stopped from
# wdio.conf.ts.
#
# Usage:
#   scripts/e2e.sh                # headless (Xvfb), CI-friendly
#   scripts/e2e.sh --headed       # use existing $DISPLAY (watch the window)
#   scripts/e2e.sh --spec <glob>  # run a single spec
set -euo pipefail

cd "$(dirname "$0")/.."

HEADED=0
WDIO_ARGS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --headed) HEADED=1; shift ;;
    --spec) WDIO_ARGS+=(--spec "$2"); shift 2 ;;
    *) WDIO_ARGS+=("$1"); shift ;;
  esac
done

if ! command -v tauri-driver >/dev/null; then
  echo "tauri-driver not found on PATH. Run: cargo install tauri-driver" >&2
  exit 1
fi
if ! command -v WebKitWebDriver >/dev/null; then
  echo "WebKitWebDriver not found. Run: sudo apt install webkit2gtk-driver" >&2
  exit 1
fi

BIN=src-tauri/target/debug/binate-ui
if [[ ! -x "$BIN" ]]; then
  # `tauri build` (not a plain `cargo build`) so the binary EMBEDS the built
  # frontend and the webview loads tauri://localhost — a local origin. A dev
  # binary would instead load the vite devUrl (a remote origin) and need a
  # running dev server; wdio.conf.ts uses the same build. --no-bundle skips the
  # installer toolchains; we only need the bare binary for WebDriver.
  echo "Building Tauri debug binary (frontend embedded)..."
  npx tauri build --debug --no-bundle
fi

RUNNER=(npx wdio run e2e/wdio.conf.ts "${WDIO_ARGS[@]}")

# Pre-flight: a leftover tauri-driver or WebKitWebDriver from an aborted run
# will cause "can not listen to address" or a hung session POST. Clean up any
# strays from previous runs before starting a new one. Only matches our own
# processes (same euid).
prekill() {
  pkill -u "$USER" -f 'tauri-driver$' 2>/dev/null || true
  pkill -u "$USER" -f 'WebKitWebDriver' 2>/dev/null || true
  pkill -u "$USER" -f 'src-tauri/target/debug/binate-ui$' 2>/dev/null || true
  pkill -u "$USER" -f 'e2e/virtual-serial.py' 2>/dev/null || true
  sleep 1
}
prekill
# And once more on exit — wdio's onComplete usually handles this, but if the
# script is Ctrl-C'd, tauri-driver/WKWD/app would otherwise orphan and block
# the next run.
trap prekill EXIT INT TERM

# Create a POOL of virtual serial ports (pty pairs) so each spec that opens a
# session gets its own. The app opens the port exclusively and configures
# termios; reusing one shared port across back-to-back specs leaves state that
# breaks the next spec's connect. A distinct port per spec keeps each isolated
# (behaves like a solo run). Exporting BINATE_EXTRA_PORTS makes them appear in
# the app's port list (see available_ports); specs pick one via BINATE_E2E_PORTS.
VPORTS=""
for i in 0 1 2 3; do
  p="/tmp/binate-e2e-tty-$i"
  python3 e2e/virtual-serial.py "$p" &
  for _ in $(seq 1 50); do [[ -e "$p" ]] && break; sleep 0.1; done
  if [[ ! -e "$p" ]]; then
    echo "virtual serial port $p did not appear" >&2
    exit 1
  fi
  VPORTS="${VPORTS:+$VPORTS,}$p"
done
export BINATE_EXTRA_PORTS="$VPORTS"
export BINATE_E2E_PORTS="$VPORTS"

if [[ "$HEADED" -eq 1 ]]; then
  "${RUNNER[@]}"
else
  xvfb-run -a --server-args="-screen 0 1400x900x24" "${RUNNER[@]}"
fi
