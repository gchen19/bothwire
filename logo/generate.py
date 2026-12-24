#!/usr/bin/env python3
"""
Bothwire logo generator — the single source of truth for the mark.

Everything in this folder except this file is generated output. Edit the
geometry and palette tables below, re-run, and every variant, raster and
platform icon is rebuilt consistently. Do not hand-edit the SVGs; your
changes will be overwritten on the next run.

    ./generate.py                 # everything that this machine can build
    ./generate.py svg             # just the SVGs (stdlib only, no deps)
    ./generate.py raster          # PNG set
    ./generate.py icons           # .icns + .ico + Tauri bundle set
    ./generate.py wordmark-outline  # convert wordmark text to vector paths
    ./generate.py sheet           # visual contact sheet for eyeballing
    ./generate.py animate         # the moving mark in the README (GIF)

    ./generate.py --byte 0x42 svg   # redraw the bit column for another byte

Optional dependencies, each only needed for the step that uses it:
    pip install cairosvg pillow    # raster, icons, sheet, animate
    pip install fonttools          # wordmark-outline
"""

from __future__ import annotations

import argparse
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DIST = HERE / "dist"

# ---------------------------------------------------------------------------
# THE BYTE
#
# The vertical axis is one byte in two notations. 0x42 is ASCII 'B', the initial
# of Bothwire — the high nibble is drawn above the hub as the human sees it, the
# low nibble below as the agent sees it. Change this and the column redraws;
# keep it to one byte.
# ---------------------------------------------------------------------------
BYTE = 0x42

# ---------------------------------------------------------------------------
# GEOMETRY — all values on a 64x64 grid, centred on (32, 32).
#
# Caps are butt and joins are miter throughout. Round caps were tried and
# rejected: they turn the square wave into a chain of soft loops and kill the
# digital read. Do not "soften" these.
# ---------------------------------------------------------------------------
GEO = {
    # the hub: where the wire, the human and the agent meet
    "hub":        {"x": 25.0, "y": 25.0, "w": 14.0, "h": 14.0, "rx": 3.4},
    "hub_stroke": 2.2,
    "cursor":     {"x": 29.5, "y": 29.5, "w": 5.0, "h": 5.0, "rx": 1.1},

    # the wire: a serial square wave. Pulse rises on the left leg and falls on
    # the right — one pulse per direction, TX and RX.
    "wire_left":   "M25 32 H22.5 V28.6 H19 V32 H15.5",
    "wire_right":  "M39 32 H41.5 V35.4 H45 V32 H48.5",
    "wire_stroke": 2.2,

    # the paired endpoints. Hollow = the device under test, filled = Bothwire.
    "node_r":       3.2,
    "node_left_x":  11.5,
    "node_right_x": 52.5,

    # the bit column. One slot per bit; four above the hub, four below.
    "cell_w":       8.0,       # a '1' spans the full width
    "cell_h":       4.2,
    "cell_rx":      0.6,
    "cell_pitch":   4.7,
    "cell_x":       28.0,
    "zero_w":       3.0,       # the agent's '0' is a narrow bar
    "cell_stroke":  1.4,       # the human's '0' is an outlined frame
    "slot_top":     20.4,      # bottom-most slot above the hub, then upward
    "slot_bottom":  39.4,      # top-most slot below the hub, then downward
}

# ---------------------------------------------------------------------------
# PALETTE — pulled from bothwire-ui/src/styles.css. No new colours.
#
#   wire   the serial link, nodes, hub frame      --accent
#   human  the human's reading of the byte        --terminal-fg
#   agent  the agent's reading, and the cursor    --warn-amber
#
# Colour is reinforcement, not the message: the human/agent distinction is
# carried by form (outlined cells above, solid bars below) so it survives
# monochrome and print.
# ---------------------------------------------------------------------------
PALETTES = {
    "dark":  {"wire": "#4ec9b0", "human": "#f0f0f0", "agent": "#e0c050"},
    "light": {"wire": "#0a7d6e", "human": "#1e1e1e", "agent": "#b58900"},
    "mono":  {"wire": "currentColor", "human": "currentColor", "agent": "currentColor"},
    "adaptive": {"wire": "var(--wire)", "human": "var(--human)", "agent": "var(--agent)"},
}

ADAPTIVE_STYLE = """  <style>
    svg { --wire: var(--accent, #4ec9b0);
          --human: var(--terminal-fg, #f0f0f0);
          --agent: var(--warn-amber, #e0c050); }
    @media (prefers-color-scheme: light) {
      svg { --wire: var(--accent, #0a7d6e);
            --human: var(--terminal-fg, #1e1e1e);
            --agent: var(--warn-amber, #b58900); }
    }
  </style>
"""

