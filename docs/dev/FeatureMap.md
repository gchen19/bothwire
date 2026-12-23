# Feature map

*Added by gh #324. Updated for the keyboard fixes in gh #322 and the
reachability fixes in gh #340, #341 and #342.*

A map of every user-facing feature in the Bothwire UI: how to reach it, how many
steps it takes, whether a keyboard alone can get there, and how you get back.
The map is data (`bothwire-ui/src/featureMap.ts`); a test
(`bothwire-ui/src/__tests__/featureMap.test.tsx`) walks it against the real
`<App />` on every `npm test`. This document is the review that came out of
building it, brought up to date once #322's keyboard and accessibility fixes
landed underneath it, and again for the three reachability fixes that
followed it.

## How it works

Each entry is a feature with a start state, a path and a target:

```ts
{
  id: "toolbar.macro-editor",
  name: "Macro editor",
  area: "toolbar",
  needsSession: "serial",          // start state; omitted = the home screen
  path: [
    { role: "button", name: "Macros" },
    { role: "button", name: "Edit" },
  ],
  target: { role: "heading", name: "Macros" },
  maxSteps: 2,                     // the budget; the test fails above it
  back: [CLOSE],                   // the visible way back, if Escape doesn't do it
  // also: shortcut (a KEY_ACTIONS id), keyboardGap / mouseGap (a finding id
  // excusing a gap), oneWay, unreachable, covers, findings
}
```

Every step is a role plus an accessible name, the same way a screen reader or
`getByRole` finds it. A `testId` is allowed only where the control has no
accessible name, and then the entry must cite the finding that records that
(F11, F12). The test enforces this.

Start states (`START_STATES`) are dev-mode fixtures ([Browser dev mode](BrowserDevMode.md))
plus a few session lists the test owns: `home`, `fresh`, `serial`, `shell`,
`router`, `modbus`, `external` and `tabs`. Each records how many steps it is
from the home screen, so the report can say how deep a feature is in total.

For every entry, the test:

1. **Pointer walk.** Clicks the path with `user-event` and asserts the target
   appears (or, for an effect such as Break, that the command was invoked).
2. **Keyboard walk.** Starts again and uses only Tab, Enter, Space, arrow keys
   and typing. Each step must be reached by Tab and activated from the
   keyboard. A `tab` or `menuitem` that isn't itself a Tab stop (roving focus,
   like the connection types since #322) is reached by Tab to its tablist or
   menu and then the arrow keys. A right-click or double-click step names its
   keyboard twin in `keys` (Shift+F10, F2), pressed on the focused control. An
   entry that can't be walked fails unless it has a `keyboardGap` pointing to
   a finding here. A `keyboardGap` on an entry that *is* walkable also fails,
   so a fix can't leave a stale exemption behind.
3. **Shortcut.** If the entry has a `shortcut`, presses its default macOS combo
   and asserts the same target.
4. **Way back.** From the target, Escape, or the entry's visible `back`
   control, must return to the start screen. One-way features (closing a
   session) assert where you land instead.
5. **Budget.** `path.length` must not exceed `maxSteps`.
6. **Fixed findings.** A finding marked fixed (`fixedBy` in `FINDINGS`) stays
   in this document as the record, but no entry may cite it any more.

A separate pass lists every button, link, checkbox, radio, combobox, textbox,
slider and tab on each mapped surface (home, fresh home, New Connection,
serial toolbar and sessions pane, the overflow menu, Settings) and fails if one
isn't mapped. This makes the map complete, and a new control fails the build
until it gets an entry. Every `KEY_ACTIONS` shortcut must also be mapped or
listed in `UNMAPPED_SHORTCUTS` with a reason.

After the run, the test prints a depth report (`npm test`, so CI logs it):

```
feature                    start     steps home keys  shortcut         way back    flags
home.sessions-pane         home      0     0    0     Cmd+Shift+S      control     shortcut-only
hex.clear                  serial    2     3    25                     same screen Tab past terminal (F25)
external.end               external  3     4    22                     control     >3 steps
settings.reset             serial    1     2    54                     Esc
...
94 features (94 reachable) · steps from start mean 1.24, max 3 · >3 from home: 12 · mouse-only: 0 ·
shortcut-only: 1 · keyboard via shortcut only: 0 · unreachable: 0 · Tab past the terminal: 12
```

