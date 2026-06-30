# Visual Regression Testing

The Tauri UI has pixel-level visual regression coverage built on the existing
WebdriverIO + `tauri-driver` E2E harness, via
[`@wdio/visual-service`](https://webdriver.io/docs/visual-testing/). It catches
unintended changes to color theming, layout, and iconography that unit tests and
DOM assertions miss.

## How it works

- `e2e/specs/visual.e2e.ts` drives the real app to deterministic screens and
  calls `browser.checkScreen(tag)`, which diffs the live screenshot against a
  committed baseline.
- Baselines live in **`e2e/visual/baseline/`** and are committed to the repo.
  Transient run artifacts (`.tmp/`, `actual/`, `diff/`) are git-ignored.
- The service is configured in `e2e/wdio.conf.ts` (`services: ["visual", …]`)
  with animations disabled and scrollbars hidden for run-to-run stability.
- A diff above `MAX_MISMATCH` (0.0%, see *Sensitivity* below) fails the spec and
  writes a diff PNG to `e2e/visual/diff/` for inspection.

The diffed screens are chosen to be **deterministic** — they need no serial
session, so there are no live byte counters, timestamps, or async data to flake
on. Add session-dependent screens only with `blockOut` masks over the volatile
regions.

## Covered screens (gh #101)

`home`, `connection-dialog` (serial / SSH / router tabs), `modbus-client`,
`modbus-server`, `settings`. Port dropdowns reflect attached hardware (real
adapters + the e2e virtual ports), so they're masked at runtime via `maskOf()` /
`masksOf()` (computed from the live element rect — no hardcoded coordinates;
selectors with no match are skipped). The Modbus panel and the Settings button
live in the toolbar, which only renders once a session exists OR the Modbus
panel is open — so those screens are reached through the dialog's Modbus tab
(its "Open Modbus Panel" button) before capturing Settings.

Still to add (need a live serial session + masks over counters/timestamps): the
hex/decoder panes, the script panel, and the router traffic view.

## Running

```bash
# Compare against committed baselines (also runs in CI as part of `npm run e2e`)
npm run e2e:visual

# Regenerate baselines after an intentional UI change, then review + commit
npm run e2e:visual:update
git add e2e/visual/baseline/ && git status
```

> **Local gotcha (Linux):** WebKitWebDriver crashes under the VS Code *snap*
> terminal environment. Reproduce the clean CI runner env:
> ```bash
> env -i HOME=$HOME USER=$USER SHELL=/bin/bash \
>   PATH=$HOME/.cargo/bin:/usr/bin:/bin:/snap/bin \
>   npm run e2e:visual
> ```

## Linux-only

Baselines are captured on Linux (WebKitWebDriver). The Windows E2E job uses the
WebView2/Edge backend, whose font rendering differs entirely, so `visual.e2e.ts`
skips on Windows (`describe.skip` when `process.platform === "win32"`). The
Windows job still runs the other specs.

## Why baselines are environment-stable here

CI's `E2E (WebdriverIO)` job runs on the **self-hosted `binate` runner — the same
machine** developers generate baselines on, under a fixed-resolution Xvfb. So the
rendering environment is identical and baselines don't drift between local and CI.
If you regenerate baselines on a different machine, expect antialiasing noise; do
it on the runner (or bump `MAX_MISMATCH` deliberately).

## Sensitivity (gh #102)

The gate is deliberately strict so a *small-but-global* change can't hide. The
`#d4d4d4 → #f0f0f0` text-colour migration (28 uses) once diffed at well under the
old 0.05% budget because:

1. **Text is a tiny pixel fraction** of a 1400×900 screen, so a whole-screen
   colour shift is numerically small.
2. The default **antialiasing tolerance discounts glyph-edge pixels** — exactly
   where the luma delta of a text-colour change lives.

Two settings fix this:

- `compareOptions.ignoreAntialiasing: false` + `ignoreColors: false` in
  `e2e/wdio.conf.ts` — stop discounting the glyph edges where colour shifts show.
- `MAX_MISMATCH = 0.0` (with `rawMisMatchPercentage: true`) in `visual.e2e.ts` —
  a correct screen diffs to exactly 0% on the pinned runner, so any real change
  fails. Prefer a tiny **`PER_SCREEN`** override for an irreducibly-noisy screen
  over loosening the global default.

This is safe **only** because baselines and CI render on the same pinned Xvfb
runner (see above). To sanity-check the gate still bites, flip one token (e.g.
`--fg`), run `npm run e2e:visual`, confirm `home`/`connection-dialog` fail, revert.

## Adding a screen

1. Navigate to the screen in `visual.e2e.ts` (reuse the existing selectors).
2. `await check("my-screen-tag")`.
3. Mask volatile regions via `checkScreen("tag", { blockOut: [{x,y,width,height}] })`.
4. `npm run e2e:visual:update` to capture the baseline; review + commit the PNG.
