# Router GUI — Swift Implementation Reference

> **Purpose:** Reference for porting the Swift router UI to the Tauri (React + TypeScript) GUI.
> Derived from Swift source code and screenshots in `screenshots/`.
>
> **Last updated:** 2026-04-13

---

## 1. Overall App Layout (from screenshots)

The main window uses a `NavigationSplitView` with a dark theme throughout.

### Standard Serial Session View (`screenshots/Macterm_swift.png`, `session_pane.png`)

```
┌─ Sidebar ──────┬─ Terminal ──────────┬─ Hex View ──┬─ Decoder View ─┐
│ Sessions       │                     │             │ [Decoder] [All] │
│                │  (terminal output)  │ (hex bytes) │ (decoded msgs)  │
│  ≈ example     │                     │  RX: cyan   │                 │
│  ↕ cu.Blueto...│                     │  TX: orange │                 │
│                │                     │  0 bytes    │  0 messages     │
│                │                     │  total      │                 │
├────────────────┴─────────────────────┴─────────────┴─────────────────┤
│ Script Panel: [◻][◻][▷] ● Idle [▷]                [▶][◻][▶]...     │
│                    "Open a script to edit"  [Open...]                 │
├──────────────────────────────────────────────────────────────────────┤
│ ↕ cu.Bluetooth  115,200 baud  8N1  TX:0  RX:0  CTS:○ DSR:○ DCD:○  │
└──────────────────────────────────────────────────────────────────────┘
```

**Key observations from screenshots:**
- Sidebar: session list with icons (≈ for router, ↕ for serial)
- Right-click on sidebar session shows context menu: "Save as Profile" / "Close"
- Hex View and Decoder View are side-by-side panes to the right of the main content
- Script panel spans the full bottom, with its own toolbar row
- Status bar is a single row at the very bottom with port info + modem LEDs

### Toolbar Area (top of main content, from `screenshots/Macterm_swift.png`)

The macOS native toolbar shows (right side of title bar):
```
[+] [⬚] [▶] [⏸] [⏹] [⬇] [⬆] [♦] [◉] [⚙]
```

Visible icons include: new connection (+), various view toggles, play/pause/stop controls, transfer buttons, settings.

---

## 2. New Connection Dialog (from screenshots)

### Basic View (`new connection.png`)

```
┌───────────────────────────────────────────────────┐
│                 New Connection                     │
│                                                    │
│ Type:  [Serial]  SSH  Local Shell  Router  Modbus  │
│                                                    │
│ Session Name  [________________________]           │
│ Port          /dev/cu.Bluetooth-Incoming-Port  ⊘↻⊕│
│ Baud Rate     115200                               │
│               ▷ Advanced                           │
│                                                    │
│   Cancel          Save & Connect      [Connect]    │
└───────────────────────────────────────────────────┘
```

**Tab bar:** Serial | SSH | Local Shell | **Router** | Modbus Client
- 5 tabs (not 4 — includes Modbus Client)
- Active tab has a highlight/pill background

### Advanced Section Expanded (`new_connection_advanced_section.png`)

```
│ Session Name  [________________________]           │
│ Port          /dev/cu.Bluetooth-Incoming-Port  ⊘↻⊕│
│ Baud Rate     115200                               │
│               ▽ Advanced                           │
│ Data Bits     8  ⊘                                 │
│ Stop Bits     1  ⊘                                 │
│ Parity        None  ⊘                              │
│       Flow Control                                 │
│       ☐ CTS (Hardware)                             │
│       ☐ XON/XOFF (Software)                       │
```

- Advanced section is collapsible (▷/▽ toggle)
- Flow Control shows checkboxes, not a dropdown

### Router Tab (`router_new_selection.png`)

```
│ Type:  Serial  SSH  Local Shell  [Router]  Modbus  │
│                                                    │
│ Session Name  [________________________]           │
│                  Port A              ▷ Advanced     │
│ Port          Select...         ⊘                  │
│ Baud Rate     115200            ⊘                  │
│                  Port B              ▷ Advanced     │
│ Port          Select...         ⊘                  │
│ Baud Rate     115200            ⊘                  │
│                                                    │
│ ☐ Start routing automatically on connect           │
```

- **Stacked layout** (not side-by-side): Port A section on top, Port B section below
- Each has its own collapsible "▷ Advanced" section
- "Start routing automatically on connect" checkbox at bottom

### Router Tab with Advanced Expanded (`router/router_new_selection_advanced.png`)

