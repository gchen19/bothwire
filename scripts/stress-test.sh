#!/bin/bash
#
# stress-test.sh — Virtual serial stress test for visual QA
#
# Creates a PTY pair, prints the slave device path so you can connect
# Bothwire to it, then blasts configurable data patterns through the
# master side. Use this to visually assess display fluidity of the
# terminal, hex view, decoder view, etc.
#
# Usage:
#   ./scripts/stress-test.sh [mode] [options]
#
# Modes:
#   continuous   Blast data as fast as possible (default)
#   burst        Send large chunks with configurable gaps
#   ascii        Stream readable ASCII text lines
#   mixed        Alternate between ASCII text and binary data
#   ramp         Start slow, ramp up speed over time
#   modbus       Send Modbus RTU-like frames (for decoder testing)
#   at           Send AT command/response sequences (for decoder testing)
#
# Options:
#   --size SIZE      Total data to send (default: 10M). Supports K/M/G suffixes
#   --chunk CHUNK    Bytes per write (default: 4096)
#   --delay DELAY    Microseconds between writes (default: 0)
#   --burst-gap GAP  Milliseconds between bursts in burst mode (default: 100)
#   --burst-size BS  Bytes per burst in burst mode (default: 32768)
#   --ramp-from BPS  Starting bytes/sec for ramp mode (default: 1000)
#   --ramp-to BPS    Ending bytes/sec for ramp mode (default: 1000000)
#   --ramp-time SEC  Seconds to ramp over (default: 30)
#   --help           Show this help
#
# Examples:
#   # Blast 10 MB as fast as possible
#   ./scripts/stress-test.sh continuous
#
#   # Slow ASCII stream for readability testing
#   ./scripts/stress-test.sh ascii --delay 1000
#
#   # Burst mode: 32K bursts every 100ms
#   ./scripts/stress-test.sh burst --burst-size 32768 --burst-gap 100
#
#   # Ramp from 1 KB/s to 1 MB/s over 30 seconds
#   ./scripts/stress-test.sh ramp --ramp-time 30
#
#   # Modbus RTU frames for decoder view testing
#   ./scripts/stress-test.sh modbus --delay 50000
#
#   # AT commands for decoder view testing
#   ./scripts/stress-test.sh at --delay 200000

set -euo pipefail

# ---------- defaults ----------
MODE="continuous"
TOTAL_SIZE=$((10 * 1024 * 1024))  # 10 MB
CHUNK_SIZE=4096
WRITE_DELAY=0          # microseconds
BURST_GAP=100          # milliseconds
BURST_SIZE=32768
RAMP_FROM=1000         # bytes/sec
RAMP_TO=1000000        # bytes/sec
RAMP_TIME=30           # seconds

# ---------- parse args ----------
parse_size() {
    local val="$1"
    case "${val: -1}" in
        K|k) echo $(( ${val%[Kk]} * 1024 )) ;;
        M|m) echo $(( ${val%[Mm]} * 1024 * 1024 )) ;;
        G|g) echo $(( ${val%[Gg]} * 1024 * 1024 * 1024 )) ;;
        *)   echo "$val" ;;
    esac
}

# First positional arg is the mode
if [[ ${1:-} != "" && ${1:-} != --* ]]; then
    MODE="$1"
    shift
fi

while [[ $# -gt 0 ]]; do
    case "$1" in
        --size)       TOTAL_SIZE=$(parse_size "$2"); shift 2 ;;
        --chunk)      CHUNK_SIZE="$2"; shift 2 ;;
        --delay)      WRITE_DELAY="$2"; shift 2 ;;
        --burst-gap)  BURST_GAP="$2"; shift 2 ;;
        --burst-size) BURST_SIZE=$(parse_size "$2"); shift 2 ;;
        --ramp-from)  RAMP_FROM="$2"; shift 2 ;;
        --ramp-to)    RAMP_TO="$2"; shift 2 ;;
        --ramp-time)  RAMP_TIME="$2"; shift 2 ;;
        --help)
            head -45 "$0" | tail -40
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

# ---------- create PTY pair ----------
# We use a small Python helper to create the PTY since bash can't do openpty
HELPER_PY=$(mktemp /tmp/stress_pty_XXXXXX.py)
trap 'rm -f "$HELPER_PY"' EXIT

cat > "$HELPER_PY" << 'PYEOF'
import pty, os, sys, signal, time, struct, random, math

