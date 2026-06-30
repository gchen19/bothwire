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
- A diff above `MAX_MISMATCH` (0.05%) fails the spec and writes a diff PNG to
  `e2e/visual/diff/` for inspection.

The diffed screens are chosen to be **deterministic** — they need no serial
session, so there are no live byte counters, timestamps, or async data to flake
on. Add session-dependent screens only with `blockOut` masks over the volatile
regions.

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

## Adding a screen

1. Navigate to the screen in `visual.e2e.ts` (reuse the existing selectors).
2. `await check("my-screen-tag")`.
3. Mask volatile regions via `checkScreen("tag", { blockOut: [{x,y,width,height}] })`.
4. `npm run e2e:visual:update` to capture the baseline; review + commit the PNG.
