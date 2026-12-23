# Keyboard Shortcut Customization

Design document for user-customizable keyboard shortcuts in Bothwire.

## Current Shortcut Inventory

### Menu Bar Shortcuts (SwiftUI CommandMenu)

| Shortcut | Action | Menu |
|----------|--------|------|
| Cmd+Shift+N | New Connection | File |
| Cmd+W | Close Session | File |
| Cmd+N | New Window | File |
| Cmd+F | Find in Terminal | Find |
| Cmd+Shift+H | Toggle Hex View | View |
| Cmd+Shift+D | Toggle Decoder View | View |
| Cmd+Shift+P | Toggle Script Panel | View |
| Cmd+Shift+R | Reconnect / Disconnect | Session |
| Cmd+B | Send Break | Session |
| Cmd+Shift+L | Start / Stop Logging | Session |
| Cmd+Shift+K | Stop All Routing | Router |

### Macro Shortcuts (NSEvent Monitor)

| Shortcut | Action |
|----------|--------|
| Ctrl+1 through Ctrl+9 | Run macro assigned to slot 1–9 |

### Implicit macOS Shortcuts (not app-defined)

| Shortcut | Action |
|----------|--------|
| Cmd+C | Copy |
| Cmd+V | Paste |
| Cmd+A | Select All |
| Cmd+Q | Quit |
| Cmd+, | Preferences |
| Cmd+H | Hide App |
| Cmd+M | Minimize Window |

### Dialog Shortcuts

| Shortcut | Action | Context |
|----------|--------|---------|
| Return/Enter | Confirm (default action) | All sheets/dialogs |
| Escape | Cancel / Dismiss | All sheets/dialogs |

---

## Remappable Action Space

Every action below is a candidate for user-customizable keyboard shortcuts. They are grouped by category.

### 1. Connection Management

| Action | Default | Notes |
|--------|---------|-------|
| New Connection | Cmd+Shift+N | Opens connection sheet |
| Close Session | Cmd+W | Closes active session |
| Reconnect | Cmd+Shift+R | Reconnect serial / disconnect toggle |
| Quick-connect to Profile 1–N | (none) | Jump to a saved connection profile by index or name |
| Cycle Next Session | (none) | Switch to next session in sidebar |
| Cycle Previous Session | (none) | Switch to previous session in sidebar |
| Select Session by Index | (none) | Jump to session 1, 2, 3… directly |

### 2. Terminal & Data

| Action | Default | Notes |
|--------|---------|-------|
| Send Break | Cmd+B | Sends serial break signal |
| Find in Terminal | Cmd+F | SwiftTerm find bar |
| Toggle Local Echo | (none) | Currently settings-only |
| Cycle Line Ending Mode | (none) | CR → LF → CRLF cycle |
| Clear Terminal Scrollback | (none) | Wipe terminal buffer |
| Send File | (none) | Plain text file send |
| XMODEM Send | (none) | Start XMODEM send dialog |
| XMODEM Receive | (none) | Start XMODEM receive dialog |

### 3. View Panels

| Action | Default | Notes |
|--------|---------|-------|
| Toggle Hex View | Cmd+Shift+H | Show/hide hex panel |
| Toggle Decoder View | Cmd+Shift+D | Show/hide decoder panel |
| Toggle Script Panel | Cmd+Shift+P | Show/hide script output |
| Focus Terminal | (none) | Return keyboard focus to terminal input |
| Toggle Sidebar | (none) | Collapse/expand session sidebar |

### 4. Logging & Export

| Action | Default | Notes |
|--------|---------|-------|
| Start / Stop Logging | Cmd+Shift+L | Toggle session log |
| Export Hex View | (none) | Export to text/HTML |
| Export Decoder View | (none) | Export to text/HTML |
| Export Traffic Log | (none) | Router traffic export |

### 5. Modem Signals

| Action | Default | Notes |
|--------|---------|-------|
| Toggle DTR | (none) | Useful for bootloader entry (ESP32, Arduino) |
| Toggle RTS | (none) | Hardware flow control toggle |
| Read Modem Status | (none) | Display CTS/DSR/DCD in status bar |

### 6. Macros

| Action | Default | Notes |
|--------|---------|-------|
| Run Macro by Slot | Ctrl+1–9 | Run macro assigned to slot 1–9 |
| Open Macro List | (none) | Show macro popover |
| Edit Macros | (none) | Open macro editor |

### 7. Scripting