WORDMARK_FONT_STACK = (
    "ui-monospace, 'SF Mono', SFMono-Regular, Menlo, "
    "'JetBrains Mono', Consolas, monospace"
)
WORDMARK = "bothwire"
TAGLINE = "SERIAL TERMINAL FOR EMBEDDED WORK"
# --fg-faint in styles.css, per theme.
TAGLINE_FILL = {"dark": "#9b9b9b", "light": "#646464"}
# The mark's ink starts 11.2 units in from the left edge. The tagline is the
# wider line and ends about 11 units from the right edge at this width, so the
# lockup sits centred in its box. Check it again if either line changes.
WORDMARK_W = 282
WORDMARK_MARGIN = 11


# ---------------------------------------------------------------------------
# Bit layout
# ---------------------------------------------------------------------------
def bit_slots(byte: int):
    """Return (upper, lower) lists of (y, bit), each ordered top to bottom.

    The high nibble goes above the hub and the low nibble below, so the byte
    reads top-to-bottom as MSB-first — the same order you would read it in a
    hex dump.
    """
    bits = [(byte >> i) & 1 for i in range(7, -1, -1)]  # MSB first
    pitch = GEO["cell_pitch"]

    # above: fill upward from the slot nearest the hub
    upper_y = [GEO["slot_top"] - pitch * i for i in range(4)][::-1]
    # below: fill downward from the slot nearest the hub
    lower_y = [GEO["slot_bottom"] + pitch * i for i in range(4)]

    return list(zip(upper_y, bits[:4])), list(zip(lower_y, bits[4:]))


# ---------------------------------------------------------------------------
# SVG emission
# ---------------------------------------------------------------------------
def _fmt(v: float) -> str:
    s = f"{v:.4f}".rstrip("0").rstrip(".")
    return s if s else "0"


def mark_body(pal: dict, byte: int = BYTE, indent: str = "  ") -> str:
    g, i = GEO, indent
    upper, lower = bit_slots(byte)
    hub, cur = g["hub"], g["cursor"]
    inset = g["cell_stroke"] / 2

    out = []
    out.append(f"""
{i}<!-- ================================================================
{i}     HORIZONTAL AXIS — the wire.
{i}     Two paired endpoints joined by a serial square wave. The pulse
{i}     rises on the left leg and falls on the right: full duplex.
{i}     ================================================================ -->
{i}<g fill="none" stroke="{pal['wire']}" stroke-width="{g['wire_stroke']}" stroke-linecap="butt" stroke-linejoin="miter">
{i}  <path d="{g['wire_left']}"/>
{i}  <path d="{g['wire_right']}"/>
{i}  <circle cx="{g['node_left_x']}" cy="32" r="{g['node_r']}"/>
{i}</g>
{i}<circle cx="{g['node_right_x']}" cy="32" r="{g['node_r']}" fill="{pal['wire']}"/>
""")

    hi = "".join(str(b) for _, b in upper)
    lo = "".join(str(b) for _, b in lower)

    # --- upper: the human's reading -----------------------------------------
    outlined = [y for y, b in upper if b == 0]
    filled = [y for y, b in upper if b == 1]
    out.append(f"""{i}<!-- ================================================================
{i}     VERTICAL AXIS, UPPER — the human's reading.
{i}     Terminal character cells. Outlined = 0, filled = 1.
{i}     Top to bottom: {' '.join(hi)}  (high nibble of {byte:#04x}).
{i}     ================================================================ -->
""")
    if outlined:
        out.append(f'{i}<g stroke="{pal["human"]}" stroke-width="{g["cell_stroke"]}" fill="none">\n')
        for y in outlined:
            out.append(
                f'{i}  <rect x="{_fmt(g["cell_x"] + inset)}" y="{_fmt(y + inset)}"'
                f' width="{_fmt(g["cell_w"] - 2 * inset)}" height="{_fmt(g["cell_h"] - 2 * inset)}"'
                f' rx="0.4"/>\n'
            )
        out.append(f"{i}</g>\n")
    for y in filled:
        out.append(
            f'{i}<rect x="{_fmt(g["cell_x"])}" y="{_fmt(y)}" width="{_fmt(g["cell_w"])}"'
            f' height="{_fmt(g["cell_h"])}" rx="{g["cell_rx"]}" fill="{pal["human"]}"/>\n'
        )

    # --- lower: the agent's reading ------------------------------------------
    out.append(f"""
{i}<!-- ================================================================
{i}     VERTICAL AXIS, LOWER — the agent's reading.
{i}     The same byte as raw bits. Narrow = 0, full = 1.
{i}     Top to bottom: {' '.join(lo)}  (low nibble of {byte:#04x}).
{i}     {byte:#04x} = {chr(byte)!r}.
{i}     ================================================================ -->
{i}<g fill="{pal['agent']}">
""")
    for y, b in lower:
        if b:
            out.append(
                f'{i}  <rect x="{_fmt(g["cell_x"])}" y="{_fmt(y)}" width="{_fmt(g["cell_w"])}"'
                f' height="{_fmt(g["cell_h"])}" rx="{g["cell_rx"]}"/>\n'
            )
        else:
            zx = g["cell_x"] + (g["cell_w"] - g["zero_w"]) / 2
            out.append(
                f'{i}  <rect x="{_fmt(zx)}" y="{_fmt(y)}" width="{_fmt(g["zero_w"])}"'
                f' height="{_fmt(g["cell_h"])}" rx="0.5"/>\n'
            )
    out.append(f"{i}</g>\n")

    # --- hub ------------------------------------------------------------------
    out.append(f"""
{i}<!-- ================================================================
{i}     HUB — the cursor. Where wire, human and agent meet.
{i}     ================================================================ -->
{i}<rect x="{hub['x']}" y="{hub['y']}" width="{hub['w']}" height="{hub['h']}" rx="{hub['rx']}" fill="none" stroke="{pal['wire']}" stroke-width="{g['hub_stroke']}"/>
{i}<rect x="{cur['x']}" y="{cur['y']}" width="{cur['w']}" height="{cur['h']}" rx="{cur['rx']}" fill="{pal['agent']}"/>
""")
    return "".join(out)