```
│                  Port A              ▽ Advanced     │
│ Port          Select...         ⊘                  │
│ Baud Rate     115200            ⊘                  │
│ Data Bits     8                 ⊘                  │
│ Stop Bits     1                 ⊘                  │
│ Parity        None              ⊘                  │
│       Flow Control                                 │
│       ☐ CTS (Hardware)                             │
│       ☐ XON/XOFF (Software)                       │
│                  Port B              ▽ Advanced     │
│ Port          Select...         ⊘                  │
│ Baud Rate     115200            ⊘                  │
│ Data Bits     8                 ⊘                  │
│ Stop Bits     1                 ⊘                  │
│ Parity        None              ⊘                  │
│       Flow Control                                 │
│       ☐ CTS (Hardware)                             │
│       ☐ XON/XOFF (Software)                       │
│ ☐ Start routing automatically on connect           │
```

- Both Port A and Port B can independently expand their Advanced sections
- Identical fields for each: Port, Baud, Data Bits, Stop Bits, Parity, Flow Control

---

## 3. Router Session View (from screenshots)

### Traffic-Only View (`router/router_session.png`)

```
┌─ Sidebar ──────┬─ Alert Banner ─────────────────────────────────────┐
│ Sessions       │ ℹ No flow control on either port. Data may be     │
│                │   lost at high throughput.                          │
│  ≈ example     ├────────────────────────────────────────────────────┤
│                │ [🔍 Search hex or ASCII...]  [Both] [A→B] [B→A]   │
│                │                                                     │
│                │  ◆ A→B  ◆ B→A     [▶][⏸][⏹][↻][↓][🧹][⬆][⬆]    │
│                │                                                     │
│                │                                                     │
│                │           (empty traffic log area)                  │
│                │                                                     │
│                │                                                     │
│                ├─────────────────────────────────────────────────────┤
│                │ 0 entries   A→B: 0 B   B→A: 0 B                   │
├────────────────┼─────────────────────────────────────────────────────┤
│                │ ● A: cu.debug-console  115,200 8N1 TX:0 RX:0      │
│                │   ○ CTS ○ DSR                                       │
│                │ ● B: tty.Bluetooth-Incoming-Port  115,200 8N1      │
│                │   TX:0 RX:0  ○ CTS ○ DSR                           │
├────────────────┴─────────────────────────────────────────────────────┤
│ ↔ Idle   A→B: 0   B→A: 0       TX:... RX:...                       │
└──────────────────────────────────────────────────────────────────────┘
```

**Key observations:**
- **Alert banner** at top: light info banner saying "No flow control on either port..."
- **Traffic toolbar**: search field, direction filter buttons (Both/A→B/B→A as segmented control), byte counter badges (A→B green, B→A green)
- **Action buttons** (right side of traffic toolbar): Play, Pause, Stop, Reconnect, Auto-scroll, Clear, Export icons
- **Traffic status bar**: entry count + directional byte counters
- **Port A status row**: green dot, port name, baud, 8N1, TX/RX counters, CTS/DSR LEDs
- **Port B status row**: same layout
- **Bottom status bar**: route state (Idle), A→B/B→A totals

### With Hex + Decoder Panes (`router/router_session_decoder_and_hex.png`)

```
┌─ Sidebar ─┬─ Traffic Log ──────┬─ Hex View ──────┬─ Decoder View ──┐
│            │ ℹ No flow control..│                  │ [Decoder] [All] │
│ ≈ example  │                    │                  │                 │
│            │ [Both][A→B][B→A]  │  (hex display)   │  (decoded msgs) │
│            │                    │                  │                 │
│            │  (traffic entries) │  0 bytes total   │  0 messages     │
│            │                    │  RX: 0  TX: 0   │                 │
│            │                    │                  │                 │
│            ├────────────────────┤                  │                 │
│            │ 0 entries A→B:0   │                  │                 │
├────────────┼────────────────────┴──────────────────┴─────────────────┤
│            │ ● A: cu.debug...  115,200 8N1 TX:0 RX:0 ○CTS ○DSR     │
│            │ ● B: tty.Bluet... 115,200 8N1 TX:0 RX:0 ○CTS ○DSR     │
├────────────┴─────────────────────────────────────────────────────────┤
│ ↔ Idle   A→B: 0   B→A: 0                                           │
└──────────────────────────────────────────────────────────────────────┘
```

