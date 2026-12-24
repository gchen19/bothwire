# Bothwire — logo

> A serial terminal driven by two kinds of operator: a human at the keyboard,
> and an AI agent over MCP.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="bothwire-icon-light.svg">
  <img src="bothwire-icon.svg" width="96" alt="The Bothwire mark">
</picture>

---

## The idea in one line

**One byte on one wire, read two ways at once.**

*Bothwire* is **both wires**, TX and RX, and **both users** of a port, a person and
an agent. The mark is a **`+`** because a plus means **both** — and because
Bothwire is defined by pairs at every level:

| Pair | Where it shows up |
|------|-------------------|
| Two endpoints | a serial link always has two ends |
| Two directions | TX and RX, full duplex |
| Two encodings | characters and bits — one byte in two notations |
| **Two operators** | **a human and an agent, driving the same session** |

The last row is the one that makes Bothwire different from every other terminal
emulator, so it gets the expressive axis of the mark.

---

## Reading the mark

```
            ▢        ← 0   the human's reading:
            ■        ← 1   terminal character cells.
            ▢        ← 0   outlined = 0, filled = 1
     ┌─┐    ▢        ← 0
   ○─┘ └────▣────┐ ┌─●     the wire: two paired nodes, and
            ▪    └─┘ ← 0   one pulse each for TX and RX.
            ▪        ← 0   the agent's reading:
            ▬        ← 1   raw bits.
            ▪        ← 0   narrow = 0, full = 1
```

### The horizontal axis — the wire

Two nodes joined by a square wave.

- The **hollow node** is the device under test. The **filled node** is Bothwire.
- The wave between them is the serial signal itself — the wire *is* the
  waveform, so "a pair" and "serial data" collapse into a single shape rather
  than being two ideas stuck together.
- **TX and RX are the two legs.** The pulse on the left leg goes up and the one on
  the right goes down: two signals in opposite directions, so the link is full
  duplex. The legs are not labelled, because TX at one end is RX at the other.

This axis is deliberately the *constant* one. The bytes on the wire are the
objective truth; nobody's interpretation changes them.

### The vertical axis — the two observers

This is where the concept lives. **One byte**, `0x42`, runs down the axis, and its
notation changes at the hub: the high four bits are above it, the low four below.

- **Above the hub — the human's view.** Bits drawn as **terminal character
  cells**: little outlined boxes, one filled. This is a *screen*. It is spatial,
  glanceable, rendered — the way a person reads a terminal.
- **Below the hub — the agent's view.** Bits drawn as **raw bars**: full-width
  for `1`, narrow for `0`. No frame, no glyph, no screen — just structured data
  of the kind that goes over MCP.

Neither reading is privileged. Each has four of the eight bits and the same
length of the axis, and the byte is only complete with both. That symmetry *is*
the argument: the human and the agent are peers on the same session, not
operator-and-tool.

### The hub — the cursor