def icon_svg(pal_name: str, desc: str, byte: int = BYTE) -> str:
    pal = PALETTES[pal_name]
    style = ADAPTIVE_STYLE if pal_name == "adaptive" else ""
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64"'
        ' role="img" aria-labelledby="bothwire-title bothwire-desc">\n'
        "  <title id=\"bothwire-title\">Bothwire</title>\n"
        f"  <desc id=\"bothwire-desc\">{desc}</desc>\n"
        f"{style}"
        f"{mark_body(pal, byte)}"
        "</svg>\n"
    )


SMALL_SVG = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16" role="img" aria-labelledby="bothwire-title bothwire-desc">
  <title id="bothwire-title">Bothwire</title>
  <desc id="bothwire-desc">Small-size Bothwire mark, simplified for 16 to 24 pixel rendering: favicons, tray icons, tab strips.</desc>

  <!-- Hand-tuned for <= 24px; NOT a scale of the full mark. The eight-bit
       column collapses to two cells per arm and the square wave to a single
       step, because at this size the full mark turns to grey mush. The three
       load-bearing ideas survive: paired nodes, outlined-above /
       solid-below, and the hub. -->

  <g fill="none" stroke="{wire}" stroke-width="0.95" stroke-linecap="butt" stroke-linejoin="miter">
    <path d="M6.1 8 H4.9 V6.5 H3.5"/>
    <path d="M9.9 8 H11.1 V9.5 H12.5"/>
    <circle cx="2.35" cy="6.5" r="0.95"/>
  </g>
  <circle cx="13.65" cy="9.5" r="0.95" fill="{wire}"/>

  <rect x="6.6" y="1.5" width="2.8" height="1.35" rx="0.25" fill="{human}"/>
  <rect x="6.85" y="3.75" width="2.3" height="1.1" rx="0.2" fill="none" stroke="{human}" stroke-width="0.7"/>

  <rect x="6.6" y="11.15" width="2.8" height="1.35" rx="0.25" fill="{agent}"/>
  <rect x="7.45" y="13.4" width="1.1" height="1.2" rx="0.2" fill="{agent}"/>

  <rect x="6.1" y="6.1" width="3.8" height="3.8" rx="0.9" fill="none" stroke="{wire}" stroke-width="0.95"/>
  <rect x="7.3" y="7.3" width="1.4" height="1.4" rx="0.3" fill="{agent}"/>
</svg>
"""


# ---------------------------------------------------------------------------
# APP ICON — the dark mark on a dark rounded-rect tile.
#
# The free-standing mark is bg-agnostic only where the surface is dark: its
# human cells are --terminal-fg, which vanishes on a light Dock, Finder window
# or taskbar. An app icon cannot choose its background, so it carries its own.
# The tile is --bg; proportions follow the macOS icon grid (824/1024 tile,
# ~185/1024 corner radius). At this scale the mark spans about three quarters
# of the tile: much smaller reads timid, much larger crowds the corners. Below
# 32 px the tile is full-bleed and the mark unscaled — the margin costs more
# legibility than it buys.
# ---------------------------------------------------------------------------
APP_TILE_FILL = "#1e1e1e"
APP = {
    #        grid  tile inset  tile rx  mark scale
    "full":  (64.0, 6.25,      11.6,    0.76),
    "small": (16.0, 0.0,       3.6,     1.0),
}


def app_icon_svg(kind: str, body: str, desc: str) -> str:
    grid, inset, rx, scale = APP[kind]
    side = grid - 2 * inset
    shift = grid / 2 * (1 - scale)
    g = _fmt(grid)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {g} {g}" width="{g}" height="{g}"'
        ' role="img" aria-labelledby="bothwire-title bothwire-desc">\n'
        "  <title id=\"bothwire-title\">Bothwire</title>\n"
        f"  <desc id=\"bothwire-desc\">{desc}</desc>\n"
        f'  <rect x="{_fmt(inset)}" y="{_fmt(inset)}" width="{_fmt(side)}" height="{_fmt(side)}"'
        f' rx="{_fmt(rx)}" fill="{APP_TILE_FILL}"/>\n'
        f'  <g transform="translate({_fmt(shift)} {_fmt(shift)}) scale({_fmt(scale)})">\n'
        f"{body}"
        "  </g>\n"
        "</svg>\n"
    )


def _small_body(pal: dict) -> str:
    """The small mark's drawing, without its <svg> wrapper or prose."""
    inner = SMALL_SVG.format(**pal).split("-->\n", 1)[1].rsplit("</svg>", 1)[0]
    return "".join(f"  {ln}\n" if ln else "\n" for ln in inner.strip("\n").split("\n"))


