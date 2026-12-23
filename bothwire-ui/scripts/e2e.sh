#!/usr/bin/env bash
# Bothwire UI end-to-end test runner.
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

# -- Per-run isolation (gh #134) -------------------------------------------
# 1. Dynamic WebDriver port so a local run and a CI job on the same box don't
#    fight over one tauri-driver (the old fixed 4444 silently reused whichever
#    driver was already up). wdio.conf.ts reads BOTHWIRE_WDIO_PORT.
free_port() {
  python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()'
}
if [[ -z "${BOTHWIRE_WDIO_PORT:-}" ]]; then
  BOTHWIRE_WDIO_PORT="$(free_port)"
fi
if [[ -z "${BOTHWIRE_WDIO_NATIVE_PORT:-}" ]]; then
  BOTHWIRE_WDIO_NATIVE_PORT="$(free_port)"
fi
export BOTHWIRE_WDIO_PORT BOTHWIRE_WDIO_NATIVE_PORT
echo "BOTHWIRE_WDIO_PORT=$BOTHWIRE_WDIO_PORT BOTHWIRE_WDIO_NATIVE_PORT=$BOTHWIRE_WDIO_NATIVE_PORT"

# 2. Isolate the app's persisted config/data in a throwaway dir so e2e instances
#    never read or clobber the real app's settings (or each other's). Tauri v2
#    stores under $XDG_CONFIG_HOME/$XDG_DATA_HOME keyed by the bundle identifier.
#    NB: we intentionally do NOT touch XDG_CACHE_HOME — WebKit keeps its glyph/
#    render cache there, and cold-starting it shifts font anti-aliasing enough to
#    trip the 0%-tolerance visual spec. Only config + data (the actual app state)
#    are isolated, exactly as gh #134 specifies.
E2E_STATE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/bothwire-e2e-state.XXXXXX")"
export XDG_CONFIG_HOME="$E2E_STATE_DIR/config"
export XDG_DATA_HOME="$E2E_STATE_DIR/data"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"

