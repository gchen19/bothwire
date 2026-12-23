# Router / Sniffer Feature — Design Document

## 1. Concept

Bothwire connects to **two** interfaces (serial, SSH, or shell) and transparently forwards data between them:

```
Device A  ←──TX/RX──→  Bothwire Router  ←──TX/RX──→  Device B
                            │
                    ┌───────┴───────┐
                    │  Traffic Log  │
                    │  Hex Display  │
                    │  Timestamps   │
                    │  Statistics   │
                    └───────────────┘
```

The router acts as a man-in-the-middle observer. Every byte that arrives from **A** is forwarded to **B**, and vice versa. The user sees all traffic in real time — essentially a protocol sniffer with full visibility into both directions.

---

## 2. Error Conditions & Failure Modes

### 2.1 Baud Rate Mismatch

**Condition:** Port A runs at 115200 baud, Port B at 9600 baud. Data arrives from A ~12× faster than B can consume it.

**What goes wrong:**
- The kernel's serial output buffer (typically 4096 bytes on macOS) fills up on the slow side.
- POSIX `write()` blocks or returns a short write count.
- If the fast side keeps producing data, the router's forwarding goroutine stalls waiting for the slow `write()` to complete, which back-pressures the read loop.
- On the fast side, the hardware UART FIFO may overflow if the read thread can't keep up (though macOS kernel buffers mitigate this for moderate rate differences).
- **Result:** Data loss, garbled output, or frozen forwarding.

**Graceful handling:**
- **At connection time:** Display a prominent warning when the two baud rates differ. Calculate the effective throughput ratio and warn if it exceeds 2:1 (e.g., "Port A is 12× faster than Port B — data loss is likely without flow control").
- **During routing:** Track a `pendingBytes` high-water mark per direction. If the outbound backlog exceeds a configurable threshold (e.g., 8 KB), pause reading from the fast side and show a yellow "THROTTLED" indicator. Resume when the backlog drains below a low-water mark (e.g., 2 KB).
- **Hard limit:** If the backlog exceeds 64 KB, stop forwarding in that direction entirely. Show a red "OVERFLOW — forwarding paused" alert with a manual "Resume" button. Log the event with timestamp.
- **User option:** Offer a "Match baud rates" button that reconfigures both ports to the slower rate (with confirmation).

### 2.2 No Hardware Flow Control (CTS/RTS)

**Condition:** Neither port has hardware flow control enabled. The remote device sends data faster than the router can relay it to the other side.

**What goes wrong:**
- Identical to baud rate mismatch at the byte level — the kernel buffer fills, writes block.
- Unlike baud rate mismatch, this can happen even at identical baud rates if one device sends bursts while the other's UART is busy.
- The device has no way to know Bothwire is overwhelmed — it has no CTS signal to check.

**Graceful handling:**
- **At connection time:** If neither port has CTS flow control enabled, show an informational note: "Hardware flow control is disabled on both ports. Burst traffic may cause data loss."
- **Recommend enabling flow control** if the device supports it. Provide a one-click "Enable CTS/RTS on both" action.
- **Software flow control (XON/XOFF):** If XON/XOFF is enabled, respect it in the forwarding path. When the router receives XOFF (0x13) from the slow side, pause forwarding to that side. Resume on XON (0x11). Display the XON/XOFF state in the status bar.
- **Fallback:** Use the same backlog throttling mechanism as §2.1.

### 2.3 One Side Disconnects

**Condition:** Device A is unplugged (USB serial removed), SSH session drops, or shell process exits — while Device B is still connected.

**What goes wrong:**
- `read()` on the disconnected side returns 0 or ENXIO.
- Any pending writes to the disconnected side fail with EIO or ENXIO.
- Data from the surviving side has nowhere to go.

**Graceful handling:**
- **Immediately:** Stop forwarding in both directions. Show a banner: "Connection A lost — routing paused."
- **Do NOT close the surviving connection.** The user may want to continue interacting with Device B directly, or wait for Device A to come back.
- **Buffer or discard:** Offer a choice:
  - **Discard mode (default):** Data from the surviving side is displayed in the traffic log but not queued for forwarding. When the lost side reconnects, forwarding resumes from that point (no replay of missed data).
  - **Buffer mode (opt-in):** Data from the surviving side is queued (up to a configurable limit, default 64 KB). When the lost side reconnects, buffered data is flushed. If the buffer fills, switch to discard mode and warn the user.
