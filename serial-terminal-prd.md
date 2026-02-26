# PRD: macOS Serial Terminal Emulator

**Status:** In Progress  
**Owner:** Personal / Commercial (App Store)  
**Target Platform:** macOS (Apple Silicon + Intel)  
**Last Updated:** February 2026 (rev 2 — added BLE, AT command mode, cellular modem scripting)

---

## Overview

A native macOS serial terminal emulator built primarily as personal tooling for embedded/hardware work, with a secondary goal of App Store distribution. Positioned against Serial ($39.99) with a differentiating emphasis on scripting, protocol awareness, and a modern developer-focused UX.

---

## Goals

- Replace ad-hoc use of screen/minicom/Serial for personal embedded and hardware work
- Provide a scripting/automation layer for device provisioning and testing workflows
- If polished enough, release on the Mac App Store at ≤$39.99
- Native SwiftUI app; no Electron, no frameworks that feel foreign on macOS

---

## Non-Goals

- Windows or Linux support
- Full SSH client (serial-over-SSH tunneling is in scope; full SSH management is not)
- IDE or code editor functionality
- Cloud sync or multi-user collaboration

---

## Feature Areas

### 1. Core Terminal — MVP

- [ ] Serial port enumeration and connection (USB-serial adapters, built-in ports)
- [ ] Configurable baud rate, data bits, stop bits, parity, flow control (RTS/CTS, XON/XOFF)
- [ ] ANSI/VT100/VT220 terminal emulation (must be correct — this is where many apps fall short)
- [ ] Send raw text, hex, or binary
- [ ] Local echo toggle
- [ ] CR/LF handling options (CR, LF, CR+LF)
- [ ] Break signal support
- [ ] Line ending conversion
- [ ] Keyboard shortcut for common control sequences (Ctrl+C, Ctrl+Z, etc.)

### 2. UI/UX — MVP

- [ ] Native SwiftUI — dark mode, light mode, system appearance
- [ ] Multiple simultaneous connections in tabs
- [ ] Split-pane view (two connections side-by-side)
- [ ] Resizable terminal with proper font rendering (monospace, ligature-optional)
- [ ] Adjustable font size, line spacing
- [ ] Scrollback buffer with configurable depth
- [ ] Find/search in scrollback buffer
- [ ] Connection profiles — save and recall port settings by name
- [ ] Quick-connect from menu bar or keyboard shortcut

### 3. Logging & Session Capture — MVP

- [ ] Auto-logging to file (plain text or timestamped)
- [ ] Timestamp injection (per-line or on receive gap)
- [ ] Log rotation / max file size
- [ ] Session export (plain text, HTML with ANSI color preserved)
- [ ] Pause/resume logging without disconnecting
- [ ] Annotate log with user notes inline

### 4. Scripting & Automation — Differentiator, V2

- [ ] Embedded scripting runtime (Lua preferred for small footprint; Python as stretch goal via system interpreter)
- [ ] `expect`-style pattern matching: wait for string/regex, then send response
- [ ] Script editor with syntax highlighting built into the app
- [ ] Run script against active connection or as standalone provisioning sequence
- [ ] Script library / project folder support
- [ ] Timeout and retry logic primitives
- [ ] Capture output to variable, assert on content
- [ ] Save/load script sets per device profile
- [ ] CLI invocation: run app headlessly with a script against a port (useful for CI/test rigs)

### 5. Protocol Decoders — Differentiator, V2/V3

- [ ] Modbus RTU decoder (display register reads/writes in structured table)
- [ ] Modbus ASCII decoder
- [ ] NMEA 0183 sentence parser (GPS/navigation)
- [ ] Hex dump view with ASCII sidebar (always available as fallback)
- [ ] Configurable framing: define start byte, length field, checksum — highlight frames in stream
- [ ] AT command mode: highlight commands and responses
- [ ] Custom protocol decoder plugin API (V3)

### 6. Macros & Quick-Send — V1

- [ ] Macro buttons: define label + payload (text or hex), trigger with click or hotkey
- [ ] Macro bar docked to terminal window
- [ ] Sequence macros: send multiple payloads with delays between them
- [ ] Variable substitution in macros (e.g. `{{timestamp}}`, `{{counter}}`)

### 7. AT Command Mode — V1

AT command mode is a first-class presentation layer on top of a normal serial connection, activated per-connection. Targets cellular modules (u-blox, SIM7xxx, Quectel), ESP8266 stock firmware, classic Hayes modems, HC-05/HC-06 Bluetooth modules, and any device that speaks Hayes-derived AT.

**Display & Parsing**
- [ ] Syntax highlighting: commands dimmed, responses colored, OK green, ERROR red, URCs (unsolicited result codes) in distinct color
- [ ] Structured response parsing — strip echo, identify result code, separate URC from command response
- [ ] Line-by-line display with send/receive direction indicators