| Action | Default | Notes |
|--------|---------|-------|
| Run Script | (none) | Launch the currently loaded script |
| Stop Script | (none) | Terminate running script |
| Pause / Resume Script | (none) | Toggle script pause |
| Step Script | (none) | Single-step past a breakpoint |

### 8. Router

| Action | Default | Notes |
|--------|---------|-------|
| Emergency Stop All | Cmd+Shift+K | Kill all active router sessions |
| Toggle Router Pause | (none) | Pause/resume forwarding |
| Clear Traffic Log | (none) | Clear router traffic display |

---

## macOS System-Level Restrictions

macOS reserves certain key combinations at the system level. These are intercepted by the window manager before they reach the app, making them effectively unusable for custom shortcuts.

### Reserved by Mission Control / Spaces

| Combination | System Action |
|-------------|---------------|
| **Cmd+1 through Cmd+9** | Switch to Desktop 1–9 (if enabled in System Settings → Desktop & Dock) |
| Ctrl+Up Arrow | Mission Control |
| Ctrl+Down Arrow | Application Windows |
| Ctrl+Left/Right Arrow | Switch Space left/right |
| Ctrl+1–9 | Switch to Desktop 1–9 (alternate binding; conflicts if user has enabled this in System Settings) |

**Impact:** Cmd+1–9 was originally used for macro shortcuts but proved unreliable because macOS intercepts these events before they reach the app. Bothwire switched to Ctrl+1–9, which works because fewer users have the Ctrl+N desktop-switching variant enabled. However, users who do use Ctrl+N for Spaces will experience conflicts.

### Reserved by Spotlight / Siri

| Combination | System Action |
|-------------|---------------|
| Cmd+Space | Spotlight Search |
| Cmd+Option+Space | Spotlight (alternate) |

### Reserved by App Management