- Three-pane layout: Traffic Log | Hex View | Decoder View
- Hex and Decoder panes have their own toolbar rows (byte count, direction filter)
- Panes are resizable

---

## 4. Decoder Settings Popover (`decoder_pane_setting_selection.png`)

```
┌─ Protocol Decoders ──────────────────────────┐
│ Built-in                                      │
│ ☑ AT Commands                       [Try It]  │
│   Modern AT command/response classification    │
│   ☑ ANSI Color Injection                      │
│ ☐ NMEA 0183                        [Try It]  │
│   GPS NMEA sentence parsing                    │
│ ☐ Modbus RTU                        [Try It]  │
│   Binary Modbus RTU frame decoding with CRC16  │
│ ☐ Modbus ASCII                      [Try It]  │
│   Text-mode Modbus ASCII frame decoding...     │
└───────────────────────────────────────────────┘
```

- Popover with checkboxes for each decoder
- Each decoder has: name, description, "Try It" button, optional "ANSI Color Injection" sub-toggle
- AT Commands shown checked with ANSI injection enabled

---

## 5. File Transfer Menu (`modem_file_send.png`)

Dropdown menu with transfer protocol options:
```
XMODEM Send...
XMODEM Receive...
YMODEM Send...
YMODEM Receive...
ZMODEM Send...
ZMODEM Receive...
```

---

## 6. Macro Controls (`macro_controls.png`)

Popover list of macros:
```
┌──────────────────────────────────────┐
│ test2                                │
│   0 actions                    [Run] │
│ test again                           │
│   1 action                     [Run] │
│ action3                              │
│   1 action                     [Run] │
│ print this test                      │
│   0 actions                    [Run] │
│ this is command9                     │
│   1 action                     [Run] │
│ dfadf                                │
│   0 actions                    [Run] │
│ czxv                                 │
│   0 actions                    [Run] │
├──────────────────────────────────────┤
│ [New Macro...]  [Import...]  [Export]│
└──────────────────────────────────────┘
```

---

## 7. Script Panel (from `serial_scripting/` screenshots)

### Empty State (`serial_scripting_pane.png`)

```
┌─ Script Toolbar ─────────────────────────────────────────────────┐
│ [◻][◻][▷] ● Idle [▷]                          [▶][◻][▶][⬇][⬆] │
├──────────────────────────────────────────────────────────────────┤
│                                                                   │
│                    📎 Open a script to edit                       │
│                         [Open...]                                 │
│                                                                   │
└──────────────────────────────────────────────────────────────────┘
```

### With Script Loaded (`serial_scripting_pane_text_editor.png`)

```
┌─ File List (left) ─┬─ Script Editor (center) ──────────────────┐
│ at_modem_test.py   │ #!/usr/bin/env python3                     │
│ at_modem_test2.py  │ """Example AT modem test suite..."""        │
│ test1_protocol.py  │                                             │
│ interactive_debug  │ from macterm import MacTerm, TimeoutError   │
│ loopback_test.py   │                                             │
│ production_test.py │ ser = MacTerm()                             │
│ wifi_test.py       │ ser.log("AT Modem Test Suite...", "info")   │
│ mock_responder.py  │                                             │
│ capture_shell.py   │ # Test 1: Basic connectivity                │
│                    │ try:                                         │
│                    │     ser.assert_response("AT\r\n", "OK"...  │
│                    │ except TimeoutError:                         │
│                    │     ser.log("FATAL: Device not...", "fail") │
├────────────────────┴─────────────────────────────────────────────┤
│ [Select All]  [Select None]                                      │
└──────────────────────────────────────────────────────────────────┘
```

- Left: file browser with Python test scripts
- Center: syntax-highlighted code editor (green = comments/strings, white = code, purple = keywords, yellow = strings)
- Script toolbar has run/stop/step controls and status indicator

### Script Log Output (`serial_scripting/script_log.png`)

```
│ ● Script started: at_modem_test.py                               │
│ ● Script connected                                               │
│ ● === AT Modem Test Suite ===                                    │
│ ▲ Breakpoint: Ready to begin? Device should be powered on.      │
│ ✗ FAIL: 'AT' => expected 'OK' not found                         │
│ ✗ FATAL: Device not responding to AT                             │
│ ✗ Script exited with code 1                                      │
│ ● Script disconnected                                            │
```

Color coding:
- Green (●): info messages
- Yellow (▲): breakpoints/warnings  
- Red (✗): failures and errors

