# Binate

A USB/Serial terminal — a TeraTerm-style tool for talking to embedded devices over serial.

> **⚠️ Status — the native SwiftUI macOS app is being sunset.** The cross-platform
> **Tauri UI (Rust + TypeScript) in [`binate-ui/`](binate-ui/) is now the primary,
> actively-developed product** — new features and bug fixes belong there. The Swift code
> is in maintenance only:
> - **`Binate/`** — the legacy SwiftUI macOS app. Still builds and runs locally, but is
>   **no longer built or tested in CI** (its app-hosted tests launch the GUI). Avoid
>   adding new features here.
> - **`BinateCLI/`** — the `binate` CLI. Still maintained; shares `Binate/Models/` and is
>   the only Swift target macOS CI builds + tests. The shared model code is additionally
>   covered on Linux via `swift test` (see [Testing](#testing)).
>
> See [docs/TauriMigration.md](docs/TauriMigration.md) for the migration plan.

## Tauri UI Notes (`binate-ui/`)

- **Terminal foreground color:** Use `#f0f0f0` or brighter — `#d4d4d4` is too faint against the dark background
- **Design tokens / theming:** All colors come from CSS custom properties defined in `src/styles.css` — a `:root` dark set plus a `:root[data-theme="light"]` override (gh #104). Style chrome with `var(--token)`, never a raw hex; in JSX `style={{}}` and even imperative `el.style.x = 'var(--token)'` resolve fine. The few runtime-color consumers that need a concrete value (xterm canvas, hex byte palette, decoder color map) read tokens via `readToken()` in `src/theme.ts` and re-read on the `binate-theme` event (see `useThemeSignal`). Theme is chosen in Settings → Appearance (dark/light/system); `App.tsx` applies it to `<html data-theme>`. Respect the contrast rule above in **both** themes.
  - Each block also declares **`color-scheme`** (`dark` / `light`). `data-theme` is ours, `color-scheme` is the engine's — without it the webview keeps painting UA-owned surfaces (scrollbars, `<select>` popups, focus rings, autofill) in the wrong scheme (gh #180).
  - The terminal's **16-colour ANSI palette** is themed too, via `--ansi-*` tokens consumed by `xtermTheme()`. Left to xterm's defaults, coloured device output was unreadable on the light canvas. Light-mode "bright" variants are *more vivid*, not lighter — lighter washes out on white.
  - `src/__tests__/themeTokens.test.ts` parses `styles.css` and enforces the invariants: every theme block declares `color-scheme`, defines an identical token set, and clears its ANSI contrast floor (4.5:1 light, 3:1 dark, ANSI black exempted by convention). Add a token to one block and the test tells you about the others.
  - **Mode vs theme (gh #181).** `mode` (`system` / `light` / `dark`) picks an *appearance*; `theme_light` / `theme_dark` name which theme each appearance uses. "System" therefore means "my light theme by day, my dark theme at night" rather than a hardcoded pair. The pre-#181 single `theme` field is still read on load (migrated into `mode`) and still written on save, so a downgrade doesn't lose the setting.
  - **Adding a theme** is two steps, no resolver changes: append an entry to `THEMES` in `src/theme.ts` (`{ name, label, appearance }`) and add a `:root[data-theme="<name>"] { … }` block to `styles.css` defining the *full* token set plus `color-scheme`. The token/registry tests fail if either half is missing, so a half-finished theme can't ship. An unknown or wrong-appearance theme name falls back to the appearance default **and warns** — it never silently renders dark.
- **Keyboard shortcuts are platform-resolved (gh #233).** `src-tauri/src/settings.rs`'s
  `DEFAULT_KEYBINDINGS` and `src/keybindings.ts`'s `KEY_ACTIONS.default` are the **storage**
  form and are macOS-shaped (`Cmd` = `metaKey`). They are written into settings.json on every
  platform, but `Cmd` is Super/Windows on Linux and Windows and the window manager takes it
  first — so a `Cmd+…` binding there can never fire. `platformDefaultKeybindings()` translates
  at load and `resolveKeybindings()` handles the upgrade: a stored value *identical to* the
  macOS default is treated as an untouched default and becomes this platform's default, while
  anything the user actually chose is kept and only passed through `resolveShortcut`. That
  identity test is why the two default tables must stay byte-identical.
  - The swap is **not** a blanket `Cmd` → `Ctrl`. `Ctrl+B`, `Ctrl+W`, `Ctrl+[` (ESC) and
    `Ctrl+]` (GS) are control bytes the device is owed, so the four bare `Cmd+<key>` defaults
    carry an explicit `defaultOther` with a `Shift` added. A test asserts no platform default
    ever trips `terminalConflictReason`.
  - `useKeyboardShortcuts` resolves the **binding** but deliberately not the pressed combo, so
    a Super press can't stand in for a Ctrl one.
  - Anything user-visible goes through `modifierLabel()` / `formatShortcut()`; never bake a
    modifier into a translation. `hexView.searchHint` interpolates `{{mod}}` for exactly this
    reason — it used to read "Cmd+F to search" on Linux.
  - Platform detection lives in `src/platform.ts` and is **synchronous** (Tauri's `os` plugin
    is async, and a shortcut table that is briefly wrong is one that misfires on the first
    keypress). `__setPlatformForTests` pins it; every test touching shortcuts must, or it
    asserts whatever machine ran it.
- **Toolbar gates are capabilities, not session types (gh #236).** `hasTerminal`
  (`isSerialSession || isProcessSession`) gates what works for any terminal — Clear, Log + log
  format, font size, Macros. `isSerialSession` gates what needs a real UART — DTR/RTS,
  auto-reconnect, Break, echo, Send File, Transfer, Hex, Decoder, Script. Logging is
  terminal-generic because `make_reader_callback` feeds `entry.logger` for a `SessionBackend::Pty`
  exactly as for a `Serial`, so gating it on serial denied SSH/Shell a control the backend always
  supported. `App.test.tsx`'s "toolbar controls by session type" block asserts both directions —
  widening a gate too far fails as loudly as leaving one too narrow.
  - **Tauri commands resolve arguments by parameter name.** `invoke("log_start", { path, format })`
    against `fn log_start(path, timestamped: bool, …)` was rejected before the body ran, so the Log
    button silently did nothing on every platform and session type for as long as the hook has
    existed (gh #265). Nothing caught it because the single call site had no test and the `catch`
    logged to the console only. When adding an `invoke`, match the Rust parameter names exactly and
    pin the payload in a test; surface failures to the user, not just `console.error`.
- **The session toolbar has three tiers and an overflow (gh #239).** It was 21 controls of
  identical weight — same border, same fill, same 11px label — separated by eight hairlines, with
  `flex-wrap: wrap` as its entire responsive behaviour; at 1400px the line-ending `<select>` landed
  alone on a second row of chrome. Now: `.toolbar-group` is a segmented cluster (one border round
  several controls, hairlines between) replacing a bordered pill each plus a separator;
  `.toolbar-toggle` carries `aria-pressed` and a **filled** pressed state, because "on" and "off"
  previously differed only by accent colour — unreadable to a screen reader and to anyone who
  can't see the hue; and `ToolbarOverflow` (`⋯`) holds the settings-shaped controls that were
  occupying primary real estate (font size, line ending, log format).
  - **The ladder is keyed on the toolbar's own width, not the window's.** The toolbar's room is
    the window minus the sessions pane, and that pane is user-resizable 160–400px, so a media
    query is off by up to 240px depending on a setting someone dragged months ago.
    `useElementWidth` observes the row; `TOOLBAR_LABELS_MIN_WIDTH` drops the toggles' text and
    `TOOLBAR_ACTIONS_MIN_WIDTH` moves Send File / Transfer into the overflow. Both are in
    `layout.ts`, both are **measured** (1059px with labels, 784px without) plus ~40px of headroom
    for the Firefox-vs-WebKitGTK font-metric difference. Add a toolbar control and you eat that
    headroom.
  - `useElementWidth` returns a **callback ref**, deliberately. The toolbar is rendered only once
    a session exists, which is later than mount, so an effect keyed on a `RefObject` runs once
    while `ref.current` is still null and never again — the first draft reported `null` forever.
    A zero width means "not laid out yet" and reads as `null`, so nothing sheds before first paint
    (and jsdom, which measures everything as zero, sees the roomy layout by default).
  - **Nothing is dropped, only moved** — that is what makes shedding acceptable instead of
    wrapping. `ToolbarOverflow` is `role="dialog"`, *not* `role="menu"`: half its contents are
    form controls, and announcing a `<select>` as a `menuitem` takes away the combobox semantics.
    It moves focus in on open and returns it to the trigger on Escape.
  - `.toolbar` is `nowrap` with `overflow: hidden`, so a row too wide clips instead of wrapping —
    deliberate, since a clip is a bug worth seeing and `pane-overflow.e2e.ts` measures for it at
    1920/1400/1200/1024/900, asserting one row and `scrollWidth <= clientWidth`.
  - The same tiering applies to the **script panel** header, which carried eleven icon-only
    buttons: five labelled actions (Open…, Run, Pause, Step, Stop) plus a `⋯` for the log's
    housekeeping. And the batch list has **one** folder control now, not two — its unlabelled
    folder icon meant "pick a folder of scripts" while the header's meant "open one .py file", so
    the two read as the same button duplicated. Choosing the folder happens where the folder is:
    the empty state is the picker, and the folder line changes it.

- **Pane toolbars shrink in a deliberate order (gh #235).** `.hex-view` / `.decoder-pane` set
  `min-width: var(--pane-min-width)` and `overflow: hidden`. A flex item defaults to
  `min-width: auto` — its content's intrinsic width — so a toolbar with nothing shrinkable simply
  overflows its pane; the decoder Search box (a hard `width: 100px`) hung 3px past the window edge
  at 1400px and 97px at 1024px. Every toolbar child now sets `min-width: 0` and gives way in a
  chosen order via `flex-shrink` ratios rather than media queries: label first (`100`), then the
  decoder select (`10`), then the search box (`1`, floor 56px). The hex hint truncates with an
  ellipsis for the same reason.
  - **`--pane-min-width` lives in `html`, not `:root`.** `themeTokens.test.ts` requires every
    `:root` token to be redefined by every theme, which is right for colours and wrong for a pane
    width — it fails immediately if you put it there.
  - **The minimum is enforced twice and must agree.** `ResizableSplitter`'s drag limits come from
    `PANE_MIN_WIDTH` (`src/layout.ts`); the panes' floor comes from the CSS token. A splitter that
    can drag a pane below its own CSS minimum makes the pane overflow its wrapper instead of
    stopping. `layoutConstants.test.ts` parses `styles.css` and fails if they drift.
  - `e2e/specs/pane-overflow.e2e.ts` measures geometry rather than diffing pixels — a screenshot
    can show a clipped control but cannot *say* it, and a baseline at one width says nothing about
    another. It owns pty index **4**; the index registry is in `scripts/e2e.sh`, and a spec that
    picks an index the pool doesn't allocate gets an empty port and a connect that never completes.
- **One splitter, keyboard-operable, always mounted (gh #238).** `ResizableSplitter` is now the
  only implementation — the two hand-rolled ones in `App.tsx` (inline styles, `document`
  listeners, imperative `style.width`) are gone. It exposes `role="separator"` with
  `aria-valuenow`, takes focus, and moves on arrow keys (Shift = coarse, Home/End = extremes);
  before this **no pane boundary in the app could be touched without a mouse**. Pointer events
  rather than mouse events, so touch and pen work — verified in real WebKitGTK by
  `pane-overflow.e2e.ts`, which drags a divider.
  - **The terminal div must never move in the React tree.** `term.open(termRef.current)` runs in
    an effect with `[]` deps, so it fires once; if React recreates that node, xterm stays bound to
    a detached element and the terminal goes **permanently blank with no error**. That is why
    these splitters were hand-rolled. Both are therefore *always mounted* — `collapsed` hides the
    divider and second pane instead of unmounting — and `.terminal-split-host` carries the
    show/hide so the splitter never occupies the content column when there is no terminal.
    `App.test.tsx` pins the node identity across a panel toggle; wrap the terminal in anything
    conditional and it fails there rather than in someone's session.
  - **`sizedPane`** picks which pane carries the explicit size. The script panel is `"second"`: a
    user drags "how tall is the panel", and sizing the first pane instead would pin the terminal
    and make the script panel absorb every window resize. Arrow keys always move the *divider* in
    the arrow's direction regardless — an earlier draft flipped the step and inverted the controls.
  - **`.resizable-splitter__pane` is a block box**, so a `flex: 1` child inside it collapses to
    content height. `.terminal-split-host` scopes a `display: flex` fix to both nesting levels
    rather than changing the shared pane and disturbing the other call sites.
  - Sizes persist through `AppSettings` (`terminal_pane_width`, `script_panel_height`) on the
    `usePanelVisibility` path, so Reset to Defaults reaches them. The script panel's height used
    to live in `localStorage` — per-webview, and out of reach of Reset. Its 260px default moved
    from CSS into `SCRIPT_PANEL_DEFAULT_HEIGHT`; left unset a controlled splitter means "no size"
    and halves the area, which it did, at 13.5% of the screen.
- **One font size drives all three viewers (gh #237).** The toolbar stepper sat above the
  terminal, hex and decoder panes but resized only the terminal — the other two hard-coded their
  type, so the control's placement promised global scope and delivered one pane. `App` and the
  stepper publish `--terminal-font-size` and a `binate-font-size` event; `useViewerMetrics` reads
  both and hands the panes their type size *and* row heights. Same shape as
  `readToken`/`useThemeSignal`, deliberately.
  - **Row heights ride along, and must.** Both panes virtualise on a fixed row height (hex 20px,
    decoder 24/16px). Grow the type without the row and the virtual list mis-positions every row
    past the first screen — the `.hex-row` rule even carried a comment saying it must match
    `ROW_HEIGHT` in `HexView.tsx`. Both now derive from `hexRowHeight()` / `decoderRowHeight()` and
    reach CSS as custom properties, so the JS and the stylesheet cannot drift.
  - **The ratios reproduce today's defaults exactly**: a 14px terminal still gives 12px viewers
    with 20/24/16px rows. This fixes the control's scope without redesigning the panes' density,
    and means no visual baseline moves.
  - **Data scales; chrome does not.** `styles.css` has ~135 hard-coded font sizes; scaling
    toolbars and labels too would be a redesign. The issue's own framing is "the hex dump is hard
    to read", so the viewers' content is what follows the stepper.
- **Auto-scroll in the traffic log (gh #279).** Both the hex pane and the router traffic log
  follow new data, and both now have a toggle — but the router's also **pauses when you scroll
  up** and resumes when you scroll back to the bottom. Reaching for the scrollbar is the gesture
  that means "stop moving"; on a busy bus, by the time you have found the button the line you
  wanted is gone. Note the effect that follows sets `scrollTop`, which fires the same event a drag
  does, so the handler has to tell them apart: it remembers the *position* it scrolled to rather
  than setting an "ignore the next event" flag, because that event is not guaranteed — a browser
  may coalesce two scrolls or fire none — and a flag left set swallows the user's next real
  scroll. The hex pane has the toggle but not the auto-pause; making the two match is unclaimed.
- **The home screen is a launcher (gh #240).** It was ~85% empty with one button, so the most
  common thing anyone does with a serial terminal — reconnect to the device they were just using —
  cost seven interactions every launch. `HomeLauncher` puts the likely next action one click away:
  **recents** (persisted, `recent_connections` in `AppSettings`), **detected ports**, and **saved
  profiles** — which is also the first place `ProfileManager`'s saved profiles have ever been
  loadable from the home screen.
  - **A recent is a config, not a label.** `src/recents.ts` converts a `ConnectionConfig` to a
    stored entry and back, so a click on a recent reaches `handleConnect` by the *same* path a
    dialog submit does. A second, parallel connect path is how the two drift.
  - **Identity excludes speed and framing** (`recentIdentity`, mirrored by
    `RecentConnection::identity` in `settings.rs`): reopening a port at a different baud updates
    one row and moves it to the front rather than leaving two rows for one device. Every local
    shell collapses to one entry — it has no target. Modbus is declined outright, because it goes
    through its own panel and a row for it would be an offer the click cannot honour.
  - **The frontend proposes, the backend enforces.** `withRecent` bounds the rendered list;
    `normalize_recents` de-duplicates and truncates on every load *and* update, so neither a
    frontend bug nor a hand-edited settings file can grow it without limit. The first occurrence
    of an identity wins, because the list is stored most-recent-first.
  - **Written only after a connect resolves.** A recent is an offer to reopen something; offering
    a device that refused to open is worse than an empty list.
  - **The port list is ranked and capped at 6.** A real Linux box enumerates every `/dev/ttyS*`
    stub whether or not a UART is behind it — this repo's own CI machine reports forty-odd ports —
    and forty rows on the home screen would be worse than the void they replaced. USB and virtual
    ports rank above bare `ttyS` stubs; the rest stay in the dialog, which is the right place for a
    complete list. Ranking, not filtering: an industrial PC really does have working `ttyS` ports.
  - **A remembered port that is not attached is disabled and says so.** Offering a click that can
    only fail is worse than showing it greyed — the device is absent, so not even the gh #219
    "who holds this port" machinery has anything useful to say.
  - **`BINATE_PORTS_ONLY=1` makes the screen baseline-able.** `available_ports` skips the hardware
    scan when it is set, so `scripts/e2e.sh` gets exactly its pty pool and the `home` baseline
    reproduces on any machine. Without it no baseline containing a port list could ever pass:
    the list is a property of the hardware, not of the UI. Unset in production.
  - The launcher polls `list_ports` every 3 s while mounted — a device plugged in *while looking
    at this screen* is the case the screen exists for, and there is no hotplug event to subscribe
    to. It unmounts the moment a session opens, so it never polls behind a live terminal.
  - Browser dev mode has both states: `?fixture=empty` is the populated launcher, `?fixture=fresh`
    is first launch, where the answer is guidance rather than three empty containers.
- **One form field, three panels (gh #241, gh #272).** The connection dialog, the Modbus panel
  and Settings each invented their own field markup, label casing and column widths. `FormField`
  (`src/components/FormField.tsx`) is the row they share, and `.form-grid` the grid — the Modbus
  panel's 190/260/90/90/90/90/90px columns were what happens without one.
  - **`htmlFor` is a required prop, not an optional one.** Twenty-four controls had no
    programmatic name at all: a screen reader announced them as bare "combo box", with the visible
    text sitting in a sibling element associated with nothing. Making the association impossible
    to omit is what stops that returning — and it is also what makes a label click focus its
    control, which none of these forms did. Prefer a real `<label>` over `aria-label` wherever
    text is already on screen; duplicating the string into an attribute is how the two drift, and
    only one of them is what sighted users read. `FormFieldGroup` is the `<fieldset>`/`<legend>`
    case, for a name that belongs to a *set* of controls (the router tab's flow-control pair).
  - **Labels are sentence case**, and the uppercase `text-transform` is gone. An uppercased label
    reads as a section *header*, which is what made the dialog look like six headings stacked on
    six dropdowns.
  - **A field's own button rides the label line**, never the control line (`FormField`'s `action`
    prop). Beside the control it steals width from that one input: Port stopped 33px short of the
    five fields under it, so the form had two right edges.
  - **The serial tab's framing lives behind an `<details>` disclosure** that opens itself whenever
    the value is not 8-N-1 — a non-standard config must never be hidden from the person who set
    it, and a profile carrying one re-opens it. The auto-open is deliberately one-way: returning a
    field to its default doesn't collapse the section out from under someone mid-edit. Note
    `display: flex` on a `<summary>` drops the UA triangle in WebKit and Blink, so the caret is
    drawn in CSS.
  - **Settings has one checkbox treatment** (`.settings-checkbox`, label-left/control-right), and
    Auto-reconnect moved out of Appearance into the connection defaults — it is a connection
    default (gh #183) and it used to sit between Theme mode and the two theme pickers, splitting
    the one group in that dialog that most needs to read as a group.
  - **The a11y gate is the regression test.** `select-name` and `label` are *deliberately absent*
    from `DEFERRED` in `e2e/specs/a11y.e2e.ts`; re-adding an entry to turn a red build green would
    undo the issue. `label-title-only` remains, pointing at gh #239, which relabels the two
    toolbar selects as part of moving them into the overflow.
- **Chrome contrast is gated too (gh #273).** `themeTokens.test.ts` used to measure only the 16
  ANSI terminal colours, so the app's own text was never checked and eleven elements sat under the
  4.5:1 floor. It now also measures every text foreground against every surface, the status bar's
  foreground against its blue, and that the foreground ramp stays monotonic — a "fix" that lifted
  `--fg-faint` past `--fg-muted` would otherwise swap two de-emphasis levels silently.
  - **`--fg-disabled` is for inactive controls only.** WCAG 1.4.3 exempts those, and nothing else;
    it was carrying every hint and empty state in the app, which is what put the eleven under the
    floor. Seventeen of its eighteen uses moved to `--fg-faint` (lifted to `#9b9b9b` / `#646464`,
    the smallest change that clears every surface). A test asserts no non-`:disabled` rule uses it,
    because a token below the floor is only defensible while nothing readable depends on it.
  - **No `opacity` on the status bar.** That is the failure a token audit cannot see — the
    composited colour exists only at paint time. White on `--accent-blue` clears 4.5:1 by 0.01, so
    every alpha below 1 fails: 0.85 measured 3.69:1, 0.5 measured 2.22:1. Both distinctions it was
    carrying already had a non-colour cue (the ●/○/◐ connection glyph, italics for a stale port),
    and the modem LEDs now use filled-vs-hollow with a white ring — their dots were 2.2–2.4:1,
    under the 3:1 floor for a non-text indicator, so neither half of that control was legible.
  - **`--status-fg` exists because the bar is blue in both themes.** It used to inherit
    `--fg-bright`, which is `#000` in the light theme: black on blue, 3.33:1.
  - `relativeLuminance` now expands 3-digit hex. It sliced in pairs, so `#fff` gave a NaN that
    silently passed every comparison — invisible while only the long-form ANSI palette used it.
- **Settings persistence:** `update_settings` replaces the *whole* `AppSettings` struct, so every writer has to send the full object back. `src/settingsSync.ts` holds one process-wide cache of the last-known struct plus the two write paths — `persistSettings(patch)` (immediate, for discrete actions like font size) and `persistSettingsDebounced(patch)` (coalesced, for togglable UI state). Never call `invoke("update_settings")` with a struct assembled from a hook-local cache; that is how one hook's write clobbers another's field (gh #193). New persisted UI state: seed it in the owning hook's mount effect, re-apply it from `App.handleSettingsChanged` (so Reset to Defaults reaches it), and write it back from an effect on the state — not from each call site — so toolbar buttons and keybindings are covered by one path. `usePanelVisibility` is the worked example.
- **Form elements:** must set an explicit background (`var(--control)`) — browser defaults render white, which is wrong in dark mode.
- **Icons:** Use Phosphor Icons (`@phosphor-icons/react`), never SF Symbols
- **Line endings:** Configurable (Raw / CR→CRLF / CR→LF / LF→CRLF) — default CR→CRLF for most embedded devices
- **File transfer (XMODEM/YMODEM/ZMODEM):** Wired end-to-end (gh #117). Rust engines in `src-tauri/src/transfer/{xmodem,ymodem,zmodem}.rs` are driven by the `transfer_start` command (protocol + send/receive + path) on a background thread; `transfer_cancel` aborts via a shared `AtomicBool`. While a transfer runs, the session's background reader diverts RX into the per-session `SessionEntry.transfer_rx_buffer` (the engine owns the byte stream; terminal/hex/decoder feed is suppressed). Progress is pushed as `transfer-progress` events consumed by `TransferProgress.tsx`; the start flow is `TransferDialog.tsx` (opened from the serial toolbar "Transfer" button). Send picks a file; receive picks a destination folder (XMODEM has no embedded name → `xmodem-received.bin`). XMODEM defaults to CRC mode.
- **Layout reference:** see `screenshots/Binate_swift.png` — terminal on left, hex+decoder side-by-side on right, script panel spanning bottom
- **Per-session socket = the real session (gh #222).** `SessionEntry` holds its port, hex store, decoder engine and logger behind `Arc<Mutex<…>>` (`SessionBackend::Serial(SharedSerial)`), and `build_script_deps` hands those *same* handles to the session's `ScriptServer`. Before #222 the app built the server on fresh placeholders, so every socket command against a GUI session answered about nothing — `send` → "No serial connection", `session_info` → `connected:false`, `hex_dump` → empty, `subscribe` → silent. If you add per-session state that a socket command reads, share the handle; don't construct a second one. Two consequences worth remembering: auto-reconnect swaps the reopened port *into* the shared slot (replacing the backend would strand socket clients on the dead port), and `make_reader_callback` dispatches RX to `deps.rx_observers` **outside** the sessions lock so a slow socket reader can't stall every session's RX path.
- **External sessions (gh #186).** Sessions living in *other* processes — a `binate direct` started while the app was down or with `--standalone` — are found by `discover_external_sessions` (`src-tauri/src/discovery.rs`), which probes every `/tmp/binate-<uuid>.sock` the app doesn't own and reaps files confirmed to have no listener. The frontend sweeps every 5 s and on window focus, and merges the result via `utils/externalSessions.ts`. They are a **different class of row**: read-only, badged, no close button, no serial toolbar/status bar, and `ExternalSessionPane` instead of a terminal — the app doesn't own the port, so quitting it must leave the session running. Two rules that are easy to break: probe with **`ping`**, never `session_info` (a probe must not count as a driving client, or the gh #182 indicator stays lit forever — `attached_clients` is now marked lazily, on the first non-`ping` command), and reap **only** on "nothing is listening"; a timeout means busy/paused/wedged, which is reported as `unresponsive`, never deleted.
- **Busy ports name their holder (gh #219).** Serial ports are exclusive, so the second opener gets `EBUSY` — accurate and useless, because it doesn't say *who*. `discovery::explain_open_failure` (used by the app's create path and `binate direct`) recognises a busy-port error, sweeps the live session sockets for one reporting that port, and names it with a pid. The advice matches the holder: a headless session gets `Stop it (kill <pid>)`, a GUI-owned one gets `binate sessions close <id>` — telling someone to close a headless session in the app would send them somewhere it doesn't exist. When nothing Binate knows about holds it, saying *that* is the answer: the culprit is another program. Non-busy errors pass through untouched; inventing a holder for "no such device" would be worse than the raw errno.
- **Following an external session (gh #226).** `ExternalSessionPane` streams live RX + hex from the far side via `external_follow_start` / `external_follow_stop` (`src-tauri/src/external_follow.rs`), which holds one subscription per followed session and forwards `external-rx` / `external-hex` / `external-follow-ended` to the frontend. Unlike a discovery `ping`, a **subscriber counts as a driving client** on the other process — so the pane says so ("Live — attached as a client of this session"), and `useExternalFollow` attaches only while an external session is selected *and* the window is visible, detaching on unmount, hide, or session change. Buffers are bounded (20k chars of RX, 500 hex rows); an unbounded monitor on a chatty device is a memory leak with a UI.
- **Taking control of an external session (gh #220).** The pane is read-only until the user clicks *Take control*; then `external_session_send` / `external_session_break` / `external_session_shutdown` (`src-tauri/src/external_control.rs`) drive the far side, one command per connection, returning **the owner's own error text** unedited. Every one refuses a session this app owns (`ensure_external`) — those have their own paths that keep the local hex store and status bar in step. Two guards: writing into a session whose `session_info`/`ping` reports `run_active` takes a second, explicit click, and *ending* a session is a separate confirm-gated action wired to the new `shutdown` socket command. `shutdown` is the graceful counterpart to killing a pid — `binate direct` clears the same flag Ctrl-C does, the app closes the session in its registry (`close_session_in_registry`) — and it is deliberately **not** pause-exempt, because a paused run is holding the session on purpose.
- **Who touched a session (gh #221).** `activity.rs` holds a per-session **roster** (`client_hello` names a connection; anonymous ones stay `client <n>` rather than being rejected, because third-party scripts predate the protocol) and a bounded **activity ring** (500 entries) recording attach/detach plus every *write* command. Reads are excluded by `describe_command` — a discovery sweep every 5 s would bury the writes that matter. `session_info`/`ping` now carry `client_list`, and `activity_log` returns the ring; both are **probe commands** (`is_probe_command`), so polling them never marks the caller as a driving client. The CLI, the MCP and the Python client all introduce themselves; the app renders the roster and log in `ExternalSessionPane` via `external_session_activity`.
- **Activity panel + global feed (gh #230).** gh #221 recorded the log and emitted
  `session-activity`, but only `ExternalSessionPane` rendered it — visible for sessions another
  *process* owned, invisible for the ones this app drives. `ActivityPanel` closes that, in the
  right-panels row alongside hex and decoder, with `session_activity` (one session) and
  `all_sessions_activity` (one interleaved timeline, tagged by session) as Tauri commands.
  - **Only serial sessions have an activity log.** `script_deps` — which owns the `ActivityLog`
    handle — is built in `create_serial_session_impl` and not in `create_shell_session_impl`, so
    the toolbar button gates on `isSerialSession`, not `hasTerminal`. Widening that gate would
    show a panel that can only ever report "Session has no activity log".
  - **Backfill, then live.** The panel reads the ring on open and on scope change, *then* follows
    `session-activity`. A feed built from events alone starts empty and silently loses everything
    from before the panel was opened; the ring is 500 entries that predate it.
  - The **global feed is assembled by the backend**, not by accumulating events in the frontend —
    only the backend can see every session's ring at once, and it sorts by timestamp so the rows
    interleave rather than staying grouped by session.
  - **Export sends the visible rows** rather than re-reading, because the panel may be scoped to
    one session or to all of them and the visible list is what the user means to save. The log is
    in-memory and dies with the session, so "save before it's gone" is the persistence story.
    `save_activity_report` writes the same plain-text + HTML pair as the other log views, with UTC
    timestamps — an exported file gets shared, and a bare local time with no offset is ambiguous
    off this machine.
  - The **hex+decoder splitter is kept for exactly that pair**; once Activity joins, the three
    panes share the row evenly. Three-way splitter combinatorics buy little, and leaving the
    two-pane arrangement untouched is what keeps every existing visual baseline valid.
- **E2E socket isolation (gh #262).** Socket addresses are a *machine-global* namespace, so a Binate under test discovers gh #186 external sessions belonging to every other Binate on the host — another agent's e2e run, a dev's app, a stray `binate direct`. Each adds a sessions-pane row, which breaks every visual baseline containing the sidebar. Measured: one stray `binate direct` failed **9 of 9** visual screens at 2.4–2.9% mismatch. `ipc.rs::socket_dir()` reads `BINATE_SOCKET_DIR` (default `/tmp`, so production is untouched) and `scripts/e2e.sh` points it at the per-run state dir alongside the XDG isolation. Two things to keep in mind: `socket_path()` and `enumerate_session_ids()` must read the *same* directory or discovery scans one place while sessions bind in another; and the address is capped at ~108 bytes (`sun_path`) with `/binate-<uuid>.sock` spending 55, so the dir must stay short — `e2e.sh` fails loudly rather than letting it surface as an opaque bind error. Windows named pipes have no directory, so the variable is a documented no-op there.
- **Browser dev mode (gh #246).** `npm run dev` runs the UI in an ordinary browser with hot reload and **no Rust build** — `src/devMocks.ts` installs a mock IPC transport (`mockIPC` with `shouldMockEvents`, so `listen()` works too) when the page loads outside Tauri. Pick a starting state with `?fixture=empty|fresh|serial|external|modbus`, and drive it from the console via `window.binateMock` (`.rx()`, `.chatter()`, `.use()`, `.emit()`). Two guards keep it out of releases: the import is dynamic behind `import.meta.env.DEV` (folded to `false` in a production build, so the module is dropped) and `__TAURI_INTERNALS__` is checked, so `tauri dev` still talks to Rust. It is a **layout loop, not a backend simulator** — anything depending on real serial timing, and all visual-baseline work, still goes through the `tauri-driver` e2e suite, which renders in WebKitGTK rather than Firefox. Only a fraction of the ~85 `invoke` commands are implemented; an unhandled one warns once and returns `[]`/`null`. Full guide: [docs/BrowserDevMode.md](docs/BrowserDevMode.md)
- **Linting (gh #248).** `npm run lint` = ESLint + Stylelint, gating in CI. Deliberately a *chosen* rule set, not a stock preset: a preset dropped on an existing codebase produces hundreds of findings, gets bulk-disabled, and then gates nothing. **Errors gate; warnings don't.** Errors are the bug-shaped rules (`no-unused-vars`, `rules-of-hooks`, `no-unused-expressions`); `exhaustive-deps`, `no-explicit-any` and all of `jsx-a11y` are warnings, because there are 37 pre-existing a11y violations whose fix is real UI work, and burying that inside "add a linter" would hide it. Two traps if you touch `eslint.config.mjs`: a recommended rule set turns some rules deliberately **off**, so re-severitying it must preserve state and options (`downgrade()` — mapping every key to `"warn"` silently switched rules *on* and took the report from 96 problems to 215); and the e2e specs carry 18 `eslint-disable no-console` directives written for a linter that never existed, so `reportUnusedDisableDirectives` is off for `e2e/**` rather than deleting comments that become correct the moment anyone enables the rule. **Stylelint enforces the token rule** — raw hex in a colour property is an error, while token *definitions* pass automatically because `--x: #fff` is a custom property and the rule keys on real colour properties. Prettier is deliberately absent: most churn, least behavioural benefit, and it would destroy `git blame` for the frontend.
- **Accessibility is gated (gh #245).** `e2e/specs/a11y.e2e.ts` runs axe-core over home, the connection dialog, the Modbus panel, Settings and a connected session, failing on **serious/critical** violations; moderate ones are printed, not gated. Two things about its shape are deliberate. It needs `AxeBuilder.setLegacyMode(true)` — the default path switches WebDriver contexts to walk frames, which tauri-driver's wry target can't do ("All window handles were removed…"); the app has no iframes so nothing is lost. And it audits every screen in `before()`, recording results, then asserts per screen — auditing inside each `it` meant one failing assertion aborted that test before its cleanup, leaving a dialog open so every later screen failed on navigation rather than on anything it found. Known violations live in the spec's `DEFERRED` map, each naming the issue that will fix it (gh #272 form-control names, gh #273 contrast); **deleting an entry is how those issues close**. Axe is the floor, not the ceiling — it cannot tell you a splitter has no keyboard resize (gh #238), which is why that test sits beside it, skipped until the fix lands. Note e2e specs own virtual serial ports by index (`BINATE_E2E_PORTS`): 0/1/2 debug+scripting, 3 visual, 4 a11y. Ports are exclusive, so reusing an index makes the other spec's connect fail outright.
- **Repo hygiene is gated (gh #283).** `node scripts/check-tracked-files.mjs` runs in the Linux
  Tauri job and fails if anything generated is tracked (`node_modules`, `target`, `dist`, `.venv`,
  `__pycache__`) or if a tracked symlink points at an **absolute** path. Both rules come from one
  incident: `binate-ui/node_modules` was committed as a symlink to
  `/home/user/Binate/binate-ui/node_modules` and survived six merges, because agents work in
  worktrees and link the primary checkout's dependency tree, `.gitignore` said `node_modules/`
  *with a trailing slash* (which matches a directory, not a symlink), and the self-hosted runners
  **are** the machine that path resolves on. Note `.gitignore` never untracks an existing file —
  when a fix like that lands after the file is in the index it does nothing, which is why the
  guard checks the index rather than the working tree.
- **Device scenarios (gh #281).** `binate-ui/scenarios/*.scn` are recorded device traffic — NMEA with real checksums, AT with URCs and an ERROR, Modbus RTU with valid CRC16, and plain chatty logging. Play one into a virtual port (`e2e/virtual-serial.py <link> --scenario scenarios/nmea.scn`) or into the browser dev mode (`binateMock.play("nmea")`). They exist because **every pane that renders device output was previously designed against an empty screen**: the browser mock sent one fixed line, a pty never spoke on its own, and the Modbus simulator only answers requests. Three things to keep in mind: the `.scn` files are **generated** by `scripts/gen-scenarios.py` (which computes the checksums) and committed, so both runtimes just replay a file and cannot disagree about what NMEA looks like — edit the script, not the output; the format's five directives are parsed twice (TS in `devMocks.ts`, Python in `virtual-serial.py`) and `scenarios.test.ts` pins both plus re-derives every checksum; and `virtual-serial.py` now puts **both pty ends in raw mode**, because a default pty's `ICRNL` rewrites `0x0D` to `0x0A` and would corrupt any binary frame whose CRC contains one. Full guide: [binate-ui/scenarios/README.md](binate-ui/scenarios/README.md)
- **Cross-platform:** builds on macOS, Linux, and **Windows**. Local IPC is abstracted in `src-tauri/src/ipc.rs` (Unix-domain sockets on Unix, named pipes via the `interprocess` crate on Windows) — never import `std::os::unix::net` directly. Windows build/test guide + gotchas: [docs/WindowsBuildSetup.md](docs/WindowsBuildSetup.md)
- See [docs/TauriMigration.md](docs/TauriMigration.md) for full migration plan

## Workflow — Issue → Branch → PR

**Every non-trivial change starts as a GitHub issue and ends as a pull request.** The issue is
where the context lives: the problem statement, the investigation notes, the decisions made, and
the links to anything that informed them. Commit messages and PR descriptions reference the issue
number so the trail survives long after the conversation is gone.

### 1. Open the issue first — before writing code

```bash
# gh's active account sometimes flips away from gchen19 and every API call 404s.
gh auth status || gh auth switch --user gchen19

gh issue create \
  --title "fix(mcp): stale socket makes every tool call hang for 10s" \
  --body "$(cat <<'EOF'
## Problem
What's broken / what's missing, with a concrete repro or the user-visible symptom.

## Context
Relevant files, prior issues/PRs, why the obvious fix doesn't work.

## Proposed approach
Bullet the plan. Enough that someone else could pick it up.

## Acceptance criteria
- [ ] Observable behavior that proves it's done
- [ ] Tests added/updated (say which suite — `swift test`, `cargo test`, `BinateCLITests`)
EOF
)"
```

**Keep the issue updated as work proceeds.** When investigation turns up something surprising, a
plan changes, or an approach is abandoned — `gh issue comment <n> --body "..."`. A dead end
recorded in the issue is worth more than a clean history that hides it. Do this *during* the work,
not as a write-up at the end.

Skip the issue only for trivia: typo fixes, comment wording, a one-line doc tweak. If it needs a
test, it needs an issue.

### 2. Branch named after the issue

Branch naming is `<type>/<issue-number>-<short-slug>`, matching existing branches
(`feat/117-file-transfer-ui`, `fix/114-apply-settings-live`, `docs/…`, `ci/…`, `chore/…`):

```bash
git worktree add -b fix/164-mcp-stale-socket .claude/worktrees/fix-164-mcp-stale-socket main
cd .claude/worktrees/fix-164-mcp-stale-socket
```

Never commit directly to `main` — branch first, always (see [Parallel Work — Git
Worktree](#parallel-work--git-worktree) for the worktree rules).

Commit messages use conventional-commit style with the issue number, e.g.
`fix(mcp): map stale-socket ECONNREFUSED to an actionable error (#164)`. Use `Refs #164` in the
body for partial progress; save `Fixes #164` for the commit or PR that actually closes it.

### 3. PR for review when the work is done

Open the PR only after the relevant tests pass locally — say which ones ran in the PR body.

```bash
git push -u origin fix/164-mcp-stale-socket
gh pr create --base main --title "fix(mcp): actionable error for stale session sockets (#164)" \
  --body "$(cat <<'EOF'
Fixes #164

## What changed
Short prose, not a file list — the diff already lists the files.

## Why
Link back to the issue's reasoning; note anything you decided differently and why.

## Testing
- `cargo test -p binate` — 558 passed
- Manual: `binate-mcp` against a killed app, error now names the fix

## Risk / follow-ups
Anything deliberately left out, plus the issue number tracking it.
EOF
)"
```

- `Fixes #<n>` / `Closes #<n>` in the PR body so the issue auto-closes on merge.
- One issue per PR where practical. If a PR grows past its issue, file the follow-up issue and
  link it rather than widening the PR silently.
- Leave the PR for the user to review and merge — don't merge your own PR unless asked.
- After merge, clean up the worktree and branch (see below).

## Parallel Work — Git Worktree

**Always use a git worktree** for implementation tasks. This ensures:
1. The user's working tree is never disturbed — they may have uncommitted changes or be working in parallel
2. Agent changes are sandboxed — builds and tests run in isolation without affecting the main codebase
3. Changes can be reviewed and tested before being merged into the main branch

```bash
# Create an isolated worktree for your task
# <branch-name> follows the issue convention above: <type>/<issue-number>-<slug>
git worktree add -b <branch-name> .claude/worktrees/<branch-name> HEAD

# Do all work (edits, xcodegen, builds, tests) inside the worktree
cd .claude/worktrees/<branch-name>

# When done, clean up
cd /Users/user/Binate
git worktree remove .claude/worktrees/<branch-name>
# or: git worktree remove --force .claude/worktrees/<branch-name>
git branch -D <branch-name>   # if branch is no longer needed
```

**Rules:**
- Never modify files directly in `/Users/user/Binate` — always work in the worktree
- Run `xcodegen generate`, `xcodebuild build`, and `xcodebuild test` from inside the worktree
- Copy or merge results back only when the user asks
- The path back to `main` is a PR, not a local merge — push the branch and open a PR (see
  [Workflow — Issue → Branch → PR](#workflow--issue--branch--pr)); only remove the worktree once
  the PR is merged or abandoned

## Build & Run

> **Legacy SwiftUI app.** The steps below build the macOS app that's being sunset —
> useful for local maintenance only. For the actively-developed UI, build the Tauri app
> in `binate-ui/`. To build only the maintained CLI, see [CLI (`binate`)](#cli-binate).

```bash
# Prerequisites: Xcode 16+, xcodegen (brew install xcodegen)

# Generate the Xcode project (run after adding/removing source files)
cd /Users/user/Binate
xcodegen generate

# Build from command line
xcodebuild -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS' build

# Or open in Xcode
open Binate.xcodeproj
```

The built app is at: `~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/Binate.app`

**After every successful build on main**, copy the app to `/Applications/` and reinstall the CLI:
```bash
cp -R ~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/Binate.app /Applications/

# Rebuild and reinstall the CLI binary + completions + man page
./scripts/install-cli.sh

# Rebuild and reinstall the binate-mcp server to its stable path + re-register
# with Claude Code (keeps the MCP off the volatile target/ path — gh #163)
./scripts/install-mcp.sh
```

## Testing

> **What runs in CI now that the SwiftUI app is sunset:**
> - **macOS CI** (`binate-mac` self-hosted runner) builds + tests **only `BinateCLI`** —
>   the `BinateCLITests` suite, which is headless (`TEST_HOST=""`) and opens no window.
> - **Linux CI** (`swift test`, SwiftPM) runs the **`BinateTests`** suite against the
>   shared `Binate/Models/` code, excluding the GUI-only tests (see `Package.swift`
>   `testExcludes`). So the model/decoder coverage still gates every push — just on
>   Linux, not through the macOS app host.
> - The app-hosted `xcodebuild test -scheme Binate` (the full `BinateTests` incl. GUI
>   tests) is **local-only** now — it launches the legacy app, so CI no longer runs it.
> - **`npm run typecheck` gates the Tauri UI** (gh #249) — `tsc` over the app sources
>   *and*, via `tsconfig.test.json`, over `src/__tests__`. Two configs because app code
>   must not compile against Node types (it runs in a webview) while tests legitimately
>   use `node:fs` and `process`. Before this, `tsc` ran only inside `npx tauri build`,
>   whose CI step ends in `|| true`, so no type error failed anything — and the base
>   `tsconfig.json` excluded the test directory outright, so test files were never
>   checked at all. Run it before pushing; `npm run test` does not typecheck.
>
> **Where new tests go:** shared model/decoder tests → `BinateTests/` (covered by Linux
> `swift test` + locally on macOS). CLI-specific tests → `BinateCLITests/` (covered by
> macOS CI).

### Unit Tests (`BinateTests/` — shared models + legacy app)

All shared-model and SwiftUI-app unit tests live in `BinateTests/`. The test target auto-discovers every `.swift` file in that directory.

**Running headless — shared-model tests only, as Linux CI does (works on macOS too):**
```bash
swift test
```

**Running the full suite locally — incl. GUI tests; launches the legacy app:**
```bash
xcodegen generate
xcodebuild test -project Binate.xcodeproj -scheme Binate -destination 'platform=macOS'
```

**When adding shared-model or decoder coverage:**
1. Add unit tests in `BinateTests/` — create a new `<Feature>Tests.swift` file or add to an existing one
2. Run `xcodegen generate` (required if you added/removed any `.swift` files)
3. Verify `swift test` passes with 0 failures (this is what Linux CI gates on); if the change touches GUI code, also run the `xcodebuild test` suite locally

**Writing tests — patterns used in this codebase:**
- Import with `@testable import Binate` to access internal types
- For stores that persist to disk (`ProfileStore`, `MacroStore`), use `init(fileURL:)` with a temp directory so tests don't touch real data
- For `TerminalAppearance`, use `init(defaults:)` with a throwaway `UserDefaults(suiteName:)` to avoid polluting real preferences
- For `HexDataStore`, call `flushPending()` directly instead of relying on timers
- Use `setUp()`/`tearDown()` to create and clean up temp directories
- Async tests (e.g., `runMacro`) use `@MainActor` and `Task.sleep` for timing

**Existing test files:**
| File | Covers |
|------|--------|
| `XmodemTransferTests.swift` | XMODEM checksum, block splitting, protocol loopback, error handling |
| `SerialPortConfigTests.swift` | DataBits/StopBits/Parity enums, FlowControl legacy accessors, defaults |
| `SessionConfigTests.swift` | SSH/Shell processInfo, ConnectionType systemImage |
| `SessionStoreTests.swift` | add/remove sessions, selection behavior |
| `HexLineTests.swift` | HexLine formatting, HexDataStore buffering/counters/flush, multi-observer registration/removal |
| `SessionLoggerTests.swift` | Raw/timestamped logging, buffering, 16KB safety flush, large files |
| `ConnectionProfileTests.swift` | toSessionConfig, from() round-trip, ProfileStore CRUD, persistence |
| `MacroTests.swift` | MacroStore CRUD, shortcut conflicts, persistence, runMacro escapes |
| `TerminalAppearanceTests.swift` | LineEnding bytes, themes, applyTheme |
| `SerialConnectionTests.swift` | PTY-based connect/disconnect, send/receive, byte counters, disconnect detection, config, modem signals |
| `ATCommandDecoderTests.swift` | AT command detection, OK/ERROR/URC classification, buffering, ANSI colorize |
| `NMEADecoderTests.swift` | Sentence parsing, checksum validation/failure, buffering, field names |
| `FrameDecoderTests.swift` | Frame detection, length field parsing, XOR/Sum8 checksum, incomplete frames |
| `JSONPluginDecoderTests.swift` | Regex/hex pattern matching, direction filtering, ANSI colorize, invalid regex |
| `DecoderEngineTests.swift` | Multi-decoder processing, ANSI injection toggle, pause/clear, message trimming, multi-observer registration/removal |
| `ModbusDecoderTests.swift` | CRC16/LRC computation, FC name lookup, RTU framing/CRC validation, ASCII framing/LRC validation, PDU field parsing, request/response heuristics |
| `ScriptBridgeTests.swift` | ScriptReceiveBuffer (feed/get/clear/waitFor literal+regex/timeout/partial data), ScriptServer (socket lifecycle/client connect/JSON commands/pause-resume-step/logging/subscribe-unsubscribe/event push), ScriptEngine (launch/stop/stdout capture/pause pass-through) |
| `RouterEngineTests.swift` | PTY-based bidirectional forwarding, state machine transitions, pause suppression, byte counters, config mismatch alerts, disconnect detection, emergency stop, traffic store integration |
| `RouterTrafficStoreTests.swift` | Append/retrieve entries, byte counters, ring buffer eviction, pause, clear, same-direction coalescing, TrafficEntry hex/ASCII formatting |
| `CompanionLoggerTests.swift` | File lifecycle, formatting (decoder/hex/traffic plain+HTML), companion URL, HTML header/footer, CSS class mapping, LogPalette integration, HTML escaping, multi-observer dictionary API |
| `ProtocolDictionaryDecoderTests.swift` | Codable round-trip, legacy AT migration, AT/NMEA/HL7/custom protocol decoding, bitfields, sequential extraction, field encodings (varint/zigzag/float/utf8), framing (newline/startEnd/byteFlag/lengthField), byte stuffing, direction filtering, ANSI injection, DecoderStore integration |

### Quick Smoke Test (no hardware needed)
1. Build and run the app
2. Click "New Connection" → select "Local Shell" → Connect
3. Verify the terminal renders and accepts input (type `ls`, `echo hello`)
4. Open a second Local Shell session — verify sidebar switching works
5. Right-click a session → Close — verify it's removed

### Serial Port Testing
**With real hardware** (USB-to-serial adapter, Arduino, ESP32, etc.):
1. Plug in a USB serial device
2. Click "New Connection" → Serial tab
3. Verify the device appears in the Port dropdown (e.g., `/dev/cu.usbserial-*`)
4. Select baud rate (match your device), click Connect
5. Type and verify data is sent/received

**Loopback test** (TX→RX jumper wire on a USB-to-serial adapter):
1. Connect TX pin to RX pin on the adapter
2. Open a serial connection at 115200 baud
3. Type characters — they should echo back immediately

**Without hardware** — use `socat` to create a virtual serial pair:
```bash
brew install socat
socat -d -d pty,raw,echo=0 pty,raw,echo=0
# Note the two /dev/ttys.* paths printed
# Connect Binate to one, use `screen` or `minicom` on the other
```

### SSH Testing
1. Click "New Connection" → SSH tab
2. Enter `localhost` / your username / port 22
3. Click Connect — verify SSH session works
4. Test with a remote host if available

## Architecture

```
Binate/
├── BinateApp.swift              # @main app entry point, macro + router command menus
├── Binate.entitlements          # Sandbox disabled (needs /dev access)
├── Models/
│   ├── Session.swift             # ConnectionType enum (.serial/.ssh/.shell/.router), SessionConfig struct
│   ├── SessionStore.swift        # Observable session list management
│   ├── SerialPortManager.swift   # /dev scanner for serial devices
│   ├── SerialConnection.swift    # Direct POSIX termios serial I/O
│   ├── ConnectionProfile.swift   # Saved connection profiles + ProfileStore
│   ├── TerminalAppearance.swift  # Appearance + terminal settings (singleton)
│   ├── SSHKeyManager.swift       # SSH key scanning, generation, import
│   ├── Macro.swift               # Macro model, MacroStore, FocusedValue
│   ├── XmodemTransfer.swift      # XMODEM send/receive protocol engine
│   ├── ProtocolDecoder.swift     # Core protocol types: ProtocolDecoderType, DecodedMessage, ANSIHighlight
│   ├── ATCommandDecoder.swift    # AT command/response decoder with ANSI injection
│   ├── NMEADecoder.swift         # NMEA 0183 GPS sentence decoder with checksum validation
│   ├── FrameDecoder.swift        # Configurable binary frame decoder (start bytes, length, checksum)
│   ├── JSONPluginDecoder.swift   # User-extensible JSON rule-based decoder (regex + hex patterns)
│   ├── ProtocolDictionaryDecoder.swift # Protocol-agnostic dictionary decoder (JSON schema-driven, multi-framing, bitfields, sequential extraction)
│   ├── ModbusPDU.swift            # Shared Modbus utilities (CRC16, LRC, FC names, PDU parsing)
│   ├── ModbusRTUDecoder.swift    # Modbus RTU binary frame decoder with CRC16 validation
│   ├── ModbusASCIIDecoder.swift  # Modbus ASCII text frame decoder with LRC validation
│   ├── DecoderStore.swift        # Decoder registry, config persistence, JSON plugin loading
│   ├── DecoderEngine.swift       # Per-session decoder engine (routes data, ANSI injection, message cap, multi-observer)
│   ├── RouterConfig.swift        # Router session config (portA/B, serial configs, autoStart)
│   ├── RouterEngine.swift        # Bidirectional forwarding engine (state machine, throttling, feedback loop detection)
│   ├── RouterTrafficStore.swift  # Traffic entry ring buffer with batched flushing and coalescing
│   ├── LogPalette.swift          # Centralized color palette (ColorDef → SwiftUI Color + HTML hex) for all log views
│   ├── CompanionLogger.swift     # Companion log file writer (plain text + HTML with colors from LogPalette)
│   ├── HexDataStore.swift        # HexDirection, HexLine, HexDataStore (multi-observer, extracted from HexView for CLI sharing)
│   ├── ScriptReceiveBuffer.swift # Accumulates serial RX data for scripting waitFor pattern matching
│   ├── ScriptServer.swift        # Unix domain socket server, JSON command dispatch, pause gate, subscribe/unsubscribe streaming
│   └── ScriptEngine.swift        # Python process lifecycle (launch, pause, resume, step, stop)
└── Views/
    ├── AboutView.swift            # About Binate window (version, copyright, website link)
    ├── ContentView.swift         # NavigationSplitView (sidebar + detail), routes .router to RouterContainerView
    ├── ConnectionSheet.swift     # New connection dialog (serial/SSH/shell/router)
    ├── SettingsView.swift        # Preferences: appearance, terminal, SSH tabs
    ├── TerminalWrapper.swift     # SwiftTerm wrapper for SSH/Shell (process-based)
    ├── SerialTerminalView.swift  # SwiftTerm wrapper for Serial (direct I/O)
    ├── SessionContainerView.swift # Serial session container with toolbar
    ├── ProcessSessionContainerView.swift # SSH/Shell container with macros
    ├── MacroEditorView.swift     # Create/edit macro sheet
    ├── MacroListView.swift       # Macro list popover with run/edit/delete
    ├── XmodemProgressView.swift  # XMODEM transfer progress overlay
    ├── DecoderView.swift         # Protocol decoder pane (parallel to hex view)
    ├── DecoderSettingsView.swift  # Per-session decoder enable/disable popover
    ├── FrameFormatEditorView.swift # Frame format create/edit sheet
    ├── ScriptOutputView.swift    # Script log panel (pass/fail, stdout/stderr, state)
    ├── RouterContainerView.swift  # Router session container (toolbar, alert banner, dual status bars)
    ├── RouterTrafficLogView.swift # Traffic sniffer log (hex+ASCII, direction filter, search, export)
    └── RouterConnectionFields.swift # Side-by-side serial config for router tab in ConnectionSheet
BinateCLI/
├── EntryPoint.swift              # @main CLI entry point
├── BinateCLI.swift              # ParsableCommand root, GlobalOptions, subcommand registry
├── CLIConfig.swift               # Persistent CLI config (~/.config/binate/cli.json) with load/save
├── SocketClient.swift            # Unix domain socket client for JSON command/response (one-shot)
├── StreamingSocketClient.swift   # Persistent socket client for streaming events (DispatchSource read loop, line-buffered JSON)
├── OutputFormatter.swift         # JSON/text output formatting, validateResponse helper
├── HeadlessSession.swift         # Headless serial session wiring (no SwiftUI) — connects SerialConnection, HexDataStore, DecoderEngine, ScriptServer
└── Commands/
    ├── DirectCommand.swift       # `binate direct <port>` — headless serial session (interactive/background)
    ├── FollowCommand.swift       # `binate follow` — stream live hex/decoder/rx data (like tail -f)
    ├── CLISettingsCommand.swift  # `binate settings` — show/set/reset/path for CLI config
    ├── SessionsCommand.swift     # list/create/close/select sessions
    ├── PortsCommand.swift        # list available serial ports
    ├── ProfilesCommand.swift     # list/connect/delete profiles
    ├── SendCommand.swift         # send text/hex data
    ├── ReceiveCommand.swift      # wait_for pattern matching, --follow streaming
    ├── BufferCommand.swift       # get/clear receive buffer
    ├── ModemCommand.swift        # modem signals (DTR/RTS/CTS/DSR/DCD)
    ├── BreakCommand.swift        # send break signal
    ├── StatusCommand.swift       # app status
    ├── HexCommand.swift          # hex dump/clear, --follow streaming
    ├── DecodersCommand.swift     # decoder list/enable/disable/messages, --follow streaming
    ├── LogCommand.swift          # start/stop session logging
    ├── ConfigCommand.swift       # get/update serial config
    └── InfoCommand.swift         # session info
```

**Key design decisions:**
- Serial uses direct POSIX termios I/O (not `screen` wrapper) for raw byte access
- SSH/Shell use SwiftTerm's `LocalProcessTerminalView` which manages child processes
- Serial uses SwiftTerm's `TerminalView` + `SerialConnection` for VT100 emulation over raw serial
- Build system: `xcodegen` generates `.xcodeproj` from `project.yml`
- Protocol decoders are per-session; ANSI injection only affects terminal feed, logger/hex always get original bytes
- Scripting bridge uses non-exclusive `dataObservers` (not `dataInterceptor`) so scripts see data alongside terminal/hex/logging
- Script sends dispatched to `@MainActor` because `SerialConnection.bytesSent` is `@Published`
- XMODEM and scripting are mutually exclusive (XMODEM uses `dataInterceptor` which bypasses observers)
- Router uses `onDataReceived` on two `SerialConnection` instances for bidirectional forwarding (no terminal view)
- Router is serial-to-serial only (V1); SSH/Shell lack receive data callbacks needed for forwarding
- CLI shares `Binate/Models/` via `project.yml` source entries (not a framework); `FocusedValues.swift` and `TerminalAppearance.swift` are excluded (GUI-only)
- `#if BINATE_GUI` compilation condition guards SwiftUI `Color` usage in shared model files (`LogPalette`, `ProtocolDecoder`, `RouterTrafficStore`, `XmodemTransfer`); app/test targets define `BINATE_GUI`, CLI does not
- `HeadlessSession` mirrors `SessionContainerView.onAppear` wiring without SwiftUI — connects SerialConnection → HexDataStore + DecoderEngine + ScriptReceiveBuffer + ScriptServer
- `DirectCommand` interactive mode uses `cfmakeraw` on stdin + `DispatchSource.makeReadSource` for non-blocking stdin; traps SIGINT for clean shutdown
- Observer callbacks (`HexDataStore.linesFlushedObservers`, `DecoderEngine.messagesDecodedObservers`) use `[UUID: callback]` dictionaries to support multiple simultaneous observers (companion loggers + streaming)
- ScriptServer subscribe/unsubscribe protocol pushes newline-delimited JSON events through the same socket alongside normal command responses; events have `"event"` key, responses have `"ok"` key
- `StreamingSocketClient` keeps socket open with `DispatchSource.makeReadSource` for non-blocking reads; line-buffered JSON parsing handles partial reads; routes events vs responses via separate callbacks
- `CLIConfig` provides persistent defaults (`~/.config/binate/cli.json`); `GlobalOptions.effective*` computed properties merge CLI flags with config file fallbacks
- `DirectCommand` uses `ParityOption`/`StopBitsOption` enums (`CaseIterable, ExpressibleByArgument`) for automatic shell completion of valid values

## CLI (`binate`)

**Keep this section updated whenever CLI commands or features are added.**

The `binate` CLI provides command-line control of serial ports — either by talking to the running Binate GUI app (via Unix domain sockets) or standalone in headless mode.

### Building the CLI

```bash
xcodegen generate
xcodebuild -project Binate.xcodeproj -scheme BinateCLI -destination 'platform=macOS' build
```

The built binary is at: `~/Library/Developer/Xcode/DerivedData/Binate-*/Build/Products/Debug/binate`

### Running CLI Tests

```bash
xcodebuild test -project Binate.xcodeproj -scheme BinateCLI -destination 'platform=macOS'
```

**CLI test files** (in `BinateCLITests/`):
| File | Covers |
|------|--------|
| `CommandTests.swift` | Argument parsing for all commands (sessions, ports, send, hex, config, direct, follow, settings, script run/batch, --follow flags, parity/stopBits enums, escape sequences, ScriptRunner execution/batch/stop-on-failure) |
| `CLIConfigTests.swift` | Config load/save round-trip, missing/corrupted file defaults, partial config, coding keys, effective value fallback |
| `SocketClientTests.swift` | Socket client encoding/availability |
| `StreamingSocketClientTests.swift` | Connect/receive events, event vs response routing, disconnect handling, partial line buffering |
| `HeadlessSessionTests.swift` | PTY-based headless session wiring — data flow to hex/decoder/buffer, ScriptServer lifecycle, send/receive, logging callbacks, clean shutdown |

### Commands

Two modes of operation:

**App-connected commands** — require the Binate GUI app to be running:

| Command | Description |
|---------|-------------|
| `binate sessions list\|create\|close\|select` | Manage GUI sessions |
| `binate ports` | List available serial ports |
| `binate profiles list\|connect\|delete` | Manage connection profiles |
| `binate send <text> [--hex]` | Send data to active session |
| `binate receive [--wait-for P] [--timeout N] [--follow]` | Wait for pattern match or stream raw RX data |
| `binate buffer get\|clear` | Receive buffer operations |
| `binate modem get\|set` | Read/write modem signals (DTR/RTS/CTS/DSR/DCD) |
| `binate break` | Send break signal |
| `binate status` | App status |
| `binate hex dump [--follow]\|clear` | Hex view data (snapshot or live stream) |
| `binate decoders list\|enable\|disable\|messages [--follow]` | Protocol decoder control |
| `binate follow [--hex] [--decoder] [--rx]` | Stream live data (all channels by default) |
| `binate log start\|stop` | Session logging |
| `binate config get\|update` | Serial port configuration |
| `binate info` | Session info |
| `binate script run <file.py>` | Run a Python test script against active session |
| `binate script batch <files...> [--no-stop-on-failure] [--delay N]` | Run multiple scripts sequentially with pass/fail tracking |

**Headless / delegated mode** — works with or without the GUI:

> **The app is the hub (gh #218).** `binate direct` probes `/tmp/binate-app.sock` first
> (~500 ms). If the app answers, the session is created **in the app** via `create_session`
> and this process becomes a stdio proxy — so it lands in the sidebar through the gh #178
> hydrate path, reports `host: "gui"`, and the app owns the port. If the app is down, the
> port is opened in-process exactly as before (`host: "direct"` + pid, gh #172). Exiting
> closes a delegated session unless `--keep`; `--standalone` forces the in-process path.
> Creation failures are **not** silently retried standalone — serial ports are exclusive
> (`serialport-rs` sets `TIOCEXCL`), so a fallback would just hit `EBUSY` and bury the app's
> actual error. Note for PTY-based testing: `TIOCEXCL` clears only on the *last* close of the
> tty, and `socat` keeps the slave open — so after a Binate process exits, further opens keep
> failing `EBUSY` until the pty pair is recreated (gh #219).

| Command | Description |
|---------|-------------|
| `binate direct <port> [--baud N] [--background] [--reconnect] [--reconnect-timeout N] [--standalone] [--keep]` | Open a serial session from the CLI — **delegated to the running app when one is up** (gh #218), in-process otherwise |

**Local commands** — no app or serial port required:

| Command | Description |
|---------|-------------|
| `binate settings show\|set\|reset\|path` | Manage CLI configuration file |

All app-connected commands support `--session <id>` (defaults to active session) and `--json` for machine-readable output. CLI defaults can be set via `binate settings` (stored in `~/.config/binate/cli.json`).

### Source Sharing

The CLI target shares `Binate/Models/` via `project.yml` source entries. Two files are excluded (`FocusedValues.swift`, `TerminalAppearance.swift`) because they depend on AppKit/SwiftUI singletons. SwiftUI-only code in shared files is guarded with `#if BINATE_GUI`.

**Entry point — Xcode vs SwiftPM.** The two build systems package the CLI differently, so `BinateCLI/EntryPoint.swift` (the `@main`) guards its `import Binate` with `#if BINATE_CLI_SPM`:
- **SwiftPM** (`Package.swift`, used by Linux CI): a `Binate` *library* holds Models + all of `BinateCLI/` except `EntryPoint.swift`; the `binate-cli` executable is just `EntryPoint.swift` and `import Binate`s the library. The `binate-cli` target defines `BINATE_CLI_SPM`, so the import is active.
- **Xcode** (`project.yml`): the `BinateCLI` *tool* target compiles `EntryPoint.swift` in the **same module** as the rest of `BinateCLI/` + `Binate/Models`, so there is no `Binate` module to import — `BINATE_CLI_SPM` is undefined and the import is skipped. (Without the guard, the Xcode CLI build only linked by accident against a stale `Binate.swiftmodule` left in DerivedData by an app build, and broke on a clean runner.)

### Adding a New CLI Command

1. Create `BinateCLI/Commands/<Name>Command.swift`
2. Register it in `BinateCLI.swift` subcommands array
3. Add argument parsing tests in `BinateCLITests/CommandTests.swift`
4. If the command needs a new socket protocol command, add it to `ScriptServer.swift` (per-session) or `AppControlServer.swift` (app-level)
5. **Update this section of CLAUDE.md** with the new command in the table above

### CLI Configuration

Persistent defaults are stored in `~/.config/binate/cli.json` via `CLIConfig`. The `GlobalOptions` extension provides `effective*` computed properties that merge command-line flags with config file values (CLI flags always win).

### Shell Completions & Installation

> **Note:** `scripts/install-cli.sh` installs the **Rust** CLI
> (`binate-ui/src-tauri/src/bin/binate.rs`) — the actively-developed binary that
> `binate` on PATH resolves to and that `binate-mcp` shells out to — **not** the
> legacy Swift `BinateCLI` target described above. The Swift target is still built
> via `xcodebuild -scheme BinateCLI` for its own tests, but is no longer installed.

- Shell completions are generated by the Rust CLI: `binate completions bash|zsh|fish` (the Swift CLI used `binate --generate-completion-script <shell>`)
- `scripts/install-cli.sh` — builds the Rust CLI (Release), installs binary + completions + man page; auto-uses `sudo` only when the target prefix isn't user-writable (default `/usr/local`), and removes the destination first to avoid the macOS stale-code-signature SIGKILL (gh #173). Supports `--prefix "$HOME/.local"`.
- `scripts/uninstall-cli.sh` — removes binary + completions + man page (preserves `~/.config/binate/`)
- `scripts/install-mcp.sh` — builds `binate-mcp` Release, installs to a stable path, registers with Claude Code (gh #163)
- `scripts/uninstall-mcp.sh` — removes the `binate-mcp` binary + Claude Code registration
- `scripts/generate-manpage.sh` — generates roff man page from `--experimental-dump-help` or fallback
- `scripts/test-install.sh` — **tests the two installers** (gh #210), gating in the Linux `Tauri
  (Rust + TypeScript)` job. They're shell, so `cargo test` never sees them, and they carry logic
  that has broken before. Hermetic and ~1 s: each case builds a throwaway project holding the real
  scripts, the real `docs/binate.1` and a **stub** binary, so it never touches this checkout's
  `target/`. A fake `sudo` and a fake `claude` sit first on PATH — the fake sudo makes the
  escalation decision an assertion rather than a guess (and can never block CI on a password
  prompt), and the fake claude records what the MCP registration was pointed at.
  Note the fresh-inode property (gh #173) is checked with a **hard-link witness**, not by
  comparing inode numbers: ext4 hands the just-freed inode straight back, so a correct
  unlink-then-copy is indistinguishable from a broken in-place overwrite by number alone.
- `scripts/stage-release-binaries.sh` — **names the standalone release assets** (gh #142):
  `<name>-<os>-<arch>` for `binate`, `binate-mcp` (and `binate-ui` on Linux), used by the Linux
  and macOS jobs of `release.yml`; Windows does the same inline in PowerShell. The arch comes from
  the Rust host triple (`rustc -vV`), not a literal, so a job that passes `--target` must set
  `RELEASE_ARCH` (the gh #143 seam). A missing binary is fatal — a release without `binate-mcp`
  was the bug — and the `checksums` job re-asserts all six CLI/MCP assets exist before hashing.
  `release.yml` only runs on a tag, so `scripts/test-stage-release.sh` (stub binaries, gating in
  the Linux Tauri job) is what exercises the naming on every PR. The **Swift CLI is no longer a
  release asset**: it used to occupy the `binate-<os>-<arch>` name, and `binate-mcp` shells out to
  the Rust `binate`. Users must install the downloads under their plain names side by side —
  `resolve_binate_binary` looks for a sibling called `binate`, not `binate-linux-x86_64`.
- `HomebrewFormula/binate-cli.rb` — Homebrew formula for source-based install

## Dependencies

- **SwiftTerm** (SPM, from GitHub): Terminal emulation + rendering
- **ArgumentParser** (SPM, from Apple): CLI argument parsing (BinateCLI target only)
- **macOS 14.0+**: Minimum deployment target

## Roadmap — TeraTerm Feature Parity

### Phase 1 — Core Terminal (DONE)
- [x] Multi-session management (sidebar, create, close, switch)
- [x] Serial connection with configurable baud/data bits/stop bits/parity/flow control
- [x] SSH connection via system `ssh` binary
- [x] Local shell sessions
- [x] VT100/ANSI terminal emulation (via SwiftTerm)
- [x] Direct serial I/O with POSIX termios (not screen wrapper)
- [x] DTR/RTS signal control and modem status reading

### Phase 2 — Essential Features (DONE)
- [x] Session logging to file (raw text + timestamped)
- [x] Hex display mode (view raw bytes alongside ASCII)
- [x] Send file over serial (plain text line-by-line with 50ms delay)
- [x] Send break signal (toolbar button + Cmd+B keyboard shortcut)
- [x] Connection status bar (TX/RX byte counters, CTS/DSR/DCD modem signal LEDs)
- [x] Auto-reconnect on serial port disconnect/reconnect (exponential backoff)
- [x] Find/search in terminal scrollback (SwiftTerm built-in find bar, Cmd+F)

### Phase 3 — Advanced Features (DONE)
- [x] Connection profiles (save/load named configurations)
- [x] Preferences window (font, colors, terminal size, local echo, line endings, scrollback)
- [x] XMODEM file transfer (send + receive with progress overlay)
- [x] Macro/scripting support (define, edit, run command sequences with delays)
- [x] Keyboard shortcuts for macros (Cmd+1–9 via menu bar)
- [x] SSH key management UI (scan, generate, import, delete keys; identity file selection)
- [x] SSH password authentication (works via terminal prompts in PTY)

### Phase 3.5 — Protocol Decoders (DONE)
- [x] Protocol decoder engine (per-session, multi-decoder routing)
- [x] AT command decoder (command/OK/ERROR/URC classification, ANSI color injection)
- [x] NMEA 0183 decoder (sentence parsing, XOR checksum validation, field breakdown)
- [x] Binary frame decoder (configurable start bytes, length field, checksum: XOR/Sum8)
- [x] JSON plugin decoder (user-defined regex/hex patterns from .json files)
- [x] Decoder pane UI (parallel to hex view, expandable fields, search, filter, auto-scroll)
- [x] Decoder settings (per-session enable/disable, ANSI injection toggle per decoder)
- [x] Settings tab for decoder management (frame formats, JSON import/export)
- [x] Protocol dictionary decoder (JSON schema-driven, supports AT/NMEA/HL7/MQTT/protobuf/HDLC, multi-framing, bitfields, sequential extraction, legacy AT migration)

### Phase 3.6 — Python Scripting Bridge (DONE)
- [x] Per-session Unix domain socket server (`/tmp/binate-{session-id}.sock`)
- [x] Non-exclusive data observers on SerialConnection (scripts see data alongside terminal/hex/logging)
- [x] ScriptReceiveBuffer with waitFor pattern matching (literal + regex) and timeout
- [x] ScriptServer with JSON command protocol (send, send_hex, wait_for, breakpoint, modem control, etc.)
- [x] Pause / resume / step execution control (gate at command dispatch level)
- [x] ScriptEngine for Python process lifecycle (launch, stop, stdout/stderr capture)
- [x] Script output panel UI (log messages with pass/fail/info levels, state indicator)
- [x] Breakpoint support (pauses script, shows alert in Binate UI)
- [x] Python `binate` client package (pure stdlib, `pip install -e .`)
- [x] XMODEM / script mutual exclusion

### Phase 3.7 — CLI (DONE)
- [x] App-level control socket (`/tmp/binate-app.sock`) with `AppControlServer`
- [x] Swift CLI binary (`binate`) with ArgumentParser
- [x] 17 app-connected commands (sessions, ports, profiles, send, receive, buffer, modem, break, status, hex, decoders, log, config, info, follow, script run, script batch)
- [x] Extended per-session socket protocol (13 commands: session_info, hex_dump, hex_clear, decoder_list, subscribe, unsubscribe, etc.)
- [x] Headless mode (`binate direct <port>`) — standalone serial session without GUI
- [x] Interactive terminal (raw stdin, SIGINT trap) and background mode (socket-only)
- [x] Source sharing via `project.yml` with `#if BINATE_GUI` guards
- [x] Streaming follow mode (`binate follow`, `--follow` on hex dump/decoders messages/receive) via subscribe/unsubscribe protocol and StreamingSocketClient

### Phase 4 — Polish (TODO)
- [x] Modbus RTU decoder (passive binary frame decoding with CRC16)
- [x] Modbus ASCII decoder (passive text frame decoding with LRC)
- [x] Router/Sniffer (serial-to-serial bridge with bidirectional forwarding, traffic log, throttling, emergency stop)
- [x] YMODEM/ZMODEM file transfer (Tauri: engines wired end-to-end via `transfer_start`/`transfer_cancel` + `TransferDialog`/`TransferProgress`, gh #117)
- [x] CLI streaming & follow mode (`binate follow`, `--follow` on hex/decoders/receive; subscribe/unsubscribe protocol, StreamingSocketClient, multi-observer dictionaries)
- [x] Menu bar integration — partial: multi-window support done (File → New Window restores Cmd+N); remaining: Edit → Preferences routing, etc.
- [x] Terminal title from escape sequences
- [x] Drag-and-drop file sending
- [x] Export decoder/hex/traffic views (plain text + HTML with color; add export to DecoderView)
- [x] Print-friendly HTML export (`@media print` CSS: light background, proper page breaks, print-safe colors)
- [x] App icon and about window
- [x] Batch script runner — GUI: `BatchScriptRunner` model; CLI: `binate script run` (single) and `binate script batch` (sequential with pass/fail, stop-on-failure, inter-script delay, JSON output)
- [x] Script test log export (Save Report button on batch-finished — writes plain text + HTML companion via `save_batch_report` Tauri command)
- [x] Import decoder view plugin — covered by the combination of `SettingsPanel` (import/delete for JSON plugins and Protocol Dictionaries) and `DecoderPane`'s "Toggle..." dropdown (per-session enable/disable listing every loaded decoder). No new work needed.

### Phase 5 — Modbus Client/Server System (TODO)
- [ ] `ModbusTransport` protocol + Serial RTU / Modbus TCP / TCP Tunnel transports
- [ ] `ModbusClient` class (FC01-FC07, FC0F, FC10 with timeout/retry)
- [ ] Register data interpretation (UInt16, Int16, hex, binary, 32-bit float/int with word order)
- [ ] Modbus Client UI panel (connection config, request form, register table, polling)
- [ ] Raw frame log with annotated field breakdown
- [ ] Device profiles (save/load connection + register annotations as JSON)
- [x] Modbus Server Simulator mode (respond to requests, configurable data tables) — Tauri `modbus_server_*` commands + "Server / Simulator" mode in `ModbusClientPanel.tsx` (data-table editor for HR/IR/coils/DI, live frame log). CLI: `binate modbus serve`.
- [x] Modbus connections are first-class sessions (gh #191) — client sessions carry `sessionType: "modbus"` and servers `"modbus-server"`; they appear in the sidebar/tab strip with a transport+endpoint subtitle, selecting one shows `ModbusClientPanel` scoped to it (no more global `showModbus` takeover, no serial toolbar/status bar behind it), closing the entry calls `modbus_disconnect` / `modbus_server_stop`, and `sessions_list` (Tauri + `app_control_server`) includes them so `binate sessions list` and MCP `sessions_list` do too. Opening a serial port held by the other registry now fails with an error naming the holder (`ensure_port_available` in `lib.rs`).
- [ ] MBAP header support (Modbus TCP transport)
- [ ] Address notation toggle (raw 0-based vs traditional 4xxxx/3xxxx)

### Phase 5.5 — MCP Server for Agentic Control (v1 + v2 DONE)

Wrap the existing CLI socket protocol as an MCP (Model Context Protocol) server so AI agents (Claude Code, Claude Desktop, Cursor, etc.) can directly control serial devices and run protocol analysis via structured tool calls.

**Architecture:** Standalone `binate-mcp` binary at `binate-ui/src-tauri/src/bin/binate_mcp.rs` — speaks MCP over stdio (rmcp 1.5 + tokio) and translates tool calls to the existing `/tmp/binate-*.sock` JSON protocol. No changes to the app or existing CLI. See `docs/MCP-Server.md` for the setup guide and integration test plan.

**Tool profile (gh #261).** `BINATE_MCP_TOOLS` selects how much of the surface the server
advertises — `core` (the default) or `full`. This is a *reachability* setting, not a feature flag:
at 34 tools the advertised schema is ~16,200 chars (~4,050 tokens), enough for a harness to defer
the whole server, and a deferred server costs the agent a search round-trip before its first call
while `bash` is always resident. That is why agents fall back to `stty`/`dd`/pyserial — not
latency; the MCP answers in ~1 ms. `core` drops the 11 `router_*` / `follow_*` tools, taking the
surface to 23 tools / ~11,100 chars (~2,780 tokens). Set `BINATE_MCP_TOOLS=full` in the MCP config
to get the bridge and streaming tools back. An unrecognised value warns on stderr and falls back
to `core`, because a typo should not leave an agent with no serial tools at all. The counts are
pinned by `tests/mcp_stdio.rs`, which drives the real binary over stdio in both profiles.

**App-down behaviour (gh #261).** `sessions_list` and `app_status` no longer error when the GUI
isn't running: `sessions_list` falls back to `discover_sessions()` and returns the live headless
sessions with `app_running: false`, and `app_status` reports `{"app": {"running": false}}` plus
those sessions. Headless is the *normal* state on a machine driving a device from the CLI, and an
error on call one is exactly the moment an agent gives up on the MCP. Only "nothing is listening"
degrades — a wedged or slow app still surfaces its error, because that is a different problem and
hiding it would be worse.

**Install:** `./scripts/install-mcp.sh` builds the release binary, installs it to a **stable** path (`/usr/local/bin/binate-mcp`), and registers it with Claude Code at user scope. Always point the MCP config at the installed path, **never** at `binate-ui/src-tauri/target/release/binate-mcp` — a `cargo clean` deletes that and Claude Code then shows `binate ✘ Failed to connect` with zero tools (gh #163). `./scripts/uninstall-mcp.sh` reverses it.

- [x] MCP server binary with stdio transport (using `rmcp` crate)
- [x] Core serial tools: `ports_list`, `serial_connect`, `serial_send`, `serial_receive`, `session_info`, `session_disconnect`
- [x] Hex/decoder tools: `hex_dump`, `hex_clear`, `decoder_list`, `decoder_enable`, `decoder_disable`, `decoder_messages`
- [x] Session management: `sessions_list`, `session_select`, `modem_status`, `modem_set`, `send_break`
- [x] App-level status: `app_status`
- [x] Claude Desktop / Claude Code integration config (mcp_servers entry pointing to the binary)
- [x] Documentation: setup guide + manual test plan with 8 sections covering discovery, data I/O, modem signals, hex, decoders, error paths, workflow composability, headless sessions
- [x] **(v2)** Headless session tools: `direct_connect` (shell out to `binate direct --background` with PID tracking) + `direct_disconnect`
- [x] **(v2)** Router tools — `router_*` command set added to the app control socket (`app_control_server.rs` carries an optional `RouterEngine` handle) + 8 `router_*` MCP tools (start/stop/pause/resume/emergency_stop/status/traffic-with-`since`-cursor/clear)
- [x] **(v2)** Streaming support: `follow_hex`, `follow_decoder`, `follow_traffic` — bounded collect-window tools (subscribe → drain events → unsubscribe on the per-session socket; incremental `since`-cursor polling of `router_traffic` for traffic; clamped to 30 s / 1000 events)
- [x] **(v3 — robustness, gh #168)** Make the MCP the path of least resistance so agents stop falling back to bash/pyserial:
  - `serial_probe` — one-call open/send/collect (reuses a live session on the port, else spawns headless; `keep_open` to continue with other tools) (gh #167)
  - `sessions_discover` — probe every session socket (GUI/headless/orphan), reap dead socket files, prune dead registry entries (gh #167)
  - `health` — ~0.5 s liveness report: app up/down + latency, per-session probes, tracked headless sessions, `binate` CLI presence (gh #166)
  - Headless direct-session registry persisted to `~/.config/binate/mcp-sessions.json` — a restarted MCP *adopts* prior sessions and can stop them by pid, so `direct_connect` children never orphan (gh #165)
  - Actionable errors: stale-socket `ECONNREFUSED` now maps to "Binate isn't running" + steers to `serial_probe`/`direct_connect`; `sessions_discover` reaps session socket files it confirms dead (gh #164)
  - Liveness pre-flight (~500 ms) before every **app** command — a wedged app fails in ~0.5 s, not 10 s per call (session sockets are single-client, so they get a timed-out-means-busy-paused-or-wedged diagnosis instead of a pre-flight); request ceiling env-tunable via `BINATE_MCP_TIMEOUT_SECS`; `wait_for` ceilings auto-extend past the requested wait (gh #166)
  - `ports_list` enumerates locally (no app needed); `serial_connect` auto-falls back to a headless session when the app is down — 34 tools total now
- [x] **(v3.1 — shared lifecycle infra, gh #171/#172)** Push the MCP-local robustness patches down into shared code so the CLI and app share them:
  - **Concurrent `ScriptServer` (gh #171):** the per-session socket server now serves clients on a per-client thread (like `app_control_server.rs`), and read-only commands (`session_info`/`modem_status`/`hex_dump`/`decoder_list`/`config_get`) bypass the pause gate — so a long `wait_for` or a paused run no longer blocks a liveness probe, and a busy session reads as *alive*, not `unresponsive`.
  - **`binate direct` self-registration (gh #172):** headless sessions report `host: "direct"` + their own `pid` in `session_info`; `direct_disconnect` adopts and stops **any** such session (even one a user's shell started, not just MCP-spawned ones), and `sessions_discover` labels them `headless (external)` instead of `unknown`. GUI sessions report `host: "gui"` with no pid and are never killable this way.
  - **Shared IPC helpers in `ipc.rs` (gh #172):** `looks_like_session_id` (UUID filter — `list_session_ids` now applies it, so the CLI can't latch onto a leftover non-UUID socket) and `error_means_not_running` (ECONNREFUSED/NotFound → friendly "not running", used by both the CLI's socket client and the MCP).
  - **SIGTERM clean shutdown (gh #172):** `ctrlc` now uses the `termination` feature, so `binate direct` shuts down cleanly on SIGTERM/SIGHUP (plain `kill`, service managers), not only SIGINT.
- [x] **(v3.2 — deterministic coverage for the v3 claims, gh #177)** Tests for the load-bearing behaviors that had none: the `health` report, the `wait_for` transport ceiling (`wait_ceiling`, extracted so its two call sites can't drift), `ports_list`/`serial_connect` with the app down, `ipc.rs`'s shared helpers, CLI/MCP stale-socket parity, `session_info`'s `host`/`pid` contract (both branches), and an end-to-end MCP stdio handshake asserting all 34 tools (`src-tauri/tests/mcp_stdio.rs`). Two seams support this: `app_socket()` honours `BINATE_MCP_APP_SOCKET` (test-only, unset in production) so the app-facing paths don't depend on whichever Binate is running, and the signal/lifecycle suite (`src-tauri/tests/direct_lifecycle.rs`, Linux-only) drives the real binary. That suite caught two ordering bugs in `binate direct`, now fixed: the signal handler is installed **before** the session is announced, and announcements use best-effort `writeln!` — `println!` panicked on EPIPE when a supervisor (the MCP's `read_session_id`, `| head -1`) stopped reading, killing a session seconds after it started.

### Phase 6 — Optimization
- [ ] Keyboard shortcut customization - see [keyboard-shortcut-customization.md)](docs/keyboard-shortcut-customization.md)
- [x] Tri-state sessions pane (gh #192) — `sidebar_mode` (`expanded` | `rail` | `hidden`) + `sidebar_width` in AppSettings (superseding the old `show_sidebar` boolean, migrated on load); `Cmd+Shift+S` and the toolbar List button cycle the three states; expanded is drag-resizable (160–400 px, persisted); the rail is a 44 px icon strip that keeps connection state, selection and session switching; the toolbar stays mounted while hidden so closing the last session can't strand the user. Responsive follow-ups (gh #202/#203): below a 900 px window an `expanded` pane *renders* as the rail via a derived `effectiveSidebarMode` — the persisted `sidebar_mode` is deliberately untouched, so resizing never rewrites the preference; and in `tabs` layout the tab strip is hidden at ≤1 session, with a New Connection button added to the toolbar because the strip's `+` was otherwise the only visible one
- [x] Tab-based UI option (alternative to sidebar) — `layout` setting (sidebar/tabs) in AppSettings + SettingsPanel; horizontal `TabStrip` component reusing the session model + ContextMenu (switch/close/rename); rename via double-click or context menu (client-side `customName`)
- [x] Option to echo serial tx as gray-colored text (Tauri: `echo_tx_gray` setting; terminal-only ANSI gray echo, does not touch hex/logger)
- [ ] Localization support
- [ ] Enable user custom font size, coloring support for each viewer.
- [ ] User-configurable hex byte coloring — allow custom color assignments per byte value or range (e.g., highlight specific protocol markers, spot patterns like STX/ETX/ACK/NAK). Default: printable=cyan, control=red, high=yellow (matching LogPalette).
- [ ] reduce hex viewer display latency
- [ ] reduce log display latency — see [docs/display-latency-optimization.md](docs/display-latency-optimization.md)
- [ ] reduce latency for other displays
- [ ] stress test on serial buses with higher baud rates (2 Mbps +),
- [ ] stress test on serial buses with ultra-high baud rates (1 Gbps), with consideration of how print display will get handled.

## Python Scripting Bridge

See [docs/PythonScriptingBridge.md](docs/PythonScriptingBridge.md) for the full scripting guide including architecture, API reference, JSON wire protocol, and examples.

**Quick start:** `cd python && pip install -e .` then use `from binate import Binate` in your scripts.