def _lockup(theme: str, width: int, desc: str, notes: str, text: str, byte: int) -> str:
    """The mark and its two lines of text, shared by the live and outlined files."""
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 72" width="{width}" height="72" role="img" aria-labelledby="bothwire-title bothwire-desc">
  <title id="bothwire-title">Bothwire</title>
  <desc id="bothwire-desc">{desc}</desc>

{notes}
  <!-- ========== MARK ========== -->
  <g transform="translate(4,4)">
{mark_body(PALETTES[theme], byte, indent="    ")}  </g>

  <!-- ========== WORDMARK ==========
       Clear space left of the text = one node diameter. -->
{text}
</svg>
'''


def _wordmark_name(theme: str, outlined: bool = False) -> str:
    return ("bothwire-wordmark" + ("-light" if theme == "light" else "")
            + ("-outlined" if outlined else "") + ".svg")


def wordmark_svg(theme: str = "dark", byte: int = BYTE) -> str:
    notes = f'''  <!-- The text is live so it stays editable. Before shipping anywhere the
       font is not guaranteed (GitHub social card, press kit), run:
           ./generate.py wordmark-outline
       which writes {_wordmark_name(theme, True)} with the text as paths. -->
'''
    text = f'''  <text x="84" y="39" font-family="{WORDMARK_FONT_STACK}"
        font-size="29" font-weight="600" letter-spacing="1.4" fill="{PALETTES[theme]['human']}">{WORDMARK}</text>

  <text x="85" y="56" font-family="{WORDMARK_FONT_STACK}"
        font-size="8" letter-spacing="0.85" fill="{TAGLINE_FILL[theme]}">{TAGLINE}</text>'''
    return _lockup(
        theme, WORDMARK_W,
        f"Horizontal Bothwire lockup for {theme} backgrounds: the plus mark, the wordmark, "
        "and the tagline.",
        notes, text, byte)


def build_svgs(byte: int = BYTE) -> list[Path]:
    files = {
        "bothwire-icon.svg": icon_svg(
            "dark",
            "A plus-shaped mark. The horizontal axis is a serial link: a hollow node and "
            "a filled node joined by a square-wave signal. The vertical axis is the byte "
            f"{byte:#04x} rendered twice — as terminal character cells above, as raw bits below.",
            byte,
        ),
        "bothwire-icon-light.svg": icon_svg("light", "Light-theme variant of the Bothwire mark.", byte),
        "bothwire-icon-mono.svg": icon_svg(
            "mono",
            "Single-colour Bothwire mark. Inherits currentColor. The human/agent distinction "
            "survives without hue because it is carried by form: outlined cells above, "
            "solid bars below.",
            byte,
        ),
        "bothwire-icon-adaptive.svg": icon_svg(
            "adaptive",
            "Theme-adaptive Bothwire mark. Resolves the app's CSS custom properties when "
            "inlined; falls back to prefers-color-scheme when standalone.",
            byte,
        ),
        "bothwire-icon-small.svg": SMALL_SVG.format(**PALETTES["dark"]),
        "bothwire-icon-app.svg": app_icon_svg(
            "full", mark_body(PALETTES["dark"], byte, indent="    "),
            "Bothwire app icon: the dark-theme mark on a dark rounded-rect tile, so it "
            "reads on any Dock, Finder or taskbar background.",
        ),
        "bothwire-icon-app-small.svg": app_icon_svg(
            "small", _small_body(PALETTES["dark"]),
            "Small-size Bothwire app icon: the simplified mark on a dark tile, for 16 to "
            "24 pixel rendering.",
        ),
        **{_wordmark_name(t): wordmark_svg(t, byte) for t in TAGLINE_FILL},
    }
    written = []
    for name, content in files.items():
        p = HERE / name
        p.write_text(content)
        written.append(p)
        print(f"  wrote {name}")
    return written


# ---------------------------------------------------------------------------
# Raster
# ---------------------------------------------------------------------------
PNG_SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024]


def _cleanup(d: Path):
    """Best-effort removal of a scratch dir. Some mounts disallow unlink."""
    try:
        for f in d.iterdir():
            f.unlink()
        d.rmdir()
    except OSError:
        pass


def _need(mod: str, pkg: str):
    try:
        return __import__(mod)
    except ImportError:
        sys.exit(f"error: this step needs {pkg}.  pip install {pkg}")


def build_raster(byte: int = BYTE):
    cairosvg = _need("cairosvg", "cairosvg")
    out = DIST / "png"
    out.mkdir(parents=True, exist_ok=True)
    for size in PNG_SIZES:
        # below 32px the simplified mark is the correct artwork, not a scale
        src = HERE / ("bothwire-icon-small.svg" if size < 32 else "bothwire-icon.svg")
        dst = out / f"bothwire-{size}.png"
        cairosvg.svg2png(url=str(src), write_to=str(dst), output_width=size, output_height=size)
        print(f"  wrote png/{dst.name}  (from {src.name})")
    for name, src in (("bothwire-light", "bothwire-icon-light.svg"),
                      # outlined, so the PNG does not depend on installed fonts
                      ("bothwire-wordmark", _wordmark_name("dark", True)),
                      ("bothwire-wordmark-light", _wordmark_name("light", True))):
        dst = out / f"{name}.png"
        cairosvg.svg2png(url=str(HERE / src), write_to=str(dst), output_width=1024)
        print(f"  wrote png/{dst.name}")


# ---------------------------------------------------------------------------
# Platform icons
# ---------------------------------------------------------------------------
# PNG-based ICNS chunk types -> pixel size
ICNS_TYPES = {
    b"ic11": 32, b"ic12": 64, b"ic07": 128, b"ic13": 256,
    b"ic08": 256, b"ic14": 512, b"ic09": 512, b"ic10": 1024,
}
# macOS iconset filenames -> pixel size
ICONSET = {
    "icon_16x16.png": 16, "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32, "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128, "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256, "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512, "icon_512x512@2x.png": 1024,
}
# Tauri bundle expects these names in src-tauri/icons/
TAURI = {
    "32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512,
    "Square30x30Logo.png": 30, "Square44x44Logo.png": 44, "Square71x71Logo.png": 71,
    "Square89x89Logo.png": 89, "Square107x107Logo.png": 107, "Square142x142Logo.png": 142,
    "Square150x150Logo.png": 150, "Square284x284Logo.png": 284, "Square310x310Logo.png": 310,
    "StoreLogo.png": 50,
}


def _render(size: int, path: Path):
    import cairosvg
    src = HERE / ("bothwire-icon-app-small.svg" if size < 32 else "bothwire-icon-app.svg")
    cairosvg.svg2png(url=str(src), write_to=str(path), output_width=size, output_height=size)


def _write_icns(pngs: dict[int, Path], dst: Path):
    """Assemble an ICNS container by hand (works off-macOS)."""
    chunks = []
    for typ, size in ICNS_TYPES.items():
        data = pngs[size].read_bytes()
        chunks.append(typ + struct.pack(">I", len(data) + 8) + data)
    body = b"".join(chunks)
    dst.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)


def build_icons(byte: int = BYTE):
    _need("cairosvg", "cairosvg")
    Image = _need("PIL.Image", "pillow")
    from PIL import Image

    out = DIST / "icons"
    out.mkdir(parents=True, exist_ok=True)
    tmp = DIST / ".tmp"
    tmp.mkdir(parents=True, exist_ok=True)

    needed = sorted({*ICNS_TYPES.values(), *ICONSET.values(), *TAURI.values(),
                     16, 24, 32, 48, 64, 128, 256})
    pngs = {}
    for size in needed:
        p = tmp / f"{size}.png"
        _render(size, p)
        pngs[size] = p

    # --- .icns -------------------------------------------------------------
    iconset = out / "Bothwire.iconset"
    iconset.mkdir(exist_ok=True)
    for name, size in ICONSET.items():
        (iconset / name).write_bytes(pngs[size].read_bytes())
    icns = out / "icon.icns"
    try:
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(icns)],
                       check=True, capture_output=True)
        print("  wrote icons/icon.icns  (via iconutil)")
    except (FileNotFoundError, subprocess.CalledProcessError):
        _write_icns(pngs, icns)
        print("  wrote icons/icon.icns  (built directly; iconutil unavailable)")

    # --- .ico --------------------------------------------------------------
    ico = out / "icon.ico"
    ico_sizes = (16, 24, 32, 48, 64, 128, 256)
    Image.open(pngs[256]).save(
        ico, sizes=[(s, s) for s in ico_sizes],
        append_images=[Image.open(pngs[s]) for s in ico_sizes[:-1]])
    print("  wrote icons/icon.ico")

    # --- Tauri bundle set ---------------------------------------------------
    for name, size in TAURI.items():
        (out / name).write_bytes(pngs[size].read_bytes())
    print(f"  wrote icons/ Tauri bundle set ({len(TAURI)} PNGs)")

    _cleanup(tmp)

    print("\n  to adopt these as the app icon:")
    print("    cp logo/dist/icons/{icon.icns,icon.ico,*.png} bothwire-ui/src-tauri/icons/")


# ---------------------------------------------------------------------------
# Wordmark outlining
# ---------------------------------------------------------------------------
# Only fonts whose licence allows the outlines to be redistributed: the outlined
# wordmark is published. Not SF Mono or Menlo, which ship with macOS under
# Apple's licence.
MONO_FONT_CANDIDATES = [
    "/Library/Fonts/JetBrainsMono-SemiBold.ttf",
    "~/Library/Fonts/JetBrainsMono-SemiBold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/truetype/liberation2/LiberationMono-Bold.ttf",
]


def _find_font(explicit: str | None) -> Path:
    cands = [explicit] if explicit else MONO_FONT_CANDIDATES
    for c in cands:
        p = Path(c).expanduser()
        if p.exists():
            return p
    sys.exit("error: no monospace font found. Pass one with --font /path/to/Font.ttf")


def _text_paths(text, font_path, size, x, y, tracking, fill):
    from fontTools.ttLib import TTFont
    from fontTools.pens.svgPathPen import SVGPathPen

    font = TTFont(str(font_path), fontNumber=0)
    upem = font["head"].unitsPerEm
    scale = size / upem
    cmap = font.getBestCmap()
    gs = font.getGlyphSet()
    hmtx = font["hmtx"]

    parts, pen_x = [], x
    for ch in text:
        gname = cmap.get(ord(ch))
        if gname is None:
            pen_x += size * 0.6 + tracking
            continue
        pen = SVGPathPen(gs)
        gs[gname].draw(pen)
        d = pen.getCommands()
        if d:
            parts.append(
                f'  <path d="{d}" transform="translate({_fmt(pen_x)},{_fmt(y)}) '
                f'scale({_fmt(scale)},{_fmt(-scale)})" fill="{fill}"/>'
            )
        pen_x += hmtx[gname][0] * scale + tracking
    return "\n".join(parts), pen_x


def build_wordmark_outline(font_arg: str | None, byte: int = BYTE):
    _need("fontTools", "fonttools")
    font = _find_font(font_arg)
    notes = f'''  <!-- GENERATED by generate.py wordmark-outline -->
  <!-- Text outlined from: {font.name} -->
