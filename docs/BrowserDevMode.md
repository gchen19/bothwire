# Browser dev mode

*Added by gh #246.*

Run the Bothwire UI in an ordinary browser, with hot reload and no Rust build.

```bash
cd bothwire-ui
npm run dev          # http://localhost:1421
```

That's it. When the page loads outside Tauri, `src/devMocks.ts` installs a mock
IPC transport that answers the boot-path commands with fixture data, so the app
renders instead of dying on its first `invoke()`.

## Why

Before this, seeing *any* visual change meant `npx tauri build --debug
--no-bundle` — a 240 MB binary — because the frontend cannot start without a
backend answering `invoke`. The gh #232 UI audit was done against frozen
screenshots for exactly that reason. This turns a multi-minute loop into a
hot-reload one.

## Fixtures

Pick a starting state with `?fixture=`:

| Fixture    | State |
|------------|-------|
| `empty`    | No sessions — the home launcher with recents, ports and profiles (gh #240) |
| `fresh`    | First launch — no history, no ports, no profiles: the launcher's guidance state |
| `serial`   | One connected serial session, hex + decoder panes open *(default)* |
| `external` | A local session plus one owned by another process (gh #186) |
| `modbus`   | Modbus client + server sessions (gh #191) |

```
http://localhost:1421/?fixture=empty
```

The choice is remembered in `localStorage`, so a reload keeps it. A query
parameter always wins over the remembered value.

## Driving it from the console

`window.bothwireMock` is available in dev:

```js
bothwireMock.list()                // show fixtures, * marks the active one
bothwireMock.use("modbus")         // switch fixture (reloads the page)
bothwireMock.rx("OK\r\n")          // push synthetic RX into terminal/hex/decoder
const stop = bothwireMock.chatter() // repeating RX every 500 ms; call stop() to end
bothwireMock.emit("session-status", { sessionId: "mock-serial-1", connected: false })
```

`chatter()` is the quickest way to get bytes into the hex and decoder panes
without hardware. It is deliberately **not** on by default — automatic noise
would make screenshots non-deterministic.

## What this is not

A backend simulator. The mock's job is to make the UI paintable and its states
reachable, nothing more:

- **Anything that depends on real serial timing** — throughput, framing, the
  transfer protocols, auto-reconnect backoff — still belongs in the
  `tauri-driver` e2e suite (`npm run e2e`). The mock will happily render those
  screens; it will not tell you whether they work.
- **Rendering fidelity is Firefox/Chrome, not WebKit.** The shipped app runs in
  a WebKitGTK (Linux) or WebView2 (Windows) webview. Fonts rasterize
  differently, so this is the wrong place to judge pixel-level type. Visual
  baselines are still captured through the real binary.

## Browser checks

```bash
npx playwright install --only-shell chromium   # once
npm run test:browser
```

Runs dev mode in headless Chromium and walks the feature map
(`src/featureMap.ts`) at 800x600, 1024x768 and 1400x900. Wherever a walk ends —
a menu, popover, dialog or pane — every control must be the topmost element at
its own centre, which is what "can be clicked" means. Containers that are meant
to scroll are scrolled to the control first; clipped ones are not. It takes
about a minute and gates in CI (gh #359).

A feature added to the map is covered with no further work. A screen the map
stops short of goes in `EXTRA` in `e2e/browser/reachable.pw.ts`. Screens that
need data get it from `window.__BOTHWIRE_MOCK_SEED__` (`MockSeed` in
`src/devMocks.ts`), which `e2e/browser/app.ts` sets before the page loads.

## Adding a command

Only a fraction of the frontend's ~85 `invoke` commands are implemented. An
unhandled one logs once:

```
[bothwire-mock] no handler for "router_status" — returning null.
Add one in src/devMocks.ts if this screen needs it.
```

and returns `[]` for list-shaped names or `null` otherwise. Add a real entry to
`HANDLERS` in `src/devMocks.ts` when a screen needs more than that.

## Production safety

The mock cannot ship. `main.tsx` imports it dynamically behind
`import.meta.env.DEV`, which Vite folds to a literal `false` in a production
build, so the branch and the whole module are dropped from the bundle. A test in
`src/__tests__/devMocks.test.ts` asserts the guard is still there — a refactor
that turns it into a static import fails the suite rather than quietly bundling
fixtures into a release.

The second guard is `__TAURI_INTERNALS__`: present whenever a real backend is
behind the webview, so `tauri dev` keeps talking to Rust and only a plain
browser gets fixtures.