Where the wire, the human and the agent meet. A rounded cell with a block cursor
inside it. In motion (web, splash, loading states) it blinks like a real cursor
at roughly 1.3 s. The only other motion is the clocked mark in the project README:
see [The moving mark](#the-moving-mark).

### The byte is a `B`

The byte is not arbitrary. Read top to bottom, most significant bit first, the
eight cells spell:

```
0 1 0 0   0 0 1 0   =   0x42   =   'B'
```

`0x42` is ASCII **`B`**, for Bothwire. So the vertical axis is simultaneously a
byte on the wire, a demonstration of dual encoding, and the initial of the
product — without resorting to a letterform.

---

## Why this and not the alternatives

The exploration ran through paired-node links, handshake chevrons, bitstreams,
DE-9 pin patterns and a twin-bowl `B` monogram. This mark is the survivor
because it is the only one that answers all four constraints at once:

- **"Bothwire" must mean something.** Pairs are structural here, not decorative —
  they appear on both axes and in both encodings.
- **The `+` must mean "both".** It does, literally: two axes, two readings, and
  a crossing point where they meet.
- **It has to look like it handles serial data.** The wire is a waveform and the
  vertical is an actual byte. There is no generic tech-swoosh anywhere in it.
- **It has to show the human *and* the agent.** Most candidates could only imply
  one operator. This one draws both, as equals, reading the same thing.

Rejected late alternates, for the record:

- **Handshake chevrons on the vertical** — clearer "two parties", but abstract:
  it showed *that* there were two, not *what each one sees*.
- **Prompt chevron + block cursor on the vertical** — instantly legible as "a
  terminal", but it is the single most-used cliché in the category, and it said
  nothing about the agent.
- **Uniform bit column on both arms** — handsome texture, but symmetric in the
  wrong way: it implied one observer, not two.

---

## Palette

Pulled straight from `bothwire-ui/src/styles.css` so the mark is native to the app
in both themes. No new colours were introduced.

| Role | Token | Dark | Light |
|------|-------|------|-------|
| The wire, nodes, hub frame | `--accent` | `#4ec9b0` | `#0a7d6e` |
| The human's reading | `--terminal-fg` | `#f0f0f0` | `#1e1e1e` |
| The agent's reading, cursor | `--warn-amber` | `#e0c050` | `#b58900` |
| The wordmark's tagline | `--fg-faint` | `#9b9b9b` | `#646464` |

In the mark, three hues, one job each. The human colour is literally the terminal foreground
— what a person actually sees on screen. The agent colour is the amber the app
already uses for machine-flagged data.

**The colour is reinforcement, not the message.** The human/agent distinction is
carried by *form* — outlined cells above, solid bars below — so it survives
monochrome, print, and greyscale. See `bothwire-icon-mono.svg`.

---

## Regenerating

**`generate.py` is the source of truth. Everything else in this folder is
generated output — don't hand-edit the SVGs, your changes get overwritten.**

```bash
cd logo
./generate.py                    # everything this machine can build
./generate.py svg                # just the SVGs — stdlib only, no deps
./generate.py raster             # PNG set        → dist/png/
./generate.py icons              # .icns/.ico/Tauri → dist/icons/
./generate.py wordmark-outline   # text → vector paths
./generate.py sheet              # contact sheet for eyeballing
./generate.py animate            # the moving mark → GIF, dark and light
```

Optional deps, each needed only by the step that uses it:

```bash
pip install cairosvg pillow   # raster, icons, sheet, animate
pip install fonttools         # wordmark-outline
```

To change the mark, edit the `GEO` and `PALETTES` tables at the top of the
script and re-run — every variant, raster and platform icon rebuilds
consistently. The byte on the vertical axis is a knob too:

```bash
./generate.py --byte 0x42 svg    # default: ASCII 'B'
./generate.py --byte 0xA5 svg    # anything 0x00–0xFF; the column redraws
```

`dist/` is gitignored.

### The app icon

The platform icons are rendered from `bothwire-icon-app.svg` (and
`bothwire-icon-app-small.svg` below 32 px): the dark mark on a dark rounded-rect
tile. An app icon cannot choose its background, and the free-standing mark's
human cells are `--terminal-fg` — on a light Dock, Finder window or taskbar they
disappear and take half the concept with them. The tile is `--bg` (`#1e1e1e`)
and follows the macOS icon grid; the mark inside it is unchanged. `APP` in
`generate.py` sets the tile and how much of it the mark fills. Below 32 px the
tile is full-bleed: at those sizes the margin costs pixels the mark needs.

`bothwire-ui/src-tauri/icons/` holds the output of `./generate.py icons`. The
generator deliberately writes to `logo/dist/icons/` rather than overwriting the
live bundle, so you can look before you leap. After changing the mark:

```bash
cp logo/dist/icons/{icon.icns,icon.ico,*.png} bothwire-ui/src-tauri/icons/
```

The set matches the filenames already in `src-tauri/icons/` and the `"icon"`
array in `tauri.conf.json`, so no config change is needed.

On macOS the `.icns` is built with `iconutil`. Off macOS the script assembles
the ICNS container directly, which produces a byte-identical-in-practice file
(PNG payloads for `ic07`–`ic14`) — so CI can build icons on Linux.

### The moving mark

`bothwire-icon-animated.gif` and `-light` are the mark at the top of the project
README. On each tick the square wave moves to the right and the bits move down one
slot, from the human's cells through the hub to the agent's bars. Then both rest. The
byte is `0x42`, repeated, and the first frame is the still mark.

GIF has no partial transparency, so the edges are blended into GitHub's page colours
(`ANIM_MATTE`). On another background they show a faint outline. Offer the still SVG to
people who ask for reduced motion, as the README does. `./generate.py` with no step does
not rebuild the GIFs; after changing the mark, run `./generate.py animate` too.

### Outlining the wordmark

The wordmark comes in a dark-background and a light-background version.
`bothwire-wordmark.svg` and `bothwire-wordmark-light.svg` keep live `<text>` so
they stay editable. Anywhere the font is not guaranteed — GitHub social card,
press kit, someone else's browser — ship the `-outlined` files instead. This
rebuilds both:

```bash
./generate.py wordmark-outline --font ~/Library/Fonts/JetBrainsMono-SemiBold.ttf
```

Without `--font` it probes for JetBrains Mono and falls back to DejaVu /
Liberation Mono with a warning. **The fallback is not the intended look.**

`./generate.py` with no step does not rebuild the outlines, because it cannot
count on having the font. After changing `WORDMARK`, `TAGLINE` or the mark, run
`wordmark-outline` too, and check that the margins either side of the lockup
still match (`WORDMARK_W`).

The checked-in outlines are drawn from JetBrains Mono SemiBold 2.304 (© 2020 The
JetBrains Mono Project Authors), which is under the [SIL Open Font License
1.1](https://openfontlicense.org); the font itself is not in this repository.
Outline the wordmark only from a font whose licence lets you redistribute the
result. SF Mono and Menlo ship with macOS under Apple's licence and do not
qualify, so the script does not look for them.

## Grid and geometry

Everything is drawn on a **64×64 grid**, centred on `(32, 32)`. These values
live in `GEO` in `generate.py`; the table below is a reading aid, not a second
source of truth.

| Element | Value |
|---------|-------|
| Hub | `25,25` → `14×14`, `rx 3.4`, stroke `2.2` |
| Cursor | `29.5,29.5` → `5×5`, `rx 1.1` |
| Wire, left | `M25 32 H22.5 V28.6 H19 V32 H15.5` |
| Wire, right | `M39 32 H41.5 V35.4 H45 V32 H48.5` |
| Nodes | `cx 11.5` hollow, `cx 52.5` filled, `r 3.2` |
| Bit cell, `1` | `8 × 4.2`, `rx 0.6` |
| Bit cell, `0` | outlined `8 × 4.2`, stroke `1.4` (human) / solid `3 × 4.2` (agent) |
| Cell pitch | `4.7` |

Stroke caps are **butt** and joins are **miter** throughout. Round caps were
tried and rejected: they turned the square wave into a chain of soft loops and
killed the digital read.

## Files

| File | Use |
|------|-----|
| `generate.py` | **Source of truth.** Regenerates everything below, except the social preview. |
| `bothwire-icon.svg` | Primary mark, dark theme. 64×64 grid. |
| `bothwire-icon-light.svg` | Light theme. |
| `bothwire-icon-adaptive.svg` | Themes itself. Resolves the app's CSS custom properties when inlined; falls back to `prefers-color-scheme` standalone. |
| `bothwire-icon-mono.svg` | Single colour via `currentColor`. Menu-bar and tray icons, stencils, print, favicon fallback. |
| `bothwire-icon-small.svg` | Simplified for ≤24 px. Hand-tuned, **not** a scale of the full mark. |
| `bothwire-icon-app.svg` | App icon: the dark mark on a dark rounded-rect tile. Source for `.icns` / `.ico` / bundle PNGs. |
| `bothwire-icon-app-small.svg` | App icon for ≤24 px: the small mark on a full-bleed tile. |
| `bothwire-wordmark.svg` | Horizontal lockup for dark backgrounds: mark + `bothwire` + tagline. Live text. |
| `bothwire-wordmark-light.svg` | The same for light backgrounds. |
| `bothwire-wordmark-outlined.svg`, `bothwire-wordmark-light-outlined.svg` | The same two lockups, text as paths. Font-independent. |
| `bothwire-icon-animated.gif`, `bothwire-icon-animated-light.gif` | The moving mark for the project README, on GitHub's dark and light pages. |
| `bothwire-social-preview.png` | The repository's link preview, 1280 × 640. Not built by `generate.py`. GitHub does not read this file: after changing it, upload it under Settings → General → Social preview. |
| `dist/png/` | PNG set, 16–1024 px. Below 32 px these come from the small variant. |
| `dist/icons/` | `icon.icns`, `icon.ico`, and the Tauri bundle PNGs. |
| `dist/contact-sheet.png` | Every variant at every size, on both backgrounds. |

### Which one to reach for

- App icon (Dock, taskbar, installer, the macOS About panel) → `bothwire-icon-app.svg`
- README hero → `bothwire-icon-animated.gif` / `-light`, with `bothwire-icon.svg` / `-light` for reduced motion
- Anywhere inside the Tauri UI → `bothwire-icon-adaptive.svg`
- Favicon, tab strip, tray, ≤24 px → `bothwire-icon-small.svg`
- macOS menu bar, any template-image slot → `bothwire-icon-mono.svg`
- Link preview of the repository → `bothwire-social-preview.png`
- Site header, other social cards, docs → `bothwire-wordmark-outlined.svg` / `-light-outlined`

---

## Usage rules

**Clear space.** Keep one node-diameter (`6.4` units at the 64-grid, ~10% of the
mark's width) clear on all sides. The wordmark already bakes this in.

**Minimum sizes.** The full mark is comfortable down to **40 px** and is legible
to **32 px**. Below 32 px switch to `bothwire-icon-small.svg` — the eight-cell byte
column merges into grey mush and you lose the entire concept.

**Don't:**

- recolour the two vertical arms to match each other — that erases the point
- animate anything except the hub cursor, or the whole mark as in
  [The moving mark](#the-moving-mark)
- add gradients, glow, bevel or drop shadow; this is a flat, terminal-native mark
- rotate it — the human is *above*, the agent is *below*, and that orientation is
  part of the meaning
- stretch the axes independently; scale uniformly only
- set the wordmark in a proportional typeface — it is monospace by nature

**On dark vs light.** The mark is bg-agnostic: the hub and nodes use `fill:none`
rather than a background-coloured knockout, so it drops onto any surface without
a halo. Pick the palette for the surface, though — the dark-theme mark on a
light background loses its human cells. Where the surface is not yours to
choose, use `bothwire-icon-app.svg`, which brings its own.

---

## Known follow-ups

- The app-icon tile uses macOS proportions on every platform. Windows and
  Linux conventionally run closer to full-bleed; if the mark reads small in the
  taskbar, give those a tighter inset in `APP` in `generate.py`.