'''
    for theme, faint in TAGLINE_FILL.items():
        word, word_end = _text_paths(WORDMARK, font, 29, 84, 39, 1.4, PALETTES[theme]["human"])
        tag, tag_end = _text_paths(TAGLINE, font, 8, 85, 56, 0.85, faint)
        # the box has to clear whichever run is wider — with a wide font the
        # tagline can outrun the width chosen for the live text
        width = max(WORDMARK_W, round(max(word_end, tag_end)) + WORDMARK_MARGIN)
        dst = HERE / _wordmark_name(theme, True)
        dst.write_text(_lockup(
            theme, width,
            f"Horizontal Bothwire lockup for {theme} backgrounds with the text converted to "
            "outlines. Font-independent.",
            notes, f"{word}\n\n{tag}", byte))
        print(f"  wrote {dst.name}  (outlined from {font.name})")
    if "DejaVu" in font.name or "Liberation" in font.name:
        print("  note: that is a fallback font. For the intended look, re-run with")
        print("        --font /path/to/JetBrainsMono-SemiBold.ttf")


# ---------------------------------------------------------------------------
# Contact sheet
# ---------------------------------------------------------------------------
def build_sheet():
    cairosvg = _need("cairosvg", "cairosvg")
    _need("PIL.Image", "pillow")
    from PIL import Image, ImageDraw

    DIST.mkdir(parents=True, exist_ok=True)
    W, H = 1200, 900
    s = Image.new("RGB", (W, H), (30, 30, 30))
    d = ImageDraw.Draw(s)
    d.rectangle([0, 560, W, H], fill=(255, 255, 255))
    tmp = DIST / ".sheet"
    tmp.mkdir(exist_ok=True)

    def put(f, size, x, y, square=True):
        p = tmp / f"{Path(f).stem}-{size}.png"
        cairosvg.svg2png(url=str(HERE / f), write_to=str(p),
                         output_width=size, output_height=size if square else None)
        im = Image.open(p).convert("RGBA")
        s.paste(im, (x, y), im)

    d.text((30, 20), "DARK  #1e1e1e", fill=(160, 160, 160))
    put("bothwire-icon.svg", 200, 30, 50)
    for size, x, y in [(96, 270, 102), (64, 400, 118), (48, 490, 126), (32, 560, 134)]:
        put("bothwire-icon.svg", size, x, y)
    d.text((270, 60), "primary  96 / 64 / 48 / 32", fill=(120, 120, 120))
    d.text((640, 60), "small variant  32 / 24 / 16", fill=(120, 120, 120))
    for size, x, y in [(32, 650, 134), (24, 700, 138), (16, 740, 142)]:
        put("bothwire-icon-small.svg", size, x, y)
    d.text((820, 60), "mono", fill=(120, 120, 120))
    put("bothwire-icon-mono.svg", 96, 850, 102)

    put(_wordmark_name("dark", True), 520, 30, 300, square=False)

    d.text((30, 580), "LIGHT #ffffff", fill=(90, 90, 90))
    put("bothwire-icon-light.svg", 200, 30, 610)
    for size, x, y in [(96, 270, 662), (64, 400, 678), (48, 490, 686), (32, 560, 694)]:
        put("bothwire-icon-light.svg", size, x, y)
    put(_wordmark_name("light", True), 520, 640, 644, square=False)

    dst = DIST / "contact-sheet.png"
    s.save(dst)
    _cleanup(tmp)
    print(f"  wrote dist/{dst.name}")


# ---------------------------------------------------------------------------
# ---------------------------------------------------------------------------
# Animation — the moving mark at the top of the README
#
# One bit per tick: the square wave moves half a period to the right, the bits
# move down one slot, and both rest. The byte repeats, so the loop has no seam,
# and the first frame is the still mark.
# ---------------------------------------------------------------------------
ANIM = {
    "px": 256,            # shown at 96, so sharp on high-density screens
    "frame_ms": 40,
    "tick_frames": 12,    # 480 ms per bit,
    "move_frames": 6,     # of which this many move and the others rest
    "hidden_slots": 3,    # slots the column passes behind the hub
    "colors": 128,
}
# GIF has no partial transparency, so edges are blended into the page colour
# they will be shown on: GitHub's, per theme.
ANIM_MATTE = {"dark": "#0d1117", "light": "#ffffff"}


def _anim_wire(x0: float, x1: float, shift: float) -> str:
    """The signal from x0 to x1, moved right by `shift`. Period 15 units."""
    mid, high, low = 32, 28.6, 35.4

    def level(x):
        p = (x - 19 - shift) % 15
        return high if p < 3.5 else low if 7.5 <= p < 11 else mid

    edges = sorted(x for k in range(-6, 7) for e in (0, 3.5, 7.5, 11)
                   if x0 < (x := 19 + shift + 15 * k + e) < x1)
    d = f"M{x0} {mid} V{level(x0 + 1e-6)}"
    for x in edges:
        d += f" H{x:.3f} V{level(x + 1e-6)}"
    return d + f" H{x1} V{mid}"


def _anim_frame(pal: dict, matte: str, bits: list[int], ticks: float) -> str:
    g, cx = GEO, 32
    whole = int(ticks + 1e-9)
    part = max(0.0, ticks - whole)
    pitch, h = g["cell_pitch"], g["cell_h"]
    top = g["slot_top"] - 3 * pitch
    last = 7 + ANIM["hidden_slots"]
    upper = lower = ""
    for k in range(-1, last + 1):
        bit = bits[(k - whole) % 8]
        alpha = part if k == -1 else 1 - part if k == last else 1
        y = top + (k + part) * pitch
        if y < g["hub"]["y"]:
            if bit:
                c = (f'<rect x="{g["cell_x"]}" y="{y:.3f}" width="{g["cell_w"]}" height="{h}" '
                     f'rx="{g["cell_rx"]}" fill="{pal["human"]}"/>')
            else:
                sw = g["cell_stroke"]
                c = (f'<rect x="{g["cell_x"] + sw / 2}" y="{y + sw / 2:.3f}" width="{g["cell_w"] - sw}" '
                     f'height="{h - sw}" rx="0.4" fill="none" stroke="{pal["human"]}" stroke-width="{sw}"/>')
            upper += f'<g opacity="{alpha:.3f}">{c}</g>'
        y = g["slot_bottom"] + (k - 4 - ANIM["hidden_slots"] + part) * pitch
        if y + h > g["hub"]["y"] + g["hub"]["h"]:
            w, rx = (g["cell_w"], g["cell_rx"]) if bit else (g["zero_w"], 0.5)
            lower += (f'<rect x="{cx - w / 2}" y="{y:.3f}" width="{w}" height="{h}" rx="{rx}" '
                      f'fill="{pal["agent"]}" opacity="{alpha:.3f}"/>')
    hub, cur, shift = g["hub"], g["cursor"], 7.5 * ticks
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
<defs><clipPath id="t"><rect width="64" height="25"/></clipPath><clipPath id="b"><rect y="39" width="64" height="25"/></clipPath>
<clipPath id="l"><rect width="25" height="64"/></clipPath><clipPath id="r"><rect x="39" width="25" height="64"/></clipPath></defs>
<rect width="64" height="64" fill="{matte}"/>
<g fill="none" stroke="{pal["wire"]}" stroke-width="{g["wire_stroke"]}">
<path clip-path="url(#l)" d="M15.5 32 H16.6 {_anim_wire(16.6, 28, shift)}"/>
<path clip-path="url(#r)" d="{_anim_wire(36, 47.4, shift)} H48.5"/>
<circle cx="{g["node_left_x"]}" cy="32" r="{g["node_r"]}"/></g>
<circle cx="{g["node_right_x"]}" cy="32" r="{g["node_r"]}" fill="{pal["wire"]}"/>
<g clip-path="url(#t)">{upper}</g><g clip-path="url(#b)">{lower}</g>
<rect x="{hub["x"]}" y="{hub["y"]}" width="{hub["w"]}" height="{hub["h"]}" rx="{hub["rx"]}" fill="none" stroke="{pal["wire"]}" stroke-width="{g["hub_stroke"]}"/>
<rect x="{cur["x"]}" y="{cur["y"]}" width="{cur["w"]}" height="{cur["h"]}" rx="{cur["rx"]}" fill="{pal["agent"]}"/>
</svg>'''