- `steps` counts clicks from the start state; `home` counts them from the
  home screen.
- `keys` is how many key presses the keyboard walk spent getting focus to
  each step and the target: Tab presses, plus arrow presses inside a tablist
  or menu. `gap` means the keyboard couldn't get there.
- The flags are: `>3 steps` from home; `shortcut-only` (no visible control);
  `mouse-only` (keyboard gap with no shortcut); `kbd: shortcut only` (the
  keyboard gets there only by a shortcut, not by Tab); `UNREACHABLE`; and
  `Tab past terminal (F25)`, a walk whose forward Tab path crosses the
  terminal. The test stubs xterm, so that walk goes straight past it; in the
  app it would stop there.

### Extending it

When you add a control to a mapped surface, the coverage test names it. Add an
entry to `FEATURES` with the smallest honest `maxSteps`. If the control has no
accessible name, fix that rather than reaching for a `testId`. If you do need
one, add a finding here and cite it. When you fix a finding, delete its
`keyboardGap` or `mouseGap` and every citation of it, mark it `fixedBy` in
`FINDINGS`, and move its write-up under "Fixed by" below. The test confirms
all three.

## Results

94 features are mapped across the home screen, New Connection, the session
toolbar and its overflow menu, the sessions pane, tabs layout, Settings, the
profile manager, the hex, decoder, script and batch panes, and the router and
Modbus views. All 94 are reachable (88 of 89 before #340).

| Measure | Value |
|---|---|
| Steps from a feature's start state | mean 1.24, max 3 |
| Features more than 3 steps from home | 12 (all router and Modbus views, plus External → End) |
| Mouse-only | 0 (6 before #322) |
| Shortcut-only | 1 (2 before #342) |
| Keyboard only via a shortcut | 0 (2 before #322) |
| Unreachable | 0 (1 before #340: ProfileManager) |
| Walks whose Tab path crosses the terminal | 12 |
| Most key presses on one walk | 54 (Settings → Reset; 70 before #322, 55 before #341 removed a keybinding row) |
| Way back by Escape | 36 of 94 (every dialog, menu and popover but batch options) |

The depth is fine. Nothing that's mounted is more than three clicks from its
start state. With #322 underneath, every reachable feature can also be walked
from the keyboard alone, and every modal dialog closes on Escape. What's left:

- The terminal keeps Tab once it has focus, so forward Tab can't get past it
  to the panes (F25).
- The sessions-pane modes have no visible control on the home screen (F01).
- Controls without an accessible name or role (F05, F11, F12, F19), and
  names that collide (F13).

The open findings follow, grouped by kind, then the ones #322 and #340–#342
fixed. Each has
a recommendation. Those marked **Proposed follow-up** need component changes
and are listed again at the end; none of them have been filed.

## Buried features

### F23

**A router session costs five interactions every time until it is a recent.**
New Connection → Router → choose port A → choose port B → Connect. This is
inherent to a two-port setup, so it's recorded, not flagged for change.

*Recommendation:* none beyond making sure a router session lands in recents
and profiles like serial does. Revisit if users report it.

### F24

**Settings is one long scroll; reaching its end by keyboard costs ~55 Tab
presses.** Every setting is one level deep, so the click depth is fine. The
keyboard cost isn't: Theme is 10 presses, Keybindings 38 and Reset 55. (Before
#322 it was 25, 53 and 70; Settings now takes focus when it opens, so the
presses no longer include the way to its button.)

*Recommendation:* split Settings into sections (Appearance, Terminal, Serial,
Plugins, Keybindings) with a tab list or a sidebar of links. Each section is
then a few presses away. **Proposed follow-up.**

## Dead ends

### F04

**The batch-options popover ignores Escape.** It closes only from its own
Close options button or by toggling Batch options again, so `batch.options` is
the one popover whose way back is a control. (The macro list had the same
problem; #322 fixed that half. It now takes focus on open and Escape returns
focus to the Macros button.)

*Recommendation:* do for batch options what #322 did for the macro list:
focus in on open, close on Escape and on an outside click, focus back on the
opener. **Proposed follow-up.**

## Shortcut-only features

### F01

**Home screen renders no toolbar: the sessions-pane modes are shortcut-only
there.** With no session, nothing on screen changes the sessions pane mode
(⌘⇧S, or double-clicking the rail). That is the map's one shortcut-only
entry, `home.sessions-pane`. Settings was the other half of this finding: a
mouse user on first launch couldn't reach it at all. #342 gave the home
launcher a Settings button, so `home.settings` is one click now; see "Partly
fixed" under "Fixed by #340, #341 and #342".

*Recommendation:* give the collapsed sessions rail a real expand button, and
the expanded pane a way to collapse. **Proposed follow-up.**

## Keyboard trap

### F25

**The terminal is a keyboard trap: once focused, Tab goes to the device.**
xterm turns Tab and Shift+Tab into `\t` and `ESC [ Z` for the device, which a
shell or a firmware console needs, so once focus is in the terminal no key
moves it out (WCAG 2.1.2, No Keyboard Trap). Connecting, picking a session and
closing a dialog all put it there (gh #357). The terminal sits between the
toolbar and the hex, decoder, activity and script panes in the Tab order, so
reaching any pane from the toolbar by forward Tab passes through it. The test
stubs xterm (it can't run in jsdom), so its walks go straight past; it flags
each walk that does, 12 of them (`Tab past terminal (F25)` in the report), and
the entries that land in the terminal cite F25. #322 recorded this as a
deferred `it.todo` in `keyboard.a11y.test.tsx`.

*Recommendation:* a chosen escape via `attachCustomKeyEventHandler`, such as
VS Code's Ctrl+M "Tab moves focus" toggle, with a visible hint while it's on.
**Proposed follow-up** (#322 proposes the same).

## Inconsistent naming and unnamed controls

### F05

**Session rows and tabs have no role: Tab stops since #322, but not a list or
tablist.** #322 made every sidebar row and tab-strip tab a Tab stop (Enter and
Space select, Shift+F10 opens the menu, F2 renames a tab), so the keyboard
half of this finding is fixed and `sessions.select`, `tabs.select`,
`external.take-control` and `external.end` walk by keyboard. What's left is
structure: a row or tab is a focusable `<div>` with no role and no accessible
name, so a screen reader announces a generic group, and the map still reaches
rows and tabs by test id. Every row is its own Tab stop, so a long session
list costs a press per session, and committing or cancelling a tab rename
returns focus nowhere (another #322 `it.todo`).

*Recommendation:* #322 explains why it stopped short: each row and tab holds
its own close button, and both `option` and `tab` have presentational
children. Use a grid, or move close into the context menu, and then
`listbox`/`option` for the sidebar and `tablist`/`tab` for the strip, with one
Tab stop and arrow keys. Return focus to the tab after a rename.
**Proposed follow-up** (#322 proposes the same).

### F11

**Inputs and selects named only by placeholder, or not at all.** A
placeholder isn't an accessible name, so these have none:

- the decoder search;
- the router search;
- the connection dialog's save-profile name field;
- the external session's send input;
- the hex-colour label inputs in Settings;
- the Modbus session select.

The map reaches the decoder search, router search, save-profile field and
hex-colour rule by test id because of this. (The inner hex/decoder separator
was on this list; #322 named it, with the router's and the script panel's
splitters.)

*Recommendation:* add a visible `<label>` or an `aria-label` to each.
**Proposed follow-up.**

### F12

**Panes have no role or name (hex, decoder, rail, terminal, tab strip).**
Panels appear and disappear with no landmark or `aria-label` to announce them,
so the map has to recognise them by test id. (The macro-list popover was on
this list; #322 made it a dialog named "Macros", and the session and tab
context menus are now named menus, which the map finds by role.)

*Recommendation:* use `role="region"` with an `aria-label` for panes, and a
role for the strip once F05 settles its structure. **Proposed follow-up.**

### F13

**Same accessible name for different controls on one screen.** For example:

- "Run" (the script and the batch);
- "Import…" (plugins and dictionaries);
- "Auto-scroll" (hex and decoder; #322 replaced the old "Auto-scroll ON" with
  a fixed name and `aria-pressed`, still the same in both panes);
- "Cancel" ×2;
- "Port" ×2 (the router's two sides);
- "New Connection" on home (header and launcher);
- "Close session" in the sidebar and the tab strip.

A screen-reader user hears two identical buttons and has to guess, and the
map has to disambiguate them by position (`nth`).

*Recommendation:* make the names specific: "Run script" or "Run batch",
"Import plugin…" or "Import dictionary…", "Port A" or "Port B", and so on. A
visually hidden suffix is fine where the visible label must stay short.
**Proposed follow-up.**

### F14

**Inconsistent names for the same thing across screens.**

- The pane toggles say "Toggle Decoder Pane" in one place and "Toggle Decoder"
  in another.
- File openers say "Open…", "Open..." (three dots) and "Open script...".
- Line ending is "Line ending mode" in the overflow menu and "Line Ending" in
  Settings.
- Settings uses Title Case; the rest of the app uses sentence case.
- "Toggle Modbus Client" doesn't toggle: it jumps to an existing client or
  opens a new one.
- ~~"Reconnect" on the toolbar is the auto-reconnect toggle.~~ Fixed (#360):
  it says "Auto-reconnect", and Reconnect is a button in the status bar that
  appears when the port drops.
- Recent-connection buttons run their parts together into one name, e.g.
  "/dev/ttyUSB0115200 8N14 minutes ago".

*Recommendation:*

- Settle on sentence case and the "…" character.
- Rename the Modbus button "Modbus client".
- Give recents an `aria-label` with separators, e.g. "/dev/ttyUSB0, 115200
  8N1, 4 minutes ago".

**Proposed follow-up.**

### F15

**Script panel shortcuts are hard-coded ⌘ glyphs outside the keybinding
system.** Names like "Stop script (⌘.)" bake a macOS glyph into the
accessible name on every platform. The shortcuts aren't in `KEY_ACTIONS`, so
Settings can't show or rebind them.

*Recommendation:* move the script shortcuts into `KEY_ACTIONS`. Render the
combo with `modifierLabel()`, and put it in `aria-keyshortcuts` instead of the
name. **Proposed follow-up.**

### F18

**Toggles styled as active without aria-pressed (script list, sessions pane,
Log).** The script-list sidebar toggle, the sessions-pane button and Log show
state only by CSS class. The toolbar's device and pane toggles do set
`aria-pressed`, and #322 added it to the hex and decoder auto-scroll toggles
and the transfer direction, so the pattern is there. Two of the three have a
reason, though not a complete one: the sessions-pane button is tri-state
(expanded, rail, hidden), which `aria-pressed` can't say, and Log changes its
visible label to "Stop log" while logging. The script-list toggle has neither.

*Recommendation:* set `aria-pressed` on the script-list toggle. Give the
sessions-pane button a name that states its current mode, and keep Log's
label change. **Proposed follow-up.**

### F19

**Shortcut buttons in Settings are named by key combo only.** Each
keybinding's button is named just "Cmd+Shift+H". Out of context nobody knows
what it rebinds, and two actions with the same combo would share a name.

*Recommendation:* use `aria-label="Change shortcut for Toggle Hex View
(Cmd+Shift+H)"`, or associate the action label via `aria-describedby`.
**Proposed follow-up.**

### F22

**Modbus Client/Server tabs have no tabpanel or arrow-key handling.** They
have `role="tab"` and `aria-selected`, but no `tabpanel`, no `aria-controls`
and no arrow keys. Tab moves between them, so they're reachable. #322 built
the full pattern for the connection dialog's types (one Tab stop, arrow keys,
Home and End) but didn't touch these. Recorded, not proposed.

*Recommendation:* reuse the connection dialog's tablist handling here.

## Duplicate entry points

### F17

**Duplicate entry points (by design) whose names don't line up.**

- Line ending, local echo and font size can each be set in the overflow menu
  and in Settings.
- Auto-reconnect is per session on the toolbar and a default in Settings.
- New Connection has four entry points: the home header, the home launcher,
  the sessions pane and the tab strip, plus ⌘⇧N.

These are intentional. Session-level and default-level settings are different
things, and New Connection should be everywhere. They aren't a problem in
themselves. The issue is that the pairs are named differently (F14), and that
the session-level control doesn't say it overrides the default.

*Recommendation:* use the same name for each pair. Label session-level
controls "for this session" where they sit beside a default. No separate
follow-up: covered by F14.

## Fixed by #322

These were open when the map was first built, on `main` before #322. #322's
keyboard and accessibility fixes closed them, and the map now walks the
features they blocked. They stay here as the record; `FINDINGS` marks them
`fixedBy: "#322"`, and the test fails if an entry cites them again.

### F03

**Modal dialogs ignored Escape and didn't manage focus.** *Fixed by #322.*
New Connection, Settings, Transfer and the Macro Editor closed only from their
own Close or Cancel buttons, with no dialog role, no initial focus, no focus
trap and no focus return. #322's shared `useModalDialog` hook gives all five
dialogs (the four plus ProfileManager) `role="dialog"`, `aria-modal`, a name,
focus on open, a Tab trap, Escape to close and focus back to the opener. Every
dialog entry's way back is now Escape. Two consequences for the map:

- Escape from the connection dialog's save-profile field closes the whole
  dialog, not just the field, so `connect.profile-save` lands back on home.
  The field's own Cancel still closes only the field.
- Focus moves into a dialog when it opens, so the Tab counts for steps inside
  dialogs dropped (Settings → Reset from 70 to 55).

#322 left one focus gap as an `it.todo`: the Macro Editor opened from the
macro list returns focus to `<body>`, because the list (its opener) is gone
by then. The map doesn't check where focus returns, so it doesn't see this.

### F06

**Context menus and tab rename were pointer-only.** *Fixed by #322.* The
session and tab context menus are now `role="menu"` with arrow keys, Home,
End and Escape, opened by Shift+F10 or the Menu key on a focused row or tab;
F2 renames a tab. `sessions.context-menu`, `tabs.context-menu` and
`tabs.rename` now walk by keyboard with those keys.

### F07

**The sessions-pane resizer was not focusable or keyboard-operable.** *Fixed
by #322.* It is now a Tab stop with `aria-valuenow`, `aria-valuemin` and
`aria-valuemax`, and the arrow keys (Shift for bigger steps), Home and End
resize the pane, like every `ResizableSplitter`.

### Partly fixed

- F04: the macro list now handles Escape; batch options doesn't.
- F05: rows and tabs are Tab stops; they still have no role.
- F11: the inner hex/decoder separator is named; the inputs aren't.
- F12: the macro list is a named dialog and the context menus named menus;
  the panes still have no role.
- F13: "Auto-scroll ON" became "Auto-scroll", still the same in both panes.
- F18: the auto-scroll toggles set `aria-pressed`; three toggles don't.
- F19: each keybinding's reset button is named for its action
  ("Reset to default: Toggle Hex View"); the combo buttons still aren't.

## Fixed by #340, #341 and #342

The reachability fixes that followed the map. As with #322's, each finding
stays here as the record, `FINDINGS` marks it `fixedBy` its issue, and the
test fails if an entry cites it again. The entries that proved each gap now
walk the fix instead.

### F08

**ProfileManager was never mounted; profiles couldn't be renamed or
deleted.** *Fixed by #340.* The home screen's saved profiles end in a
"Manage profiles…" link, styled like the ports list's "N more ports" link,
which opens the manager: rename and edit, delete, connect, search. "Save as
Profile" in the session and tab context menus is wired too, and opens the
manager on its save form, filled from that session. It is offered only on a
serial session this app owns, since a profile is a port and its framing. The
manager's search and name fields and its edit form's labels now give their
controls accessible names, the edit form's Name field takes focus when it
opens, and a delete's confirmation puts focus on No. The map's one
unreachable entry became `home.manage-profiles`, with `home.profile-rename`,
`home.profile-delete`, `sessions.save-profile` and `tabs.save-profile`
beside it.

### F09

**The reconnect shortcut was bound and rebindable but did nothing.** *Fixed
by #341.* There was no reconnect logic to wire it to: the only reconnecting
in the app is the backend's auto-reconnect loop, which runs on a dropped port
and has no command to trigger it by hand. So the binding is gone, from
`KEY_ACTIONS` and the Rust `DEFAULT_KEYBINDINGS` alike, and Settings no longer
offers it. Settings files written before still hold `reconnect: Cmd+Shift+R`;
`resolveKeybindings` now drops stored bindings for actions that don't exist,
so that combo can't come back as a phantom conflict. The map's
`UNMAPPED_SHORTCUTS` excuse for it went with it. A real Reconnect /
Disconnect action is still a reasonable feature; it needs that backend
command first.

### F10

**The hex view advertised a ⌘F search that didn't exist.** *Fixed by #341.*
No hex search exists or is planned in the issue, so the header's "⌘+F to
search" hint is gone, with its string and style. The header's
`space-between` layout keeps the buttons where they were. `toolbar.hex` no
longer cites F10.

### F02

**Modbus from home was three steps through a dialog tab that only pointed
elsewhere.** *Fixed by #342.* The home launcher's action row has a Modbus
button (the toolbar's broadcast icon, with a label) that opens the panel in
one step, in every home state. The dialog's Modbus tab stays, as a second
route, and its copy now names the home screen's button as well as the
toolbar's. `home.modbus` is the one-step path; the old three-step one is kept
as `connect.modbus`.

### F16

**The one-click Local Shell disappeared once the home screen had anything to
list.** *Fixed by #342.* The launcher renders one action row in both states,
so Local Shell sits beside New Connection whether or not recents, ports or
profiles are listed. `home.local-shell` now walks the populated home screen,
and `home.local-shell-fresh` the empty one.

### Partly fixed

- F01: home has a Settings button now (#342); the sessions-pane modes are
  still shortcut-only there.

## Fixed while mapping

`devMocks.ts` returned a bare array from `discover_external_sessions`, but App
reads a `DiscoveryResult` (`{ sessions, reaped }`). The `external` dev fixture
therefore never showed its other-process session. That's fixed here, along
with its assertion in `devMocks.test.ts`. It was the only change outside the
new files. No component was edited.

## Proposed follow-up issues

Not filed. Each would cite its finding id so the test's `keyboardGap` or
`mouseGap` can be deleted when it lands.

| # | Finding(s) | Proposed issue | Overlaps |
|---|---|---|---|
| 1 | F25 | Terminal is a keyboard trap: add a Tab-moves-focus toggle | #322's deferred follow-up |
| 2 | F05, F12 | Sessions list and tab strip with real roles and one Tab stop walked with arrow keys; focus back to the tab after rename | #322's deferred follow-up |
| 3 | F04 | Batch options popover: focus in, Escape closes, focus returns | |
| 4 | F08 | Mount ProfileManager and wire "Save as Profile", or delete both | Fixed by #340 |
| 5 | F09 | Implement or remove the reconnect shortcut | Fixed by #341 (removed) |
| 6 | F10 | Remove the hex ⌘F hint or implement hex search | Fixed by #341 (removed) |
| 7 | F01, F02, F16 | Home launcher: Settings button, Modbus entry, always-on Local Shell | Fixed by #342, but for F01's sessions-pane half |
| 8 | F11, F13, F19 | Accessible names: label inputs, make duplicate names distinct, name shortcut buttons | |
| 9 | F14, F15, F17 | Naming pass: one case style and ellipsis, consistent pair names, script shortcuts into KEY_ACTIONS | |
| 10 | F18 | aria-pressed on the script-list toggle, a stateful name for the sessions-pane button | |
| 11 | F24 | Split Settings into sections | |

#322 fixed what were proposals 1 (F03 and the macro-list half of F04), 3 (F06)
and 4 (F07).

F22 and F23 are recorded without a proposal.
