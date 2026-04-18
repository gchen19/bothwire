# Known Bugs — Tauri GUI

## Open

_(none)_

## Resolved

### 3. Macro hotkeys don't work on Linux/Windows
**Status:** Fixed
**Where:** Macro keyboard shortcuts (Cmd/Ctrl+1–9) in Tauri webview
**Root cause:** The shortcuts were never wired up at all — `shortcut_number` was stored on each `Macro` but no keydown handler or native menu bound them. A web-level `keydown` handler wouldn't have worked either, since the Tauri webview (WebKitGTK on Linux, WebView2 on Windows) claims `Ctrl+1–9` before the page sees them.
**Fix:** Added a native Tauri menu with a "Macros" submenu of 9 items bound to `CmdOrCtrl+1` … `CmdOrCtrl+9` in `lib.rs` (`build_app_menu` / `handle_menu_event`). On fire, the Rust side looks up the macro whose `shortcut_number` matches the slot and runs it via the same `run_macro_by_id` helper the `macro_run` command uses. Accelerators fire at the native layer, before the webview can grab them.

### 1. Router hex viewer and decoder panes do not appear
**Status:** Fixed
**Root cause:** CSS layout — the `.router-content-area` needed `position: relative` with children using `position: absolute; inset: 0` to establish definite dimensions for the ResizableSplitter. Flex-only height chains failed to resolve `height: 100%` through nested flex containers.
**Fix:** Added `.router-content-area` with position-based sizing, `.router-side-panes` wrapper for hex/decoder children.

### 2. Modbus Client tab overflows connection dialog
**Status:** Fixed
**Fix:** Widened dialog from 400px to 520px, shortened tab label to "Modbus", added `overflow-x: auto` on tab container.
