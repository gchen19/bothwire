# Known Bugs — Tauri GUI

## Open

### 3. Macro hotkeys don't work on Linux/Windows
**Severity:** Medium
**Where:** Macro keyboard shortcuts (Cmd/Ctrl+1-9) in Tauri webview
**Expected:** Pressing Ctrl+1-9 triggers the corresponding macro
**Actual:** Shortcuts are intercepted by the window manager or webview before reaching the app
**Root cause:** Web-level `keydown` events are lower priority than native shortcuts. On macOS Swift, this worked because shortcuts were registered via `NSMenuItem.keyEquivalent` in the native menu bar. The Tauri webview (WebKitGTK on Linux, WebView2 on Windows) intercepts Ctrl+1-9 for its own purposes (tab switching, etc.).
**Fix:** Register shortcuts via Tauri's `global_shortcut` plugin or `tauri::menu` (native menu bar) instead of relying on web-level keyboard events.

## Resolved

### 1. Router hex viewer and decoder panes do not appear
**Status:** Fixed
**Root cause:** CSS layout — the `.router-content-area` needed `position: relative` with children using `position: absolute; inset: 0` to establish definite dimensions for the ResizableSplitter. Flex-only height chains failed to resolve `height: 100%` through nested flex containers.
**Fix:** Added `.router-content-area` with position-based sizing, `.router-side-panes` wrapper for hex/decoder children.

### 2. Modbus Client tab overflows connection dialog
**Status:** Fixed
**Fix:** Widened dialog from 400px to 520px, shortened tab label to "Modbus", added `overflow-x: auto` on tab container.