- **Auto-reconnect:** If the lost side is a serial port and auto-reconnect is enabled, attempt reconnection with exponential backoff (reuse existing logic from `SessionContainerView`). On reconnect, resume routing automatically.
- **User action:** Provide "Reconnect A" and "Stop Routing" buttons in the banner.

### 2.4 Both Sides Disconnect Simultaneously

**Condition:** Power loss, cable yanked, etc.

**Graceful handling:**
- Show "Both connections lost — routing stopped."
- Preserve the traffic log so the user can review what happened before the disconnect.
- Offer "Reconnect Both" or "Close Router Session."

### 2.5 Data Corruption / Framing Errors

**Condition:** Mismatched data bits (e.g., A sends 8-bit, B expects 7-bit), wrong parity, noise on the line.

**What goes wrong:**
- Bytes arrive but are garbled. The router faithfully forwards garbage.
- The user sees unexpected characters in the traffic log.

**Graceful handling:**
- **The router does not interpret or validate data** — it forwards raw bytes. This is by design: the router should be transparent.
- **Detection aid:** Display a "framing error" counter if the serial driver reports errors (macOS doesn't expose this cleanly via termios, but parity errors can be detected with `INPCK` and `PARMRK` in termios flags). If parity errors are detected, show a yellow warning: "Parity errors detected on Port A (count: N)."
- **Configuration mismatch warning:** At connection time, compare data bits, parity, and stop bits between the two ports. If they differ, show a warning: "Port A uses 8N1, Port B uses 7E1 — data corruption is likely."

### 2.6 Forwarding Loop (Self-Routing)

**Condition:** User accidentally routes a port to itself, or creates A→B and B→A routing that, combined with local echo, creates an infinite feedback loop.

**What goes wrong:**
- Exponential data amplification. Each echoed byte generates another byte, which generates another, etc.
- CPU spins at 100%. Buffers fill instantly. System becomes unresponsive.

**Graceful handling:**
- **Prevention:** Disallow routing a session to itself. Grey out the current session in the "select partner" dialog.
- **Loop detection:** Monitor the forwarding rate. If throughput exceeds a threshold (e.g., 1 MB/s sustained for >2 seconds) *and* is accelerating, assume a loop. Immediately pause forwarding and show a red alert: "Possible feedback loop detected — routing paused."
- **Local echo interaction:** Warn the user if local echo is enabled on either side: "Local echo is enabled on Port A. This may cause feedback when routing is active."
- **Kill switch:** Global keyboard shortcut (e.g., Cmd+Shift+K) to immediately stop all routing. This must work even if the UI is sluggish from high data rates.

### 2.7 High Data Rate / Performance

**Condition:** Both sides communicate at high speed (e.g., 921600 baud or fast SSH).

**What goes wrong:**
- The traffic log grows unboundedly, consuming memory.
- SwiftUI view updates for the traffic log cause UI lag.
- Hex rendering is expensive for large volumes.

**Graceful handling:**
- **Traffic log ring buffer:** Cap the in-memory log at a configurable size (default: 100,000 entries / ~10 MB). Oldest entries are evicted. Show a counter: "42,381 entries shown (1,203 evicted)."
- **Throttle UI updates:** Batch traffic log updates at 30 fps maximum. Accumulate entries and flush to the view on a timer, not per-byte.
- **Pause capture:** "Pause" button freezes the display without stopping forwarding. The status bar still updates byte counters in real time.
- **File logging:** Always offer to log traffic to a file (which has no memory constraint). The file log should include timestamps and direction markers.

### 2.8 Mixed Connection Types

**Condition:** Routing between a serial port and an SSH session (different transport layers, different semantics).

**What goes wrong:**
- SSH is stream-oriented (TCP), serial is byte-oriented (UART). In practice both present as byte streams, so this works.
- However, SSH window resizes, out-of-band signals (break), and channel semantics have no serial equivalent.
- SSH sessions may have shell prompts, escape sequences, and interactive programs that behave unexpectedly when receiving raw serial data.

**Graceful handling:**
- **Transparent forwarding:** Forward raw bytes regardless of transport. Do not interpret or filter escape sequences — the user is sniffing, not translating.
- **Break signal:** Do not forward break signals across transports (serial break has no SSH equivalent). Log it in the traffic log: "[BREAK on Port A — not forwarded]".
- **Window resize:** Do not forward terminal resize events. They are local to each terminal emulator.
- **Warning at setup:** "You are routing between different connection types (Serial ↔ SSH). Protocol-level signals (break, resize) will not be forwarded."

### 2.9 Encoding / Line Ending Conflicts

**Condition:** Port A uses CR line endings, Port B uses LF. Or one side sends UTF-8 while the other expects ASCII.

**Graceful handling:**
- **Default: No translation.** The router forwards raw bytes without line-ending or encoding conversion. This is the correct default for a sniffer.
- **Optional translation mode:** Offer a per-direction line-ending conversion option (CR→LF, LF→CR, CR→CRLF, etc.) for cases where the user knows the two devices expect different endings. Show this as an advanced option, not enabled by default.
- **Display:** The traffic log always shows raw bytes. Line ending bytes are visible in hex view (0x0D, 0x0A).

### 2.10 XMODEM / File Transfer Conflicts

**Condition:** User starts an XMODEM transfer on one side while routing is active.

**What goes wrong:**
- XMODEM uses `dataInterceptor` to hijack the data callback. This would break the routing path.
- XMODEM protocol bytes (SOH, ACK, NAK) would be forwarded to the other side as garbage.

**Graceful handling:**
- **Prevent concurrent use:** Disable XMODEM / file transfer buttons while routing is active. Show tooltip: "File transfer is not available during routing."
- **Or pause routing:** If the user really needs to transfer a file, offer to pause routing on that side, run the transfer, then resume routing.

### 2.11 Macro Injection During Routing

**Condition:** User runs a macro that sends data to one side while routing is active.

**Graceful handling:**
- **Allow it.** Macro-injected data is sent to the target side just like user keystrokes. The other side sees it as part of the traffic.
- **Log distinctly:** In the traffic log, mark macro-injected data with a different color or tag: "[MACRO]" prefix.
- **Warn on ambiguity:** If a macro targets a routed session, show a brief tooltip: "Macro data will be forwarded to the partner connection."

---

## 3. User Interface Design

### 3.1 Creating a Router Session

**Entry point:** "New Connection" sheet gains a fourth tab: **Router**.

```
┌─────────────────────────────────────────────────────┐
│  Serial    SSH    Shell   [Router]                   │
├─────────────────────────────────────────────────────┤
│                                                     │
│  Connection A                Connection B            │
│  ┌──────────────┐           ┌──────────────┐        │
│  │ Type: Serial▾│           │ Type: Serial▾│        │
│  │ Port: cu.usb…│           │ Port: cu.usb…│        │
│  │ Baud: 115200 │           │ Baud: 115200 │        │
│  │ 8N1, No FC   │           │ 8N1, No FC   │        │
│  └──────────────┘           └──────────────┘        │
│                                                     │
│  ⚠ Baud rate mismatch: A=115200, B=9600            │
│    Data loss is likely without flow control.         │
│                                                     │
│  ☐ Start routing immediately on connect             │
│  ☐ Log traffic to file: [Choose…]                   │
│                                                     │
│           [Cancel]              [Connect Both]       │
└─────────────────────────────────────────────────────┘
```

**Alternatively — route existing sessions:**
- Right-click a session in the sidebar → "Route to…" → pick another open session.
- This reuses already-connected sessions without creating new ones.

### 3.2 Router Session View — Main Layout

When a router session is selected in the sidebar, the detail pane shows a **three-panel layout**:

```
┌──────────────────────────────────────────────────────────────┐
│  ◀▶ Router: cu.usbserial-A ↔ cu.usbserial-B     [Toolbar]  │
├────────────────────┬─────────────────────────────────────────┤
│                    │                                         │
│   Terminal A       │        Traffic Log                      │
│   (VT100 view     │                                         │
│    of Port A's     │  12:34:56.123  A→B  48 65 6C 6C 6F    │
│    perspective)    │                     H  e  l  l  o      │
│                    │  12:34:56.189  B→A  4F 4B 0D 0A        │
│                    │                     O  K  CR LF         │
│                    │  12:34:56.312  A→B  41 54 0D            │
│                    │                     A  T  CR            │
│                    │  12:34:56.501  B→A  41 54 0D 0A         │
│                    │                     A  T  CR LF         │
│                    │  12:34:56.502  B→A  4F 4B 0D 0A        │
│                    │                     O  K  CR LF         │
│                    │                                         │
│────────────────────│                                         │
│                    │                                         │
│   Terminal B       │                                         │
│   (VT100 view     │                                         │
│    of Port B's     │                                         │
│    perspective)    │                                         │
│                    │                                         │
├────────────────────┴─────────────────────────────────────────┤
│ A: ● Connected  TX: 1,234  RX: 5,678  │  B: ● Connected    │
│    115200 8N1 CTS                      │     115200 8N1 CTS │
│ Routing: ● Active   Total: 6,912 B    │  Dropped: 0 B      │
└──────────────────────────────────────────────────────────────┘
```

**Layout options (user-selectable):**
1. **Side-by-side terminals + traffic log** (shown above) — good for wide screens
2. **Stacked terminals + traffic log** — terminals top/bottom, traffic log on right
3. **Traffic log only** — hide terminals, maximize traffic view (pure sniffer mode)
4. **Single terminal + traffic log** — show only A or B's terminal, with traffic log

### 3.3 Toolbar

```
[▶ Route] [⏸ Pause] [⏹ Stop]  |  [🔍 Filter]  [📋 Copy]  [💾 Export]  |  [⚙ Settings]
```

| Button | Action |
|--------|--------|
| **Route / Resume** | Start or resume data forwarding between A and B |
| **Pause** | Stop forwarding but keep both connections alive. Traffic log freezes. |
| **Stop** | Stop forwarding permanently. Connections remain open for direct use. |
| **Filter** | Show/hide traffic by direction (A→B, B→A, or both), byte pattern, or time range |
| **Copy** | Copy selected traffic log entries to clipboard (hex + ASCII) |
| **Export** | Save full traffic log to file (CSV, hex dump, or raw binary) |
| **Settings** | Open router settings (buffer limits, throttle thresholds, line ending translation) |

### 3.4 Traffic Log — The Core Sniffer View

The traffic log is the centerpiece. Each entry shows:

```
┌─ Timestamp ──┬─ Dir ─┬─ Hex ────────────────────────────────┬─ ASCII ──────┐
│ 12:34:56.123 │ A→B   │ 48 65 6C 6C 6F 20 57 6F 72 6C 64 0D │ Hello World. │
│ 12:34:56.189 │ B→A   │ 4F 4B 0D 0A                          │ OK..         │
│ 12:34:56.312 │ A→B   │ 41 54 2B 43 53 51 3D 31 0D           │ AT+CSQ=1.    │
│ 12:34:56.501 │ B→A   │ 2B 43 53 51 3A 20 32 30 2C 30 0D 0A │ +CSQ: 20,0.. │
│ 12:34:56.502 │ B→A   │ 0D 0A 4F 4B 0D 0A                    │ ..OK..       │
└──────────────┴───────┴───────────────────────────────────────┴──────────────┘
```

**Features:**

| Feature | Description |
|---------|-------------|
| **Direction coloring** | A→B in blue, B→A in green. Instantly distinguishes who said what. |
| **Timestamp precision** | Millisecond-resolution timestamps. Relative time mode option ("+0.000s", "+0.066s"). |
| **Hex + ASCII side-by-side** | Like the existing HexView but with direction and timestamps. |
| **Byte-level coloring** | Printable ASCII in normal color, control chars (CR, LF, ESC) highlighted in red, high bytes in yellow. |
| **Collapsible groups** | When one side sends a multi-line response, group consecutive same-direction entries into a collapsible block. |
| **Search / Filter** | Search by hex pattern (`FF 01 *`) or ASCII string. Filter by direction. |
| **Bookmarks** | Click a row to bookmark it. Bookmarked rows are highlighted and can be jumped to. |
| **Time delta** | Show the delta between consecutive entries. Useful for measuring response times ("Device B responded in 66ms"). |
| **Pause / Live** | Pause freezes the view; forwarding continues in the background. Un-pause scrolls to the latest entry. |

### 3.5 Traffic Log Display Modes

The user can switch between views:

**1. Hex View (default)**
```
12:34:56.123  A→B  48 65 6C 6C 6F 20 57 6F 72 6C 64 0D  Hello World.
```

**2. ASCII View**
```
12:34:56.123  A→B  Hello World\r
12:34:56.189  B→A  OK\r\n
```
Non-printable bytes shown as `\xHH` escape sequences.

**3. Raw Hex View (no ASCII)**
```
12:34:56.123  A→B  48 65 6C 6C 6F 20 57 6F 72 6C 64 0D
```

**4. Protocol Decode View (future)**
```
12:34:56.123  A→B  [AT Command] AT+CSQ=1
12:34:56.501  B→A  [AT Response] +CSQ: 20,0
12:34:56.502  B→A  [AT Result]  OK
```
This would require pluggable protocol decoders (AT commands, Modbus, etc.) — listed here as a future possibility.

### 3.6 Status Bar

The status bar at the bottom shows real-time statistics:

```
┌──────────────────────────────────────────────────────────────────────┐
│ A: ● Connected  115200 8N1  CTS:● DSR:● DCD:○  TX:1,234  RX:5,678 │
│ B: ● Connected  115200 8N1  CTS:● DSR:● DCD:○  TX:5,678  RX:1,234 │
│ Route: ● Active  A→B: 1,234 B  B→A: 5,678 B  Dropped: 0 B         │
│ Backlog: A→B: 0 B  B→A: 0 B  Log: 42,381 entries                  │
└──────────────────────────────────────────────────────────────────────┘
```

| Field | Meaning |
|-------|---------|
| **Connection status** | Green dot = connected, red = disconnected, yellow = reconnecting |
| **Port config** | Baud rate, data/stop/parity, flow control |
| **Modem signals** | CTS, DSR, DCD, RI — filled dot = asserted, hollow = de-asserted |
| **TX / RX counters** | Bytes sent/received per port (independent of routing) |
| **Route status** | Active / Paused / Stopped / Error |
| **Directional counters** | Bytes forwarded A→B and B→A |
| **Dropped** | Bytes that were discarded due to buffer overflow or throttling |
| **Backlog** | Current bytes queued for forwarding (should be near 0 normally) |
| **Log entries** | Number of entries in the traffic log |

### 3.7 User Interaction with Terminals

While routing is active, the user can still type into either terminal:

- **Typing into Terminal A:** Keystrokes are sent to Device A (as usual). If Device A echoes them, the echo is forwarded to Device B. The traffic log shows both the user's input and the echo.
- **Typing into Terminal B:** Same, in reverse.
- **Injecting data:** A special "Inject" text field lets the user type a hex string and send it to either side, bypassing the terminal emulator. Useful for sending binary test patterns.

The traffic log distinguishes:
- **Device traffic:** Normal data flowing between devices (blue/green).
- **User-injected traffic:** Data typed by the user into a terminal (marked with a keyboard icon or "[USER]" tag in a distinct color, e.g., orange).
- **Macro traffic:** Data sent by a macro ("[MACRO]" tag in purple).

### 3.8 Sidebar Representation

Router sessions appear in the sidebar with a distinctive icon:

```
📡 Sessions
├── 🔌 cu.usbserial-A     ← regular serial session
├── 🔌 cu.usbserial-B     ← regular serial session
├── 🖥  Local Shell         ← shell session
└── 🔀 Router: A ↔ B      ← router session (link icon)
```

- The router session is a distinct entry — it doesn't replace the individual sessions.
- If the user selects the router session, they see the router view.
- If they select one of the individual sessions (A or B), they see the normal terminal view for that session, unaffected by routing.

### 3.9 Settings / Preferences

A "Router" tab in Preferences, or a gear menu in the router toolbar:

| Setting | Default | Description |
|---------|---------|-------------|
| Max backlog per direction | 64 KB | Pause forwarding if backlog exceeds this |
| Backlog resume threshold | 2 KB | Resume forwarding when backlog drops below this |
| Traffic log max entries | 100,000 | Ring buffer size for in-memory log |
| UI update rate | 30 fps | Maximum refresh rate for traffic log |
| Timestamp format | Absolute (HH:MM:SS.mmm) | Or relative (+0.000s) |
| Auto-start routing | Off | Start forwarding immediately on connect |
| Line ending translation | None | Per-direction CR↔LF↔CRLF conversion |
| Buffer on disconnect | Off (discard) | Queue data for disconnected side |
| Buffer limit | 64 KB | Max queued data before switching to discard |
| Loop detection threshold | 1 MB/s for 2s | Trigger for feedback loop detection |

---

## 4. Observable Metrics & Diagnostics

### 4.1 Real-Time Metrics (always visible)

- **Throughput:** Bytes/second per direction, displayed as a sparkline or numeric value.
- **Latency:** Time between the last byte of a message from A and the first byte of B's response (heuristic: gap > 10ms = new message). Displayed as "Avg response time: 45ms".
- **Error counters:** Parity errors, framing errors (if detectable), dropped bytes, buffer overflows.
- **Connection uptime:** Per-port uptime since last connect.

### 4.2 Traffic Analysis (on demand)

- **Byte frequency histogram:** Show which byte values appear most often (useful for detecting encoding issues or stuck bits).
- **Message length distribution:** If messages are delimited (CR/LF), show average/min/max message length.
- **Traffic timeline:** Scrollable timeline showing burst patterns — dense bars for high traffic, gaps for idle periods. Click a region to jump to that point in the traffic log.

### 4.3 Export Formats

| Format | Content |
|--------|---------|
| **Hex dump (.txt)** | Human-readable hex + ASCII with timestamps and direction, matching the traffic log view |
| **CSV (.csv)** | `timestamp, direction, hex_bytes, ascii` — importable into spreadsheets |
| **Raw binary A→B (.bin)** | Only the bytes forwarded from A to B, in order, no metadata |
| **Raw binary B→A (.bin)** | Only the bytes forwarded from B to A |
| **PCAP-like (.bothwire)** | Custom format preserving full metadata (timestamps, direction, byte counts, connection state changes, errors). Reloadable by Bothwire for offline analysis. |

---

## 5. Edge Cases & UX Decisions

### 5.1 What happens to the individual terminal views?

When routing is active, the individual terminals (Terminal A, Terminal B) in the router view show what each device "sees" — i.e., the VT100-emulated output of the data flowing through. This is useful when the devices speak a text-based protocol (AT commands, CLI prompts, etc.).

For binary protocols, the terminals will show garbage. The user should switch to "Traffic Log Only" layout mode in that case.

### 5.2 Can the user interact with a routed session directly?

Yes. Selecting the individual session in the sidebar (not the router session) gives full terminal access. Anything the user types goes to the device AND is forwarded to the other side (because the device will echo it or process it).

### 5.3 Can routing be one-directional?

Yes — an advanced option. The user can enable/disable each direction independently:
- A→B only: A's output goes to B, but B's output is not forwarded to A.
- B→A only: Reverse.
- Both (default): Full duplex forwarding.

### 5.4 What if the user closes one of the underlying sessions?

Routing stops. The router session shows "Connection A closed — routing stopped." The user can reconnect or close the router session.

### 5.5 Can more than two sessions be routed?

Not in the initial implementation. Future enhancement: "hub" mode where one "controller" session is routed to N "device" sessions (1:N fanout). This is significantly more complex and should be a separate feature.

### 5.6 Can the router inject delays?

Future enhancement: per-byte or per-message delay injection for simulating slow links. Useful for testing timeout handling in devices.

---

## 6. Summary of Warnings and Alerts

| Trigger | Severity | Message |
|---------|----------|---------|
| Baud rate mismatch | ⚠ Warning | "Port A (115200) is 12× faster than Port B (9600). Data loss likely without flow control." |
| No flow control on either side | ℹ Info | "Hardware flow control is disabled. Burst traffic may cause data loss." |
| Config mismatch (data bits, parity) | ⚠ Warning | "Port A uses 8N1, Port B uses 7E1. Data corruption likely." |
| Local echo enabled | ℹ Info | "Local echo on Port A may cause feedback during routing." |
| Backlog threshold reached | ⚠ Warning | "Output backlog on Port B: 32 KB. Throttling input from Port A." |
| Backlog hard limit reached | 🔴 Error | "Buffer overflow on Port B. Forwarding paused. N bytes dropped." |
| One side disconnected | 🔴 Error | "Connection A lost. Routing paused." |
| Both sides disconnected | 🔴 Error | "Both connections lost. Routing stopped." |
| Feedback loop detected | 🔴 Error | "Feedback loop detected. Routing paused. Check local echo settings." |
| Mixed connection types | ℹ Info | "Routing between Serial ↔ SSH. Protocol signals will not be forwarded." |
| XMODEM attempted during routing | ⛔ Blocked | "File transfer unavailable during routing. Pause routing first." |
| Parity errors detected | ⚠ Warning | "Parity errors on Port A: 12 in last 10s." |