# 2b. Isolate the IPC socket namespace (gh #262). Socket addresses are global to
#     the machine, so without this the app under test performs gh #186 external-
#     session discovery against the real /tmp and finds every other Bothwire on the
#     box — another agent's e2e run, a developer's app, a stray `bothwire direct`.
#     Each one adds a row to the sessions pane, which breaks every visual
#     baseline containing the sidebar, intermittently and only when the box is
#     busy. ipc.rs reads BOTHWIRE_SOCKET_DIR and defaults to /tmp when unset, so
#     production paths are untouched.
#
#     The directory is short on purpose: a Unix socket address is capped at ~108
#     bytes (sun_path) and a session address spends 57 of them on
#     "/bothwire-<uuid>.sock". Guard it rather than discover the limit as an
#     opaque bind failure mid-run.
#     Deliberately NOT under $E2E_STATE_DIR: that follows $TMPDIR, which on a
#     self-hosted runner is the 46-character
#     /home/user/actions-runner-binate/_work/_temp — a socket address there
#     comes to ~127 bytes and cannot bind. Anchor at /tmp with a short name so
#     the budget holds wherever the run happens, and keep the guard for the
#     case where even /tmp is remapped.
BOTHWIRE_SOCKET_DIR="$(mktemp -d /tmp/bnt.XXXXXX)"
export BOTHWIRE_SOCKET_DIR
SOCK_ADDR_LEN=$(( ${#BOTHWIRE_SOCKET_DIR} + 57 ))
if (( SOCK_ADDR_LEN > 100 )); then
  echo "[e2e] ERROR: BOTHWIRE_SOCKET_DIR is too long ($BOTHWIRE_SOCKET_DIR)." >&2
  echo "[e2e]        A session socket address would be ~${SOCK_ADDR_LEN} bytes, over the" >&2
  echo "[e2e]        ~108-byte sun_path limit." >&2
  exit 1
fi
echo "[e2e] socket namespace: $BOTHWIRE_SOCKET_DIR"

# 3. Font-environment fingerprint. Visual baselines are only valid for the exact
#    font set they were captured against; an unrelated package install can shift
#    WebKit's fontconfig fallback and break the visual spec with a cryptic pixel
#    diff (gh #134). Log the fingerprint every run so drift is visible in CI
#    logs, and — if a reference has been captured (e2e/fonts.fingerprint) — warn
#    (or fail under BOTHWIRE_E2E_STRICT_FONTS=1) when it changes.
if command -v fc-list >/dev/null 2>&1; then
  FONT_FP="$(fc-list : family file 2>/dev/null | sort | sha256sum | cut -d' ' -f1)"
  echo "[e2e] font fingerprint: $FONT_FP"
  REF="e2e/fonts.fingerprint"
  if [[ -f "$REF" ]] && [[ "$(cat "$REF")" != "$FONT_FP" ]]; then
    MSG="font environment changed (fingerprint $(cat "$REF") -> $FONT_FP) — visual baselines may be invalid"
    if [[ "${BOTHWIRE_E2E_STRICT_FONTS:-0}" == "1" ]]; then
      echo "[e2e] ERROR: $MSG" >&2; exit 1
    else
      echo "[e2e] WARNING: $MSG" >&2
    fi
  fi
fi

if ! command -v tauri-driver >/dev/null; then
  echo "tauri-driver not found on PATH. Run: cargo install tauri-driver" >&2
  exit 1
fi
if ! command -v WebKitWebDriver >/dev/null; then
  echo "WebKitWebDriver not found. Run: sudo apt install webkit2gtk-driver" >&2
  exit 1
fi

BIN=src-tauri/target/debug/bothwire-ui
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
# will cause "can not listen to address" or a hung session POST, and a leftover
# app or pty server holds a port the next run needs. Clean up strays before
# starting, and again on exit.
#
# Only ever touch processes this checkout started (gh #348). Matching by name
# alone killed every tauri-driver and app on the machine, so a second runner, a
# developer's local run or another project's E2E on the same box lost its driver
# mid-spec. `-u` doesn't help: the runner and the developer are one account.
#
# Everything this run starts inherits BOTHWIRE_E2E_OWNER (node -> tauri-driver ->
# WebKitWebDriver -> app, the same chain that carries BOTHWIRE_SOCKET_DIR to the
# app), so a process is ours when its environment carries this checkout's
# marker. That also covers orphans from an aborted earlier run of this checkout,
# which is the case the pre-flight exists for. Two runs in one checkout are not
# supported anyway: they would share target/.
BOTHWIRE_E2E_OWNER="$PWD"
export BOTHWIRE_E2E_OWNER

# PIDs whose command line matches $1 and whose environment carries our marker.
own_pids() {
  local pid
  for pid in $(pgrep -u "$(id -u)" -f "$1" 2>/dev/null); do
    [[ "$pid" == "$$" ]] && continue
    if tr '\0' '\n' < "/proc/$pid/environ" 2>/dev/null \
        | grep -qxF "BOTHWIRE_E2E_OWNER=$BOTHWIRE_E2E_OWNER"; then
      echo "$pid"
    fi
  done
}
prekill() {
  local pattern pids
  # The old 'tauri-driver$' never matched: wdio starts it with --port args, so
  # its command line doesn't end in the name. The marker makes a looser pattern
  # safe.
  for pattern in '(^|/)tauri-driver( |$)' 'WebKitWebDriver' \
      '(^|/)bothwire-ui( |$)' 'e2e/virtual-serial.py'; do
    pids="$(own_pids "$pattern")"
    if [[ -n "$pids" ]]; then
      echo "[e2e] cleanup: stopping this checkout's ${pattern}: $(echo $pids)"
      # shellcheck disable=SC2086 # one PID per word
      kill $pids 2>/dev/null || true
    fi
  done
  sleep 1
}
cleanup() {
  prekill
  # Drop the throwaway app-state dir created for this run (gh #134) and the
  # separate short-path socket dir (gh #262).
  [[ -n "${E2E_STATE_DIR:-}" ]] && rm -rf "$E2E_STATE_DIR" 2>/dev/null || true
  [[ -n "${BOTHWIRE_SOCKET_DIR:-}" ]] && rm -rf "$BOTHWIRE_SOCKET_DIR" 2>/dev/null || true
}
# Pre-flight kills strays only — must NOT remove the state dir we just created.
prekill
# And once more on exit — wdio's onComplete usually handles the process kills,
# but if the script is Ctrl-C'd, tauri-driver/WKWD/app would otherwise orphan
# and block the next run; also drop the temp state dir.
trap cleanup EXIT INT TERM

# Create a POOL of virtual serial ports (pty pairs) so each spec that opens a
# session gets its own. The app opens the port exclusively and configures
# termios; reusing one shared port across back-to-back specs leaves state that
# breaks the next spec's connect. A distinct port per spec keeps each isolated
# (behaves like a solo run). Exporting BOTHWIRE_EXTRA_PORTS makes them appear in
# the app's port list (see available_ports); specs pick one via BOTHWIRE_E2E_PORTS.
#
# Index registry — one per spec that opens a session, and they must not share:
#   0  batch-debug        1  interactive-debug     2  scripting
#   3  visual             4  pane-overflow (gh #235)   5  a11y (gh #245)
#   6  keyboard (gh #322)
# reconnect (gh #302) runs its own device, see below.
# Adding a session-opening spec means adding an index here too; picking an index
# that does not exist leaves the spec with an empty port and a connect that
# never completes.
VPORTS=""
for i in 0 1 2 3 4 5 6; do
  p="/tmp/bothwire-e2e-tty-$i"
  python3 e2e/virtual-serial.py "$p" &
  for _ in $(seq 1 50); do [[ -e "$p" ]] && break; sleep 0.1; done
  if [[ ! -e "$p" ]]; then
    echo "virtual serial port $p did not appear" >&2
    exit 1
  fi
  VPORTS="${VPORTS:+$VPORTS,}$p"
done
# Two names for the one device reconnect.e2e.ts starts, unplugs and brings back
# under the other name. A port with a USB identity is listed only while it
# exists, so these change nothing for the other specs or their baselines.
RECONNECT_ID="2fe3:0004:E2E-RECONNECT"
export BOTHWIRE_EXTRA_PORTS="$VPORTS,$BOTHWIRE_SOCKET_DIR/dev-a=$RECONNECT_ID,$BOTHWIRE_SOCKET_DIR/dev-b=$RECONNECT_ID"
export BOTHWIRE_E2E_PORTS="$VPORTS"

# Report *only* the pool, suppressing the real hardware scan (gh #240). The home
# screen now renders the port list, and this box enumerates forty-odd ports —
# four FTDI channels from the Modbus HIL bench plus every /dev/ttyS* stub Linux
# reports whether or not a UART exists behind it. A different machine reports a
# different set, so without this no baseline containing that list could ever
# reproduce. See `available_ports` in src-tauri/src/serial.rs; unset in
# production.
export BOTHWIRE_PORTS_ONLY=1

# Visual-baseline regeneration (gh #200). The env var is translated into the
# image-comparison core's `--update-visual-baseline` argv flag by
# e2e/visualBaseline.ts, from wdio.conf.ts — so it works for a direct `wdio run`
# too, and stays scoped to the tags a --spec/grep subset actually captures. All
# this needs to add is the reminder that the capture run verifies nothing.
if [[ "${UPDATE_VISUAL_BASELINE:-0}" == "1" ]]; then
  echo "[e2e] UPDATE_VISUAL_BASELINE=1 — capturing baselines; every visual check will 'pass' trivially."
  echo "[e2e] Re-run WITHOUT the flag afterwards to verify the fresh baselines reproduce at 0%."
fi

if [[ "$HEADED" -eq 1 ]]; then
  "${RUNNER[@]}"
else
  # The virtual screen caps how large a window setWindowSize can produce, so it
  # must be at least as wide as the widest capture in visual.e2e.ts (gh #243).
  # Overridable for a one-off, but the default has to cover the responsive set.
  xvfb-run -a --server-args="-screen 0 ${BOTHWIRE_XVFB_SCREEN:-1920x1200x24}" "${RUNNER[@]}"
fi

if [[ "${UPDATE_VISUAL_BASELINE:-0}" == "1" ]]; then
  echo "[e2e] Baselines captured. NOT yet verified — now run without the flag:"
  echo "[e2e]   npm run e2e -- ${WDIO_ARGS[*]:-}"
fi
