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
- A diff above `MAX_MISMATCH` (0.0%, see [Sensitivity](#sensitivity)) fails the spec and
  writes a diff PNG to `e2e/visual/.tmp/diff/` for inspection.

The diffed screens are chosen to be **deterministic** — they need no serial
session, so there are no live byte counters, timestamps, or async data to flake
on. Add session-dependent screens only with `blockOut` masks over the volatile
regions.

## Covered screens

The home screen, the New Connection dialog (serial, SSH and router tabs), the Modbus
client and server, Settings, the hex and decoder panes, and the script panel, each
in dark and light. The home screen, the panes and the script panel are captured at
four widths. The router's traffic view is not covered yet.

Port dropdowns reflect attached hardware (real
adapters + the e2e virtual ports), so they're masked at runtime via `maskOf()` /
`masksOf()` (computed from the live element rect — no hardcoded coordinates;
selectors with no match are skipped). The Modbus panel and the Settings button
live in the toolbar, which only renders once a session exists OR the Modbus
panel is open — so those screens are reached through the dialog's Modbus tab
(its "Open Modbus Panel" button) before capturing Settings.

## Running

You need Docker and an x86-64 processor with AVX2 and FMA, which most made since 2015 have.

```bash
npm run e2e:visual           # compare with the committed images, as CI does
npm run e2e:visual:update    # draw new ones, then check that they reproduce
```

The first run takes several minutes: it builds a container image and the app. Later runs
reuse both. The build files are in `~/.cache/bothwire-visual`.

If you change how a screen looks, run the update, look at every changed image, and commit
the images together with the change. When CI finds a difference, it keeps the pictures of
it as an artifact named `screenshot-differences`. If you cannot run the update, say so in
the pull request.

## Why a container

Fonts, antialiasing and the version of the web engine all move pixels. On an ordinary
machine nearly every screen differs a little from the images without any change to the
app. `e2e/visual/Dockerfile` installs the fonts, WebKitGTK and everything below them from
a dated snapshot of the Ubuntu archive, so each build of it draws alike.

The processor matters too. On one AMD machine the images came out identical, also in
virtual machines limited to the instruction sets of three other AMD and Intel models. With
a fourth, which has no AVX2 and FMA, up to 0.06% of the pixels differed, so the script
refuses to run there. A real Intel processor has not been tried. An Apple or other ARM
machine would have to emulate x86-64, which has not been tried either.

`npm run e2e` leaves these tests out, because it uses the fonts of your machine. Windows
draws text with another engine, so they do not run there at all.

## Sensitivity

One pixel that differs by one shade fails the test. Two settings make it so:

- `ignoreNothing: true` in `e2e/wdio.conf.ts`. By default the library accepts a difference
  of up to 13% of the colour range in each pixel, and skips the edges of letters. Changing
  the text colour from `#d4d4d4` to `#f0f0f0` in the whole app would then pass.
- `MAX_MISMATCH = 0.0` in `visual.e2e.ts`. Text covers few pixels, so a change of its
  colour is a small share of a screen. If one screen can never be made to reproduce, give
  that screen an entry in `PER_SCREEN` rather than raising this.

To see that the comparison works, change `--fg` in `src/styles.css` by one shade and run
`npm run e2e:visual`: it has to fail.

## Adding a screen

1. Navigate to the screen in `visual.e2e.ts` (reuse the existing selectors).
2. `await check("my-screen-tag")`.
3. Mask volatile regions via `checkScreen("tag", { blockOut: [{x,y,width,height}] })`.
4. `npm run e2e:visual:update` captures the baseline. Look at the image.