**Command Reference Panel**
- [ ] Built-in reference for common command sets: Hayes baseline, 3GPP TS 27.007 (GSM/LTE), u-blox SARA/LARA, Quectel EC/BG series, SIM7xxx, ESP8266
- [ ] Searchable command lookup with description, parameters, and example response
- [ ] User-defined command set overlays (add proprietary commands for a specific module)
- [ ] Auto-detect module family on connect via `ATI` / `AT+CGMM` response and load matching reference

**AT Macro Library**
- [ ] Named macros for common command sequences (e.g. "Check registration", "Get signal quality", "Send SMS", "Open TCP socket")
- [ ] Macro parameters: define placeholders in command sequences (e.g. APN name, phone number, IP address) — prompted at run time or pre-filled per profile
- [ ] Macro groups organized by category (network, SMS, data, power, GPS)
- [ ] Share/export macro sets as JSON for team use
- [ ] Built-in starter library for common cellular workflows:
  - Network registration check (`AT+CREG`, `AT+CEREG`, `AT+CGREG`)
  - Signal quality (`AT+CSQ`, `AT+CESQ`)
  - SIM status and IMSI (`AT+CIMI`, `AT+CCID`)
  - Operator selection (`AT+COPS`)
  - PDP context setup and data bearer bring-up
  - TCP/UDP socket open, send, receive (IP stack commands vary by module)
  - SMS send and receive
  - GPS/GNSS NMEA output enable (for modules with integrated GNSS)
  - Power saving mode (PSM/eDRX configuration)
  - Firmware version query

**Structured Output for Key Commands**
- [ ] `AT+CSQ` → display as dBm alongside raw value
- [ ] `AT+CREG`/`AT+CEREG` → display registration state as human-readable string
- [ ] `AT+COPS` → format operator list as table
- [ ] `AT+CGDCONT` → show PDP context table
- [ ] `AT+CPBR` / phonebook commands → display as table

---

### 8. Cellular Modem Test Scripting — Differentiator, V2

Builds on the Lua scripting runtime (Feature 4) with a high-level AT-aware API, purpose-built for cellular modem validation and integration testing. This is the feature that makes the app genuinely useful as a modem bring-up and certification support tool.

**AT Scripting API (Lua)**
```lua
-- Example: bring up a data bearer and verify connectivity
modem.send("AT+CFUN=1")
modem.wait_for("OK", timeout=5)

modem.send('AT+CGDCONT=1,"IP","hologram"')
modem.expect("OK")

local reg = modem.query("AT+CEREG?")
assert(reg.stat == 1 or reg.stat == 5, "Not registered: " .. reg.stat)

modem.send("ATD*99***1#")
modem.wait_for("CONNECT")
log("Bearer up, RSSI: " .. modem.rssi_dbm())
```

- [ ] `modem.send(cmd)` — send AT command, handle echo stripping
- [ ] `modem.expect(pattern, timeout)` — wait for response matching string or regex, error on timeout
- [ ] `modem.query(cmd)` — send and return parsed response as structured table
- [ ] `modem.wait_for_urc(pattern, timeout)` — block until unsolicited result code arrives
- [ ] `modem.rssi_dbm()` — convenience wrapper for AT+CSQ with dBm conversion
- [ ] `modem.is_registered()` — poll CREG/CEREG and return boolean
- [ ] `modem.wait_registered(timeout)` — poll until registered or timeout
- [ ] `log(msg)` / `log.warn(msg)` / `log.error(msg)` — write annotated entries to session log
- [ ] `assert(condition, message)` — fail script with clear error message
- [ ] `sleep(seconds)` — delay with non-blocking UI

**Test Runner**
- [ ] Run a script and display pass/fail per assert with timing
- [ ] Test report export (plain text or simple HTML) suitable for attaching to bug reports
- [ ] Re-run on reconnect (useful for power-cycle testing loops)
- [ ] Watchdog: detect modem unresponsive (no response to `AT` within N seconds) and flag

**Built-in Script Templates**
- [ ] Basic comms check (AT echo, firmware version, IMEI)
- [ ] Network registration and signal survey (poll RSSI over time, log to CSV)
- [ ] PDP bearer bring-up sequence with configurable APN
- [ ] SMS round-trip test (send to self or test number, verify receive)
- [ ] TCP socket open → send → receive echo test
- [ ] PSM/eDRX configuration and power state verification
- [ ] Firmware update flow (module-specific, at least u-blox and Quectel)

---

### 9. BLE Connection Interface — V2

Scoped to practical embedded use cases rather than a full BLE explorer. The primary target is devices exposing the Nordic UART Service (NUS), which is the de facto standard for serial-over-BLE in embedded development.

**Core BLE Terminal**
- [ ] CoreBluetooth-based device scanner with RSSI display and advertisement data
- [ ] Filter scan results by service UUID, name prefix, or RSSI threshold
- [ ] Connect to device and auto-detect Nordic UART Service (NUS: `6E400001-...`)
- [ ] If NUS detected: map TX characteristic to receive, RX characteristic to send — present as normal terminal session
- [ ] Generic mode: manually select any writable characteristic as TX and any notifying characteristic as RX
- [ ] Connection appears as a tab alongside serial connections — same UI, same logging, same macro system

