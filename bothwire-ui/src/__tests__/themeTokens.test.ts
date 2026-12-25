// Stylesheet-level guards for the theme token set (gh #180).
//
// These read styles.css directly rather than going through jsdom, because the
// point is what ships in the file: jsdom doesn't apply stylesheets, so a
// missing token or an illegible colour would sail past every component test.

import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { THEMES } from "../theme";

// `import.meta.url` is an http:// URL under the jsdom environment, so resolve
// from the project root (vitest's cwd) instead.
// Git for Windows checks the file out with CRLF.
const CSS = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8").replaceAll("\r\n", "\n");

/** Extract the declarations of a top-level rule by its exact selector. */
function block(selector: string): string {
  const start = CSS.indexOf(`${selector} {`);
  if (start === -1) throw new Error(`selector not found: ${selector}`);
  const end = CSS.indexOf("\n}", start);
  return CSS.slice(start, end);
}

function tokens(selector: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of block(selector).matchAll(/^\s*(--[a-z0-9-]+):\s*([^;]+);/gm)) {
    out[m[1]] = m[2].trim();
  }
  return out;
}

const DARK = ":root";
const LIGHT = ':root[data-theme="light"]';

/** Every `:root[data-theme="…"]` override block present in the stylesheet. */
function overrideBlockNames(): string[] {
  return [...CSS.matchAll(/^:root\[data-theme="([a-z0-9-]+)"\] \{/gm)].map(
    (m) => m[1]
  );
}

/** Selector for a named theme. "dark" is the base `:root` block itself. */
function selectorFor(name: string): string {
  return name === "dark" ? DARK : `:root[data-theme="${name}"]`;
}

const ANSI_TOKENS = [
  "--ansi-black",
  "--ansi-red",
  "--ansi-green",
  "--ansi-yellow",
  "--ansi-blue",
  "--ansi-magenta",
  "--ansi-cyan",
  "--ansi-white",
  "--ansi-bright-black",
  "--ansi-bright-red",
  "--ansi-bright-green",
  "--ansi-bright-yellow",
  "--ansi-bright-blue",
  "--ansi-bright-magenta",
  "--ansi-bright-cyan",
  "--ansi-bright-white",
];

function relativeLuminance(hex: string): number {
  // Shorthand has to be expanded, not sliced: `#fff` sliced in pairs yields
  // "ff", "f", "" and a NaN luminance that silently poisons every comparison.
  // The ANSI palette is written long-form throughout, so nothing hit this until
  // the chrome tokens — half of which are `#fff`, `#888`, `#333` — arrived.
  const raw = hex.trim().replace("#", "");
  const h = raw.length === 3 ? [...raw].map((c) => c + c).join("") : raw;
  const channels = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
  const linear = channels.map((c) =>
    c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  );
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [relativeLuminance(a), relativeLuminance(b)].sort(
    (x, y) => y - x
  );
  return (hi + 0.05) / (lo + 0.05);
}

describe("theme tokens", () => {
  // Without color-scheme the engine keeps painting UA surfaces — scrollbars,
  // <select> popups, focus rings — in the wrong scheme, which is most of what
  // made light mode look broken.
  it("declares color-scheme in both themes", () => {
    expect(block(DARK)).toMatch(/color-scheme:\s*dark/);
    expect(block(LIGHT)).toMatch(/color-scheme:\s*light/);
  });

  it("defines every token in both themes", () => {
    const dark = Object.keys(tokens(DARK)).sort();
    const light = Object.keys(tokens(LIGHT)).sort();
    expect(light).toEqual(dark);
  });

  // gh #181 — the registry is the list of themes the app will actually apply,
  // so every registered theme needs a complete block and every block needs to
  // be registered. Either half missing ships a theme that renders wrong.
  describe("registry ↔ stylesheet", () => {
    it("has a complete token set for every registered theme", () => {
      const base = Object.keys(tokens(DARK)).sort();
      for (const theme of THEMES) {
        const defined = Object.keys(tokens(selectorFor(theme.name))).sort();
        expect(defined, `theme "${theme.name}" token set differs from the base`).toEqual(
          base
        );
      }
    });

    it("registers every theme block that exists in the stylesheet", () => {
      const registered = new Set(THEMES.map((t) => t.name));
      for (const name of overrideBlockNames()) {
        expect(
          registered.has(name),
          `styles.css defines [data-theme="${name}"] but THEMES does not list it`
        ).toBe(true);
      }
    });

    it("declares color-scheme matching each theme's appearance", () => {
      for (const theme of THEMES) {
        expect(
          block(selectorFor(theme.name)),
          `theme "${theme.name}" must declare color-scheme: ${theme.appearance}`
        ).toMatch(new RegExp(`color-scheme:\\s*${theme.appearance}`));
      }
    });

    it("keeps every theme's ANSI palette legible on its own canvas", () => {
      for (const theme of THEMES) {
        const t = tokens(selectorFor(theme.name));
        const bg = t["--terminal-bg"];
        // ANSI black is conventionally near-background on dark themes.
        const exempt =
          theme.appearance === "dark"
            ? new Set(["--ansi-black", "--ansi-bright-black"])
            : new Set<string>();
        const floor = theme.appearance === "light" ? 4.5 : 3;
        for (const token of ANSI_TOKENS) {
          if (exempt.has(token)) continue;
          const ratio = contrast(t[token], bg);
          expect(
            ratio,
            `${theme.name}: ${token} (${t[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
          ).toBeGreaterThanOrEqual(floor);
        }
      }
    });
  });

  it("defines the full ANSI palette in both themes", () => {
    const dark = tokens(DARK);
    const light = tokens(LIGHT);
    for (const token of ANSI_TOKENS) {
      expect(dark[token], `dark is missing ${token}`).toMatch(/^#[0-9a-f]{6}$/i);
      expect(light[token], `light is missing ${token}`).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });

  it("keeps every light ANSI colour legible on the light canvas", () => {
    const light = tokens(LIGHT);
    const bg = light["--terminal-bg"];
    for (const token of ANSI_TOKENS) {
      const ratio = contrast(light[token], bg);
      expect(
        ratio,
        `${token} (${light[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("keeps dark ANSI colours legible, black excepted by convention", () => {
    const dark = tokens(DARK);
    const bg = dark["--terminal-bg"];
    // ANSI black is meant to sit near the background — programs use it as one —
    // so it and its bright pair are deliberately exempt.
    const exempt = new Set(["--ansi-black", "--ansi-bright-black"]);
    for (const token of ANSI_TOKENS) {
      if (exempt.has(token)) continue;
      const ratio = contrast(dark[token], bg);
      expect(
        ratio,
        `${token} (${dark[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
      ).toBeGreaterThanOrEqual(3);
    }
  });

  it("keeps the hex byte palette legible on the pane background", () => {
    for (const [name, selector] of [
      ["dark", DARK],
      ["light", LIGHT],
    ] as const) {
      const t = tokens(selector);
      const bg = t["--surface-1"];
      for (const token of ["--hex-printable", "--hex-control", "--hex-high"]) {
        const ratio = contrast(t[token], bg);
        expect(
          ratio,
          `${name} ${token} (${t[token]}) is ${ratio.toFixed(2)}:1 on ${bg}`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  // ── Chrome contrast (gh #273) ─────────────────────────────────────────────
  //
  // The ANSI checks above cover the *terminal*; nothing covered the app's own
  // text, so `--fg-faint` on `--surface-3` was never measured and eleven
  // elements sat under the WCAG AA floor. axe found them in e2e, which is a
  // slow and late place to learn it — a contrast rule belongs where the tokens
  // are.

  /** Every surface an app foreground is painted on. */
  const SURFACES = ["--bg", "--surface-1", "--surface-3", "--surface-4", "--surface-5"];

  /**
   * Foregrounds that carry real text, and must be readable on any of them.
   *
   * `--fg-disabled` is deliberately absent: WCAG 1.4.3 exempts inactive
   * controls, and it is now reserved for exactly those. It used to carry every
   * hint and empty state in the app, which is what put the eleven elements
   * under the floor — the fix was moving them to `--fg-faint`, so the rule that
   * keeps them there is this one plus the fact that nothing else may use it.
   */
  const TEXT_FOREGROUNDS = ["--fg-bright", "--fg", "--fg-muted", "--fg-faint"];

  it("keeps every text foreground above 4.5:1 on every surface, in both themes", () => {
    for (const [name, selector] of [
      ["dark", DARK],
      ["light", LIGHT],
    ] as const) {
      const t = tokens(selector);
      for (const fg of TEXT_FOREGROUNDS) {
        for (const bg of SURFACES) {
          const ratio = contrast(t[fg], t[bg]);
          expect(
            ratio,
            `${name}: ${fg} (${t[fg]}) is ${ratio.toFixed(2)}:1 on ${bg} (${t[bg]})`
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });

  /**
   * A list row's selected or hovered state, and the text in it: [row, texts].
   * The colours are read from these rules, so a rule that goes missing fails too.
   * --list-active is not in SURFACES: --fg-faint is too faint on it (4.25:1 in
   * dark), so secondary text steps up to --fg-muted while its row is selected.
   */
  const ROW_STATES: [string, string[]][] = [
    [".sidebar-session.selected", [".sidebar-session.selected .session-baud"]],
    [".sidebar-session:hover", [".session-baud"]],
    [
      ".macro-editor-item.selected",
      [".macro-editor-item-name", ".macro-editor-item.selected .macro-editor-item-meta"],
    ],
    [".macro-editor-item:hover", [".macro-editor-item-name", ".macro-editor-item-meta"]],
    [".macro-list-item:hover", [".macro-list-item-name", ".macro-list-item-shortcut"]],
    [
      ".profile-item:hover",
      [
        ".profile-item-name",
        ".profile-item-details",
        ".profile-item-last-used",
        ".profile-delete-text",
      ],
    ],
    [".home-row:hover:not(:disabled)", [".home-row", ".home-row-meta", ".home-row-when"]],
    [".batch-row:hover", [".batch-row"]],
    [".batch-folder-label:hover", [".batch-folder-label:hover"]],
    [
      ".decoder-message-header:hover",
      [".decoder-timestamp", ".decoder-summary", ".hex-dir-tx", ".hex-dir-rx"],
    ],
    [
      ".traffic-row:hover",
      [".traffic-time", ".traffic-hex", ".traffic-ascii", ".dir-a-to-b", ".dir-b-to-a"],
    ],
    [".context-menu-item:hover", [".context-menu-item:hover"]],
  ];

  /** The token a rule sets `property` to. The selector must be the whole rule's. */
  function tokenOf(selector: string, property: "color" | "background"): string {
    const start = CSS.indexOf(`\n${selector} {`);
    const rule = start === -1 ? "" : CSS.slice(start, CSS.indexOf("}", start));
    const token = new RegExp(`[\\s;{]${property}: var\\((--[\\w-]+)\\)`).exec(rule)?.[1];
    if (!token) throw new Error(`"${selector}" does not set its own ${property}`);
    return token;
  }

  it.each(ROW_STATES)("keeps the text of %s legible in every theme", (row, texts) => {
    const bg = tokenOf(row, "background");
    for (const theme of THEMES) {
      const t = tokens(selectorFor(theme.name));
      for (const text of texts) {
        const fg = tokenOf(text, "color");
        const ratio = contrast(t[fg], t[bg]);
        expect(
          ratio,
          `${theme.name}: ${text} (${fg}) is ${ratio.toFixed(2)}:1 on ${bg}`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  /**
   * Text on a filled button, badge or box, and coloured text on a pane:
   * [background, texts], read the same way (gh #455). Buttons are listed at rest
   * and under the mouse; none has a style of its own for focus or while pressed.
   */
  const FILLS: [string, string[]][] = [
    // Buttons
    [".btn-connect", [".btn-connect"]],
    [".btn-connect:hover:not(:disabled)", [".btn-connect"]],
    [".btn-delete-yes", [".btn-delete-yes"]],
    [".btn-delete-yes:hover", [".btn-delete-yes"]],
    [".btn-cancel", [".btn-cancel"]],
    [".btn-cancel:hover", [".btn-cancel"]],
    [".segmented-btn", [".segmented-btn"]],
    [".segmented-btn:hover", [".segmented-btn:hover"]],
    [".segmented-btn.active", [".segmented-btn.active"]],
    [".modbus-mode-btn.active", [".modbus-mode-btn.active"]],
    [".modbus-read-btn", [".modbus-read-btn"]],
    [".modbus-read-btn:hover:not(:disabled)", [".modbus-read-btn"]],
    [".toolbar-btn", [".toolbar-btn", ".toolbar-btn.active", ".router-emergency-btn"]],
    [".toolbar-btn:hover:not(:disabled)", [".toolbar-btn", ".toolbar-btn.active:hover:not(:disabled)"]],
    [".router-emergency-btn:hover", [".router-emergency-btn:hover"]],
    ['.toolbar-toggle[aria-pressed="true"]', ['.toolbar-toggle[aria-pressed="true"]']],
    [".keybinding-key", [".keybinding-key", ".keybinding-key.conflict"]],
    [".keybinding-key.recording", [".keybinding-key.recording"]],
    // Badges and message boxes
    [".status-throttled", [".status-throttled"]],
    [".status-driven", [".status-driven"]],
    [".router-state-idle", [".router-state-idle"]],
    [".router-state-running", [".router-state-running"]],
    [".router-state-paused", [".router-state-paused"]],
    [".router-state-stopped", [".router-state-stopped"]],
    [".router-state-error", [".router-state-error"]],
    [".script-panel-error", [".script-panel-error"]],
    [".batch-error", [".batch-error"]],
    [".modbus-error", [".modbus-error"]],
    [
      ".script-breakpoint-banner",
      [".script-breakpoint-banner", ".script-breakpoint-banner-text strong"],
    ],
    // Marks and coloured text
    [".hex-view", [".hex-dir-tx", ".hex-dir-rx"]],
    [".hex-view-toolbar", [".hex-tx-dot", ".hex-rx-dot"]],
    [".decoder-pane", [".hex-dir-tx", ".hex-dir-rx"]],
    [".decoder-fields", [".decoder-field-name", ".decoder-field-value"]],
    [".router-counters", [".router-counter.a-to-b", ".router-counter.b-to-a"]],
    [
      ".activity-panel",
      [
        ".activity-session",
        ".activity-action",
        ".activity-panel-error",
        ".activity-entry.failed .activity-action,\n.activity-entry.failed .activity-detail",
      ],
    ],
    [
      ".modbus-frame-log",
      ["cyan", "green", "yellow", "gray"].map((c) => `.modbus-frame-${c} .modbus-frame-summary`),
    ],
    [
      ".script-panel-log",
      ["info", "warning", "error", "pass", "fail", "stdout", "stderr"]
        .map((l) => `.script-log-line.level-${l} .script-log-level`)
        .concat(["error", "pass", "fail", "stdout", "stderr"].map((l) => `.script-log-line.level-${l}`)),
    ],
    [
      ".script-panel-editor",
      ["keyword", "string", "comment", "number", "decorator", "builtin"].map((k) => `.py-${k}`),
    ],
    [".script-panel-editor-gutter", [".script-panel-editor-gutter"]],
    [".batch-select-bar", [".batch-select-bar button"]],
    [".batch-progress-bar", [".tally-pass", ".tally-fail"]],
    [".dialog", [".settings-error"]],
    // The webview's own placeholder grey is 2.35:1 on a white field.
    [".form-input", ["::placeholder"]],
    [".decoder-search", ["::placeholder"]],
  ];

  it.each(FILLS)("keeps the text on %s legible in every theme", (fill, texts) => {
    const bg = tokenOf(fill, "background");
    for (const theme of THEMES) {
      const t = tokens(selectorFor(theme.name));
      for (const text of texts) {
        const fg = tokenOf(text, "color");
        const ratio = contrast(t[fg], t[bg]);
        expect(
          ratio,
          `${theme.name}: ${text} (${fg}) is ${ratio.toFixed(2)}:1 on ${bg}`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("keeps a pressed toolbar toggle legible under the mouse", () => {
    // Its hover is a filter, which brightens the text and the fill alike.
    const amount = Number(
      /\[aria-pressed="true"\]:hover:not\(:disabled\) \{[^}]*brightness\(([\d.]+)\)/.exec(CSS)?.[1]
    );
    const brighten = (hex: string) =>
      "#" +
      (hex.length === 4 ? [...hex.slice(1)].map((c) => c + c) : hex.slice(1).match(/../g)!)
        .map((c) => Math.min(255, Math.round(parseInt(c, 16) * amount)))
        .map((c) => c.toString(16).padStart(2, "0"))
        .join("");
    for (const theme of THEMES) {
      const t = tokens(selectorFor(theme.name));
      const ratio = contrast(brighten(t["--accent-fg"]), brighten(t["--accent"]));
      expect(ratio, `${theme.name}: ${ratio.toFixed(2)}:1`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("keeps the reason a transfer failed legible", () => {
    // Coloured in code. The box is --surface-4, as is the dialog.
    for (const [file, testId] of [
      ["TransferProgress", "transfer-error-message"],
      ["TransferDialog", "transfer-error"],
    ]) {
      const source = readFileSync(resolve(process.cwd(), `src/components/${file}.tsx`), "utf8");
      const element = source
        .split(/<div\b/)
        .find((part) => part.includes(`data-testid="${testId}"`));
      const fg = /color: "var\((--[\w-]+)\)"/.exec(element ?? "")?.[1];
      expect(fg, `${file}: no colour found`).toBeDefined();
      for (const theme of THEMES) {
        const t = tokens(selectorFor(theme.name));
        const ratio = contrast(t[fg!], t["--surface-4"]);
        expect(ratio, `${theme.name}: ${fg} is ${ratio.toFixed(2)}:1`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("keeps every decoder name colour legible, on a hovered message too", () => {
    // These are picked in code, by the colour name a decoder gives.
    const source = readFileSync(resolve(process.cwd(), "src/components/DecoderPane.tsx"), "utf8");
    const palette = [...source.matchAll(/^ {4}(\w+): readToken\("(--[\w-]+)"/gm)];
    expect(palette.length).toBeGreaterThan(0);
    for (const row of [".decoder-pane", ".decoder-message-header:hover"]) {
      const bg = tokenOf(row, "background");
      for (const theme of THEMES) {
        const t = tokens(selectorFor(theme.name));
        for (const [, name, fg] of palette) {
          const ratio = contrast(t[fg], t[bg]);
          expect(
            ratio,
            `${theme.name}: ${name} (${fg}) is ${ratio.toFixed(2)}:1 on ${bg}`
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });

  it("does not fade the second line of a session with opacity", () => {
    // At 0.6 a dropped session's line was at most 3.3:1, selected or not, which
    // the tokens above cannot show.
    const fading = [...CSS.matchAll(/^([^{}\n]*\.session-baud) \{[^}]*opacity:/gm)].map((m) => m[1]);
    expect(fading).toEqual([]);
  });

  it("keeps the foreground ramp monotonic, so the hierarchy is real", () => {
    // bright > fg > muted > faint in contrast against the canvas. Without this
    // a "fix" could raise --fg-faint past --fg-muted and the two de-emphasis
    // levels would swap without anything noticing.
    for (const [name, selector] of [
      ["dark", DARK],
      ["light", LIGHT],
    ] as const) {
      const t = tokens(selector);
      const bg = t["--bg"];
      const ramp = TEXT_FOREGROUNDS.map((f) => contrast(t[f], bg));
      for (let i = 1; i < ramp.length; i++) {
        expect(
          ramp[i],
          `${name}: ${TEXT_FOREGROUNDS[i]} is not fainter than ${TEXT_FOREGROUNDS[i - 1]}`
        ).toBeLessThan(ramp[i - 1]);
      }
    }
  });

  it("keeps the status bar legible in each of its states", () => {
    // A connected bar is --accent-blue in both themes, so this pair is not covered by
    // the surface matrix above — and it was the last four of the eleven. White
    // clears the floor by 0.01, which is exactly why it needs a test: nudging
    // --accent-blue a shade darker is an invisible way to break it.
    for (const [name, selector] of [
      ["dark", DARK],
      ["light", LIGHT],
    ] as const) {
      const t = tokens(selector);
      for (const bg of ["--accent-blue", "--status-lost-bg", "--status-retry-bg"]) {
        const ratio = contrast(t["--status-fg"], t[bg]);
        expect(
          ratio,
          `${name}: --status-fg (${t["--status-fg"]}) is ${ratio.toFixed(2)}:1 on ${bg} (${t[bg]})`
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("tells a lit modem light from an unlit one on every status bar", () => {
    // An unlit one shows the bar through its ring, so the fill is the whole cue.
    const fill = tokenOf(".modem-led.active::before", "background");
    for (const theme of THEMES) {
      const t = tokens(selectorFor(theme.name));
      for (const bar of ["--accent-blue", "--status-lost-bg", "--status-retry-bg"]) {
        const ratio = contrast(t[fill], t[bar]);
        expect(
          ratio,
          `${theme.name}: ${fill} is ${ratio.toFixed(2)}:1 on ${bar}`
        ).toBeGreaterThanOrEqual(3);
      }
    }
  });

  it("does not de-emphasise anything on the status bar with opacity", () => {
    // Opacity is the failure a token audit cannot see: the composited colour
    // exists only at paint time, so no amount of measuring the tokens finds it.
    // On a bar that clears 4.5:1 by 0.01, every alpha below 1 fails — 0.85
    // measured 3.69:1 and 0.5 measured 2.22:1 (gh #273).
    const start = CSS.indexOf("/* ── Status Bar ── */");
    expect(start, "status bar section marker not found").toBeGreaterThan(-1);
    // To the next top-level section comment, so `.modem-led` is in scope too —
    // it was the last three of the eleven, one section below the first four.
    const nextSection = CSS.indexOf("/* ── ", start + 10);
    const bar = CSS.slice(start, nextSection === -1 ? undefined : nextSection);
    const offenders = [...bar.matchAll(/^(\.[a-z-][^{]*)\{[^}]*opacity:/gm)].map((m) =>
      m[1].trim()
    );
    expect(offenders, `status-bar rules using opacity: ${offenders.join(", ")}`).toEqual([]);
  });

  it("reserves --fg-disabled for inactive controls only", () => {
    // The token is below the floor on purpose. That is only defensible while
    // nothing but a `:disabled` rule uses it — otherwise it is just an
    // unreadable colour with a reassuring name, which is what it had become.
    const uses = [...CSS.matchAll(/^(?<indent>\s*)[a-z-]+:[^;]*var\(--fg-disabled\)[^;]*;/gm)];
    for (const use of uses) {
      const before = CSS.slice(0, use.index);
      const selector = before.slice(before.lastIndexOf("\n", before.lastIndexOf("{") - 1)).trim();
      expect(
        selector,
        `--fg-disabled used by a rule that is not :disabled — "${selector.split("{")[0].trim()}"`
      ).toContain(":disabled");
    }
    expect(uses.length, "no --fg-disabled uses found; did the token get renamed?").toBeGreaterThan(0);
  });
});
