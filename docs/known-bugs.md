# Known Bugs — Tauri GUI

## Open

### 1. Router hex viewer and decoder panes do not appear
**Severity:** High
**Where:** RouterView.tsx — clicking Hex/Decoder toggle buttons in router toolbar
**Expected:** Hex viewer and decoder pane appear as side panes next to the traffic log, showing data from the router's forwarding engine (A-received = RX, B-received = TX)
**Actual:** Nothing visible happens when toggling. The panes either don't render or collapse to zero height.
**Backend status:** Rust backend is wired — `RouterEngine` owns `HexStore` + `DecoderEngine`, feeds traffic data during forwarding, and exposes `router_hex_dump`, `router_decoder_list`, `router_decoder_messages`, `router_decoder_enable`, `router_decoder_disable` IPC commands. Frontend components (`HexView`, `DecoderPane`) accept `routerMode` prop to call these commands.
**Root cause:** Likely a CSS/layout issue — the `ResizableSplitter` or its parent container doesn't have proper height, causing the second pane to collapse. Needs investigation with browser DevTools to inspect the actual rendered DOM and computed styles.
**Swift reference:** `RouterContainerView.swift` uses `ResizablePaneLayout` with weight-based sizing (traffic=3, hex=2, decoder=2). Data wired via `connectionA.dataObservers` → `hexStore.appendRX(data)` / `decoderEngine.processData(data, .rx)`.

### 2. Modbus Client tab overflows connection dialog
**Severity:** Low
**Where:** ConnectionDialog.tsx — 5th tab "Modbus Client" extends beyond dialog width
**Expected:** All 5 tabs fit within the dialog width, possibly with smaller text or scrollable tabs
**Actual:** "Modbus Client" text wraps or extends beyond the dialog boundary
**Fix:** Either make tabs scrollable, reduce tab text (e.g., "Modbus" instead of "Modbus Client"), or increase dialog width for the 5-tab layout.