**BLE-Specific Features**
- [ ] Service/characteristic browser (for exploration and non-NUS devices)
- [ ] Read, write, and subscribe to individual characteristics
- [ ] Display characteristic values as hex, UTF-8, or decimal
- [ ] Log advertisement packets during scan
- [ ] RSSI graph over time for connected device
- [ ] Reconnect on disconnect with configurable retry

**AT Mode over BLE**
- [ ] AT command mode works over BLE NUS connections — useful for cellular modules with BLE provisioning interfaces (e.g. nRF9160 DK, modules with AT-over-BLE bridges)

---

### 10. Serial-over-Network — V2

- [ ] RFC 2217 (telnet serial port extension) client
- [ ] Raw TCP socket connection to network-attached serial servers
- [ ] SSH tunnel: connect to remote host, then open serial port on remote (requires bundled ssh)

### 11. App Store / Distribution Polish — Pre-release

- [ ] Proper entitlements for USB/serial device access (sandboxing considerations)
- [ ] Crash reporting (privacy-respecting, opt-in)
- [ ] Auto-update mechanism (if distributed outside App Store)
- [ ] Onboarding flow for first launch
- [ ] Help documentation / man page equivalent in-app

---

## Milestones

| Milestone | Contents | Goal |
|-----------|----------|------|
| **M1 — Usable for Personal Work** | Core Terminal + basic UI + Logging | Replace Serial/minicom for daily use |
| **M2 — Nice to Use** | Full UI polish, macros, connection profiles, find in scrollback, AT command mode + macro library | Feels like a real Mac app; useful for modem bring-up |
| **M3 — Differentiator** | Lua scripting runtime, expect-style automation, cellular modem test scripting API + built-in templates | Something no other Mac serial tool can do |
| **M4 — Extended Interfaces** | BLE terminal (NUS + generic), Protocol decoders (Modbus, NMEA), serial-over-network | Complete embedded hardware coverage |
| **M5 — App Store Ready** | Onboarding, sandbox compliance investigation, crash reporting, help docs | Commercially viable |

---

## Technical Notes

- **Language:** Swift / SwiftUI
- **Serial I/O:** `ORSSerialPort` library (battle-tested macOS serial library) or direct `IOKit` / POSIX termios
- **Terminal emulation:** Consider `SwiftTerm` (open source Swift VT100/VT220 emulator) rather than rolling from scratch
- **Scripting:** LuaSwift or embed Lua 5.4 via C interop; keep Python optional via system `/usr/bin/python3`
- **BLE:** CoreBluetooth — well-supported on macOS, no third-party library needed; NUS UUIDs are public spec
- **AT parsing:** Implement a small AT response state machine — handle echo, result codes, and URCs as distinct token types; this is the foundation for both display highlighting and the Lua `modem.*` API
- **Sandboxing:** App Store sandbox may complicate serial port access — research entitlements early (`com.apple.security.device.serial` does not exist as a standard entitlement; may need to ship outside sandbox or request special entitlement); BLE access under sandbox is straightforward via `com.apple.security.device.bluetooth`
- **Distribution fallback:** If sandbox prevents serial access, distribute via direct download + notarization instead of App Store

---

## Open Questions

- [ ] Can a sandboxed Mac App Store app reliably access USB serial adapters? (Needs investigation — this may force direct distribution)
- [ ] Lua vs Python for scripting: Lua is easier to embed but Python is more familiar to the target audience
- [ ] Pricing strategy: $19.99 (undercut Serial) vs $29.99 (closer parity with more perceived value)?
- [ ] License model: one-time purchase vs. free with paid "Pro" IAP for scripting/protocol features?

---

## Competitive Reference

| Feature | This App | Serial ($39.99) | TeraTerm (free, Win) |
|---------|----------|-----------------|----------------------|
| Native macOS UI | ✅ | ✅ | ❌ |
| Lua scripting | ✅ (planned) | ❌ | ❌ |
| Expect-style automation | ✅ (planned) | ❌ | ✅ (macro only) |
| AT command mode + highlighting | ✅ (planned) | ❌ | ❌ |
| AT macro library | ✅ (planned) | ❌ | ❌ |
| Cellular modem test scripting | ✅ (planned) | ❌ | ❌ |
| BLE terminal (NUS) | ✅ (planned) | ❌ | ❌ |
| Protocol decoders | ✅ (planned) | ❌ | ❌ |
| Modbus decoder | ✅ (planned) | ❌ | ❌ |
| Multiple connections | ✅ | ✅ | ✅ |
| Apple Silicon native | ✅ | ✅ | ❌ |
| Hex dump view | ✅ | ✅ | ✅ |
| Serial over TCP | ✅ (planned) | ✅ | ✅ |