def main():
    master, slave = pty.openpty()
    slave_path = os.ttyname(slave)
    os.close(slave)  # Bothwire will open it

    mode = sys.argv[1]
    total_size = int(sys.argv[2])
    chunk_size = int(sys.argv[3])
    write_delay = int(sys.argv[4])       # microseconds
    burst_gap = int(sys.argv[5])         # milliseconds
    burst_size = int(sys.argv[6])
    ramp_from = int(sys.argv[7])
    ramp_to = int(sys.argv[8])
    ramp_time = int(sys.argv[9])

    print(f"\n{'='*60}", flush=True)
    print(f"  BOTHWIRE STRESS TEST — VISUAL QA", flush=True)
    print(f"{'='*60}", flush=True)
    print(f"  Mode:        {mode}", flush=True)
    print(f"  PTY device:  {slave_path}", flush=True)
    print(f"  Total size:  {total_size / 1024 / 1024:.1f} MB", flush=True)
    print(f"  Chunk size:  {chunk_size} bytes", flush=True)
    if write_delay > 0:
        print(f"  Write delay: {write_delay} us", flush=True)
    print(f"{'='*60}", flush=True)
    print(f"\n  >>> Connect Bothwire to: {slave_path}\n", flush=True)
    print(f"  Press ENTER when ready to start streaming...", flush=True)

    input()

    sent = 0
    start_time = time.monotonic()

    def sigint_handler(sig, frame):
        elapsed = time.monotonic() - start_time
        if elapsed > 0:
            rate = sent / elapsed / 1024 / 1024
            print(f"\n\nInterrupted after {sent/1024:.0f} KB in {elapsed:.2f}s ({rate:.2f} MB/s)")
        sys.exit(0)
    signal.signal(signal.SIGINT, sigint_handler)

    def safe_write(data):
        """Write to master, handling EAGAIN/broken pipe gracefully."""
        try:
            os.write(master, data)
            return len(data)
        except OSError as e:
            if e.errno == 35:  # EAGAIN
                time.sleep(0.001)
                try:
                    os.write(master, data)
                    return len(data)
                except OSError:
                    return 0
            elif e.errno == 5:  # EIO — slave closed
                print("\n  PTY slave closed (Bothwire disconnected?)")
                return -1
            else:
                raise

    if mode == "continuous":
        # Blast repeating byte pattern
        pattern = bytes(range(256)) * (chunk_size // 256 + 1)
        chunk = pattern[:chunk_size]
        while sent < total_size:
            n = safe_write(chunk)
            if n < 0: break
            sent += n
            if write_delay > 0:
                time.sleep(write_delay / 1_000_000)

    elif mode == "burst":
        # Large bursts with gaps
        burst_data = bytes(range(256)) * (burst_size // 256 + 1)
        burst = burst_data[:burst_size]
        while sent < total_size:
            n = safe_write(burst)
            if n < 0: break
            sent += n
            time.sleep(burst_gap / 1000)
            # Print progress
            pct = sent * 100 / total_size
            print(f"\r  Progress: {pct:.0f}% ({sent/1024:.0f} KB)", end="", flush=True)

    elif mode == "ascii":
        # Readable ASCII text lines
        line_num = 0
        words = ["the", "quick", "brown", "fox", "jumps", "over", "a", "lazy", "dog",
                 "hello", "world", "serial", "port", "test", "data", "stream", "bytes",
                 "Bothwire", "stress", "visual", "QA", "terminal", "buffer", "check"]
        while sent < total_size:
            line_num += 1
            # Generate a readable line with timestamp
            ts = time.strftime("%H:%M:%S")
            word_count = random.randint(3, 8)
            text = " ".join(random.choices(words, k=word_count))
            line = f"[{ts}] #{line_num:06d} {text}\r\n"
            n = safe_write(line.encode())
            if n < 0: break
            sent += n
            if write_delay > 0:
                time.sleep(write_delay / 1_000_000)

    elif mode == "mixed":
        # Alternate ASCII text and binary data
        line_num = 0
        while sent < total_size:
            line_num += 1
            if line_num % 2 == 1:
                # ASCII line
                line = f"[MSG {line_num:06d}] This is a text message with some data\r\n"
                n = safe_write(line.encode())
            else:
                # Binary blob
                blob = bytes(random.randint(0, 255) for _ in range(random.randint(16, 128)))
                n = safe_write(blob)
            if n < 0: break
            sent += n
            if write_delay > 0:
                time.sleep(write_delay / 1_000_000)

    elif mode == "ramp":
        # Ramp up speed over time
        print(f"  Ramping from {ramp_from} B/s to {ramp_to} B/s over {ramp_time}s\n", flush=True)
        ramp_start = time.monotonic()
        small_chunk = bytes(range(256))
        while sent < total_size:
            elapsed = time.monotonic() - ramp_start
            if elapsed >= ramp_time:
                # After ramp, stay at max
                target_bps = ramp_to
            else:
                # Exponential ramp
                frac = elapsed / ramp_time
                target_bps = ramp_from * math.exp(frac * math.log(ramp_to / max(ramp_from, 1)))

            # Calculate how much to write in a 10ms window
            bytes_per_tick = max(1, int(target_bps * 0.01))
            data = (small_chunk * (bytes_per_tick // 256 + 1))[:bytes_per_tick]
            n = safe_write(data)
            if n < 0: break
            sent += n
            time.sleep(0.01)

            # Progress
            actual_rate = sent / max(elapsed, 0.001)
            print(f"\r  {elapsed:.1f}s | Target: {target_bps/1024:.0f} KB/s | "
                  f"Actual: {actual_rate/1024:.0f} KB/s | Sent: {sent/1024:.0f} KB",
                  end="", flush=True)

    elif mode == "modbus":
        # Modbus RTU-like frames for decoder testing
        unit_id = 1
        while sent < total_size:
            # Build a Modbus RTU request frame
            fc = random.choice([0x03, 0x04, 0x06, 0x10])  # common function codes
            if fc in (0x03, 0x04):
                # Read holding/input registers
                start_reg = random.randint(0, 100)
                num_regs = random.randint(1, 10)
                pdu = struct.pack(">BBhH", unit_id, fc, start_reg, num_regs)
            elif fc == 0x06:
                # Write single register
                reg = random.randint(0, 100)
                val = random.randint(0, 65535)
                pdu = struct.pack(">BBhH", unit_id, fc, reg, val)
            else:
                # Write multiple registers (FC 0x10)
                start_reg = random.randint(0, 50)
                num_regs = random.randint(1, 5)
                byte_count = num_regs * 2
                values = struct.pack(">" + "H" * num_regs,
                                     *[random.randint(0, 65535) for _ in range(num_regs)])
                pdu = struct.pack(">BBhHB", unit_id, fc, start_reg, num_regs, byte_count) + values

            # Append CRC16 (Modbus)
            crc = 0xFFFF
            for b in pdu:
                crc ^= b
                for _ in range(8):
                    if crc & 1:
                        crc = (crc >> 1) ^ 0xA001
                    else:
                        crc >>= 1
            frame = pdu + struct.pack("<H", crc)
            n = safe_write(frame)
            if n < 0: break
            sent += n
            if write_delay > 0:
                time.sleep(write_delay / 1_000_000)
            else:
                time.sleep(0.01)  # small gap between frames

    elif mode == "at":
        # AT command/response sequences for decoder testing
        commands = [
            ("AT\r", "OK\r\n"),
            ("AT+CSQ\r", "+CSQ: 21,1\r\nOK\r\n"),
            ("AT+CREG?\r", "+CREG: 0,1\r\nOK\r\n"),
            ("AT+CGATT?\r", "+CGATT: 1\r\nOK\r\n"),
            ("AT+COPS?\r", "+COPS: 0,0,\"T-Mobile\"\r\nOK\r\n"),
            ("AT+CPIN?\r", "+CPIN: READY\r\nOK\r\n"),
            ("AT+GSN\r", "866123456789012\r\nOK\r\n"),
            ("AT+CIMI\r", "310260123456789\r\nOK\r\n"),
            ("ATE0\r", "OK\r\n"),
            ("AT+CMGF=1\r", "OK\r\n"),
            ("AT+CNMI=2,1,0,0,0\r", "OK\r\n"),
            ("AT+CGDCONT?\r", "+CGDCONT: 1,\"IP\",\"internet\"\r\nOK\r\n"),
            ("ATI\r", "Manufacturer: Quectel\r\nModel: EC25\r\nRevision: EC25EFAR06A06M4G\r\nOK\r\n"),
        ]
        while sent < total_size:
            cmd_text, response = random.choice(commands)
            # Send command echo
            n = safe_write(cmd_text.encode())
            if n < 0: break
            sent += n
            time.sleep(0.05)
            # Send response
            n = safe_write(response.encode())
            if n < 0: break
            sent += n
            if write_delay > 0:
                time.sleep(write_delay / 1_000_000)
            else:
                time.sleep(0.1)

            # Occasionally inject a URC
            if random.random() < 0.2:
                urc = random.choice([
                    "\r\n+CMTI: \"SM\",3\r\n",
                    "\r\nRING\r\n",
                    "\r\n+CREG: 1\r\n",
                ])
                n = safe_write(urc.encode())
                if n < 0: break
                sent += n

    else:
        print(f"  Unknown mode: {mode}")
        print(f"  Available: continuous, burst, ascii, mixed, ramp, modbus, at")
        sys.exit(1)

    elapsed = time.monotonic() - start_time
    if elapsed > 0:
        rate = sent / elapsed / 1024 / 1024
    else:
        rate = 0

    print(f"\n\n{'='*60}", flush=True)
    print(f"  DONE", flush=True)
    print(f"  Sent:       {sent / 1024:.0f} KB ({sent} bytes)", flush=True)
    print(f"  Elapsed:    {elapsed:.2f} s", flush=True)
    print(f"  Throughput: {rate:.2f} MB/s", flush=True)
    print(f"{'='*60}\n", flush=True)

    os.close(master)

if __name__ == "__main__":
    main()
PYEOF

python3 "$HELPER_PY" "$MODE" "$TOTAL_SIZE" "$CHUNK_SIZE" "$WRITE_DELAY" \
    "$BURST_GAP" "$BURST_SIZE" "$RAMP_FROM" "$RAMP_TO" "$RAMP_TIME"
