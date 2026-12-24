# Bothwire: notes for coding agents

Bothwire is a serial terminal for people and AI agents: a Tauri 2 app (Rust, React and
TypeScript), a command line and an MCP server, all from `bothwire-ui/`.

Read first: [CONTRIBUTING.md](CONTRIBUTING.md) for setup, commands and pull requests, and
[docs/dev/Architecture.md](docs/dev/Architecture.md) for where things are.

## Before you finish

Run what your change touches. All of these gate CI.

```bash
cd bothwire-ui
npm run typecheck && npm run lint && npm test
npm run test:browser                          # layouts, menus, dialogs
node scripts/check-invoke-args.mjs            # calls from the interface to Rust
cd src-tauri
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

- `npm test` does not type-check, and `tsc` does not notice a wrong `invoke` argument.
- Run the app, the CLI and the MCP server against temporary folders, never the user's own
  files or running app: set `BOTHWIRE_CONFIG_DIR` (all settings files) and
  `BOTHWIRE_SOCKET_DIR` (an existing folder) to absolute paths. Keep the socket folder's
  path short, since a socket address fits in about 100 bytes. Leave that one unset for
  `cargo test`, which checks the default. Windows ignores it.
- Do not open, or send anything to, a real serial port unless the user asked. Use
  `e2e/fake-device.py` or a scenario.
- To look at the interface, use `npm run dev`
  ([browser dev mode](docs/dev/BrowserDevMode.md)). It needs no Rust.
- Never commit generated or machine-specific things: `node_modules`, `dist`, `target`,
  absolute paths, host names, serial numbers. `scripts/check-tracked-files.mjs` finds some
  of them.

## Rules that are easy to break

### Interface

- **Colours** come from the tokens in `src/styles.css`, never a raw hex value. Both theme
  blocks define the same tokens and a `color-scheme`; `themeTokens.test.ts` checks that and
  the contrast. `--fg-disabled` is only for inactive controls. Do not use `opacity` on
  text. Code that needs a real value uses `readToken()` and listens to `bothwire-theme`.
- **Text must be readable on its background** in both themes. Form controls need an
  explicit background, because the browser's default is white.
- **Icons** are Phosphor icons. **Text** goes into every file in `src/i18n/locales/`.
- **Settings** are saved with `persistSettings()` or `persistSettingsDebounced()` from
  `settingsSync.ts`. `update_settings` replaces the whole struct, so calling it with an old
  copy undoes someone else's change. Whole-number fields must be sent as whole numbers.
  New saved state is loaded in its hook, applied again in `App.handleSettingsChanged`, and
  saved from an effect. `usePanelVisibility` is the example to copy.
- **Shortcuts** are stored the macOS way (`Cmd`), and translated when they are loaded. The
  default tables in `settings.rs` and `keybindings.ts` must stay identical, because a value
  equal to the default counts as "not changed by the user". Elsewhere `Ctrl` with a letter is
  data for the device, so those defaults add `Shift`. Show a shortcut with
  `formatShortcut()` or `modifierLabel()`, never as fixed text. Tests must pin the platform
  with `__setPlatformForTests`.
- **`invoke()`** argument names must match the Rust parameters, in camel case. A wrong one
  fails only when it runs. Use a literal command name, and show errors to the user.
- **Always pass `sessionId`**, the id of the session on screen. The backend guesses only
  when a single session is open.
- **The terminal's DOM node must never be recreated or moved** in the React tree. xterm
  stays attached to the old one and the terminal goes blank without an error. Hide panes,
  do not unmount what surrounds the terminal. Use `useTerminals.ts` for anything that
  touches a terminal.
- **Toolbar controls** depend on what a session can do: `hasTerminal` for any terminal,
  `isSerialSession` for what needs a real port. The toolbar never wraps; what does not fit
  moves into the overflow menu, by the toolbar's own width (`layout.ts`).
- **Pane minimum widths** are in both `layout.ts` and `styles.css`, and a test compares them.
- **`ResizableSplitter`** is the only splitter. It works by keyboard and stays mounted.
- **Popovers** use `useAnchoredPopover`, since the toolbars and panes clip their children.
- **Form rows** use `FormField`, which requires `htmlFor`, so that every control has a name.
- **A new control** needs an entry in `src/featureMap.ts`, or a test fails.
- **Row heights** in the hex and decoder panes follow the font size through
  `useViewerMetrics`. Changing one without the other misplaces rows.

### Rust

- **Share, do not copy, session state.** A session's port, hex store, decoders and log are
  behind one `Arc<Mutex<…>>` each, and its socket server gets the same handles. A second
  copy makes socket clients see an empty session.
- **Never call out while holding the lock on the sessions.** Received data is handed to
  observers after it is released, so that a slow client cannot stop every session.
- **Sockets** go through `ipc.rs`. `std::os::unix::net` does not exist on Windows.
- **Finding other sessions** uses `ping`, not `session_info`, so that looking does not count
  as using. Remove a socket file only when nothing listens on it; a timeout means busy.
- **Reconnecting** follows the device's USB identity. Release the dead handle first, and
  never open another device that happens to have the old path. `BOTHWIRE_EXTRA_PORTS` gives a
  simulated port an identity, and `BOTHWIRE_PORTS_ONLY=1` hides the real ones.
- **During a transfer** the received bytes belong to the transfer, not to the terminal.
- **Files** live in the folder from `config_dir.rs`. `upgrade.rs` must run before anything
  there is read or written.
- **Output of `bothwire direct`** is best-effort: a closed standard output must not panic.
- **Standard output of `bothwire-mcp`** carries the protocol. Log to standard error.
- **MCP tools** are covered by snapshots. After an intended change, run
  `INSTA_UPDATE=always cargo test --test mcp_stdio`, read the difference and commit it. Keep
  [docs/MCP-Server.md](docs/MCP-Server.md) correct.
- **A CLI change** also needs `docs/bothwire.1`.
- **A script's result** in a batch is its exit code.

### Generated files: change the source, not the output

| Output | Made by |
|---|---|
| `logo/*.svg`, `bothwire-ui/src-tauri/icons/` | `logo/generate.py` ([how](logo/README.md)) |
| `bothwire-ui/scenarios/*.scn` | `bothwire-ui/scripts/gen-scenarios.py` |
| `THIRD-PARTY-NOTICES.txt` | `npm run notices` |
| Screenshots in `bothwire-ui/e2e/visual/baseline/` | `npm run e2e:visual:update`, which [needs Docker](docs/dev/VisualRegressionTesting.md) |

### Tests

- Fix the cause of a failing test. Do not add an entry to `DEFERRED` in the accessibility
  test, or widen an allowlist, to make a build pass.
- End-to-end tests own simulated ports by number, listed in `bothwire-ui/scripts/e2e.sh`.
  Two tests cannot share one.
- "Visible in the DOM" does not mean "can be clicked". `npm run test:browser` checks the
  latter.
- `scripts/check-old-name.mjs` rejects the project's old name in new text. `npm test` also
  checks the links in the documentation.
- Tests that need real hardware are marked `#[ignore]`. Never report them as passed unless
  they ran.