def build_animation(byte: int = BYTE):
    cairosvg = _need("cairosvg", "cairosvg")
    _need("PIL", "pillow")
    from io import BytesIO
    from PIL import Image, ImageChops

    bits = [(byte >> (7 - i)) & 1 for i in range(8)]
    # The repeating byte must show its low half below the hub at rest. That
    # depends on the byte and the hidden slots; it holds for 0x42.
    if any(bits[(k + ANIM["hidden_slots"]) % 8] != bits[k] for k in range(4, 8)):
        sys.exit(f"error: {byte:#04x} does not line up on both sides of the hub when it moves")

    def rgb(c):
        return [int(c[i:i + 2], 16) for i in (1, 3, 5)]

    n, px = ANIM["tick_frames"], ANIM["px"]
    for theme, matte in ANIM_MATTE.items():
        pal, frames = PALETTES[theme], []
        for i in range(8 * n):
            tick, r = divmod(i, n)
            t = max(0.0, (r - (n - ANIM["move_frames"])) / ANIM["move_frames"])
            svg = _anim_frame(pal, matte, bits, tick + t * t * t * (t * (6 * t - 15) + 10))
            png = cairosvg.svg2png(svg.encode(), output_width=px, output_height=px)
            frames.append(Image.open(BytesIO(png)).convert("RGB"))

        # One palette for every frame, with the mark's own colours exact.
        strip = Image.new("RGB", (px * n, px))
        for i in range(n):
            strip.paste(frames[n + i], (px * i, 0))
        table = strip.quantize(ANIM["colors"], method=Image.Quantize.MEDIANCUT)
        flat = table.getpalette()[:3 * ANIM["colors"]]
        cols = [flat[i:i + 3] for i in range(0, len(flat), 3)]
        fixed = [rgb(matte)] + [rgb(pal[k]) for k in ("wire", "human", "agent")]
        cols = fixed + [c for c in cols if c not in fixed][:ANIM["colors"] - len(fixed)]
        table.putpalette([v for c in cols for v in c])
        page = Image.new("RGB", (px, px), matte)
        out = []
        for f in frames:
            q = f.quantize(palette=table, dither=Image.Dither.NONE)
            # Pillow may pick a near neighbour of the page colour. Those pixels
            # must be the transparent entry, or the mark sits on a faint square.
            q.paste(0, mask=ImageChops.difference(f, page).convert("L").point(lambda v: 255 * (v == 0)))
            out.append(q)

        name = f"bothwire-icon-animated{'' if theme == 'dark' else '-' + theme}.gif"
        out[0].save(HERE / name, save_all=True, append_images=out[1:], loop=0,
                    duration=ANIM["frame_ms"], transparency=0, disposal=2)
        print(f"  wrote {name}")


def main():
    ap = argparse.ArgumentParser(
        description="Bothwire logo generator.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__)
    ap.add_argument("step", nargs="?", default="all",
                    choices=["all", "svg", "raster", "icons", "wordmark-outline", "sheet", "animate"])
    ap.add_argument("--byte", default=hex(BYTE),
                    help="the byte drawn on the vertical axis (default 0x42, ASCII 'B')")
    ap.add_argument("--font", help="font file for wordmark-outline")
    a = ap.parse_args()

    byte = int(a.byte, 0)
    if not 0 <= byte <= 0xFF:
        sys.exit("error: --byte must fit in one byte")

    steps = ["svg", "raster", "icons", "sheet"] if a.step == "all" else [a.step]
    for step in steps:
        print(f"\n{step}:")
        try:
            if step == "svg":
                build_svgs(byte)
            elif step == "raster":
                build_raster(byte)
            elif step == "icons":
                build_icons(byte)
            elif step == "wordmark-outline":
                build_wordmark_outline(a.font, byte)
            elif step == "sheet":
                build_sheet()
            elif step == "animate":
                build_animation(byte)
        except SystemExit as e:
            if a.step != "all":
                raise
            print(f"  skipped — {e}")
    print()


if __name__ == "__main__":
    main()