| Combination | System Action |
|-------------|---------------|
| Cmd+Tab | Application switcher |
| Cmd+` | Cycle windows within app |
| Cmd+H | Hide current app |
| Cmd+M | Minimize window |
| Cmd+Q | Quit app |
| Cmd+W | Close window (AppKit convention) |
| Cmd+, | Open Preferences |

### Reserved by Input / Accessibility

| Combination | System Action |
|-------------|---------------|
| Cmd+Ctrl+Space | Character Viewer (emoji picker) |
| Cmd+Ctrl+F | Toggle Full Screen |
| Various Fn combinations | Dictation, Do Not Disturb, etc. |
| Ctrl+F2 | Move focus to menu bar |
| Ctrl+F3 | Move focus to Dock |

### Reserved by Screenshot

| Combination | System Action |
|-------------|---------------|
| Cmd+Shift+3 | Screenshot entire screen |
| Cmd+Shift+4 | Screenshot selection |
| Cmd+Shift+5 | Screenshot toolbar |

### Practical Implications

1. **Cmd+digit is off-limits.** Even if a user disables Mission Control hotkeys, it is not safe to assume these are available. The app should never default to Cmd+digit bindings.

2. **Ctrl+digit is mostly safe** but not guaranteed. Users who have configured Ctrl+N for desktop switching in System Settings will experience conflicts. The customization UI should warn about potential conflicts when assigning Ctrl+digit.

3. **Cmd+Shift+letter is the safest modifier combination** for app shortcuts. macOS reserves very few Cmd+Shift combinations (mainly Cmd+Shift+3/4/5 for screenshots). Bothwire already uses this pattern for most of its menu shortcuts.

4. **Cmd+Option+letter** is another safe range with minimal system conflicts.

5. **Function keys (F1–F12)** are available but may be mapped to hardware functions (brightness, volume) depending on keyboard settings. Users with "Use F1, F2, etc. as standard function keys" disabled would need to hold Fn.

6. **Chord sequences** (e.g., Ctrl+M followed by a second key) bypass all system conflicts entirely since macOS does not intercept multi-key sequences. This is the most flexible approach for power users.

---

## Safe Modifier Ranges for Custom Shortcuts

| Modifier Combination | Availability | Notes |
|----------------------|-------------|-------|
| Cmd+Shift+letter | High | Best range; few system conflicts beyond screenshot keys |
| Cmd+Option+letter | High | Rarely used by macOS; may conflict with character input on non-US keyboards |
| Cmd+Option+Shift+letter | Very high | Almost never used by macOS; complex to type |
| Ctrl+letter | Medium | Some conflicts with terminal control characters (Ctrl+C, Ctrl+Z, Ctrl+D) |
| Ctrl+digit | Medium | Mostly safe; potential Spaces conflict |
| Ctrl+Shift+letter | High | Rarely used by macOS |
| F1–F12 | Medium | May require Fn key depending on keyboard settings |
| Ctrl+Shift+digit | Very high | No known system conflicts |

---

## Conflict Considerations for Terminal Apps

Terminal applications face a unique challenge: many key combinations that would be "free" in a normal app are meaningful terminal control characters.

### Terminal Control Characters (Ctrl+letter)

| Combination | Terminal Meaning | Remappable? |
|-------------|-----------------|-------------|
| Ctrl+C | SIGINT (interrupt) | No — essential for terminal use |
| Ctrl+D | EOF | No — needed for shell logout |
| Ctrl+Z | SIGTSTP (suspend) | No — needed for job control |
| Ctrl+L | Clear screen | Low priority — terminal convention |
| Ctrl+A | Move to beginning of line | Low priority — shell navigation |
| Ctrl+E | Move to end of line | Low priority — shell navigation |
| Ctrl+R | Reverse search | Low priority — shell convention |
| Ctrl+W | Delete word backward | Low priority — shell convention |
| Ctrl+U | Delete to beginning of line | Low priority — shell convention |
| Ctrl+K | Delete to end of line | Low priority — shell convention |

**Rule:** Ctrl+letter shortcuts should be avoided for app-level actions because they collide with terminal input. Ctrl+digit (1–9, 0) is safe since these have no standard terminal meaning.

### SSH / Remote Session Considerations

When the user is in an SSH session, keyboard shortcuts must not interfere with remote application keybindings (e.g., vim, emacs, tmux). This reinforces that app-level shortcuts should use Cmd-based modifiers (which are never forwarded to the remote) rather than Ctrl-based ones.

**Exception:** Ctrl+digit is safe even in SSH because remote applications do not use Ctrl+digit sequences.

---

## Suggested Default Additions

Based on the gaps identified above, these are suggested defaults for currently unbound actions. All use safe modifier ranges.

| Action | Suggested Default | Rationale |
|--------|-------------------|-----------|
| Toggle DTR | Cmd+Shift+T | Common embedded workflow (bootloader entry) |
| Toggle RTS | Cmd+Shift+Y | Adjacent to DTR shortcut on keyboard |
| Clear Terminal | Cmd+Shift+X | Analogous to "clear" |
| Cycle Line Ending | Cmd+Shift+E | E for "ending" |
| Next Session | Cmd+] | Standard macOS "next tab" convention |
| Previous Session | Cmd+[ | Standard macOS "previous tab" convention |
| Toggle Sidebar | Cmd+Shift+S | Consistent with many macOS apps |
| Focus Terminal | Cmd+Shift+F | "Focus" |
| Run Script | Cmd+R | "Run" — standard Xcode convention |
| Stop Script | Cmd+. | "Stop" — standard Xcode convention |
| Open Macro List | Cmd+Shift+M | M for "macros" |

---

## Customization UI Design Considerations

### Storage

User-customized shortcuts should be persisted in a JSON file:
- **Location:** `~/Library/Application Support/Bothwire/keybindings.json`
- **Format:** Action ID → key combination mapping
- **Fallback:** If no custom file exists, use built-in defaults

### Conflict Detection

The UI must detect and warn about:
1. **Duplicate bindings** — two actions mapped to the same key combination
2. **System conflicts** — combinations known to be reserved by macOS (maintain a blocklist)
3. **Terminal conflicts** — Ctrl+letter combinations that interfere with terminal input
4. **Modifier-only issues** — combinations that differ only by modifier on non-US keyboard layouts (Cmd+Option can produce special characters)

### Reset to Defaults

Provide per-shortcut and global "Reset to Default" options so users can recover from misconfiguration.

### Import / Export

Allow exporting and importing keybinding files for:
- Sharing configurations between machines
- Matching muscle memory from other terminal apps (TeraTerm, PuTTY, minicom)
- Version-controlling personal preferences

### Preset Profiles

Consider bundled presets:
- **Bothwire Default** — the current default set
- **TeraTerm-like** — mapped to match TeraTerm conventions where possible
- **PuTTY-like** — mapped to match PuTTY conventions where possible
- **Minimal** — only essential shortcuts enabled, to minimize accidental triggers