---

## 8. Status Bar Details (from router screenshots)

### Per-Port Status Rows

```
● A: cu.debug-console   115,200  8N1  TX:0  RX:0  ○ CTS ○ DSR
● B: tty.Bluetooth-...  115,200  8N1  TX:0  RX:0  ○ CTS ○ DSR
```

| Element | Style |
|---------|-------|
| Connection dot | Green = connected, Red = disconnected |
| Port label | "A:" or "B:", bold |
| Port name | Last path component |
| Baud rate | With comma separator (115,200) |
| Serial params | "8N1" format |
| TX/RX counters | Monospaced |
| CTS/DSR LEDs | Green dot = asserted, hollow circle = de-asserted |

### Route Status Row

```
↔ Idle   A→B: 0   B→A: 0
```

| State | Color |
|-------|-------|
| Idle | Gray/secondary |
| Active | Green |
| Paused | Yellow |
| Stopped | Gray |
| Error (A/B/Both) | Red |

---

## 9. Sidebar Session Icons

From screenshots:
- **Router session**: ≈ icon (two wavy lines) — "example"
- **Serial session**: ↕ icon (up/down arrows) — "cu.Bluetooth-Inc..."
- Right-click context menu: "Save as Profile" / "Close"

---

## 10. Key Differences: Swift vs Current Tauri Implementation

| Aspect | Swift (screenshots) | Tauri (current) |
|--------|-------------------|-----------------|
| **Connection tabs** | 5 tabs: Serial, SSH, Local Shell, Router, Modbus Client | 4 tabs (missing Modbus Client) |
| **Router config layout** | Stacked (Port A above Port B), each with collapsible Advanced | Side-by-side columns |
| **Advanced section** | Collapsible ▷/▽ toggle | Always expanded |
| **Flow control** | Checkboxes (CTS Hardware, XON/XOFF Software) | Dropdown select |
| **Alert banner** | Blue info banner at top of router view | Not implemented |
| **Traffic toolbar** | Segmented control for direction (Both/A→B/B→A) | Dropdown select |
| **Direction badges** | Color-coded byte counter badges (◆ A→B ◆ B→A) in toolbar | In status area only |
| **Status bar** | 3 rows (Port A / Port B / Route state) | Single row |
| **Modem LEDs** | Per-port CTS/DSR with hollow/filled circles | Not shown |
| **Baud rate format** | Comma-separated (115,200) | Plain number |
| **Hex/Decoder panes** | Resizable side panes alongside traffic | Not connected to router |
| **Script panel** | Bottom panel with file browser + code editor + log | Not in Tauri yet |
| **Decoder settings** | Popover with checkboxes + "Try It" buttons + ANSI toggle | Different layout |
| **Macro list** | Popover with name/action count/Run button per macro | Different layout |
| **File transfer** | Dropdown menu (XMODEM/YMODEM/ZMODEM Send/Receive) | Not in Tauri yet |
| **Sidebar icons** | ≈ for router, ↕ for serial | Generic icons |
| **Context menu** | Right-click: Save as Profile / Close | Not implemented |

---

## 11. Implementation Priority for Tauri

Suggested order for bringing the Tauri router UI to parity with Swift:

### High Priority (core functionality gaps)
1. **Status bar** — 3-row layout with per-port status, modem signals, route counters
2. **Alert banner** — dismissable warnings for config mismatches / no flow control
3. **Connection dialog** — stacked Port A/B layout, collapsible Advanced, flow control checkboxes
4. **Hex/Decoder side panes** — wire up to router data, add resizable splitters
5. **Direction filter** — segmented control (Both/A→B/B→A) instead of dropdown

### Medium Priority (feature parity)
6. **Traffic display modes** — ASCII and Raw modes alongside hex
7. **Export** — plain text + HTML traffic export
8. **Companion logging** — 7-file logging with observer pattern
9. **Sidebar** — router icon (≈), right-click context menu (Save as Profile / Close)
10. **Baud rate formatting** — comma-separated display

### Lower Priority (polish)
11. **Script panel** — file browser + code editor + run/stop/step + log output
12. **Decoder settings popover** — match checkbox + "Try It" + ANSI injection layout
13. **Macro popover** — name/action count/Run per macro, Import/Export
14. **File transfer menu** — XMODEM/YMODEM/ZMODEM send/receive dropdown
15. **Modbus Client tab** — 5th connection type
16. **Configurable font** — respect appearance settings
