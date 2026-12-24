# Contributing to Bothwire

Bug reports, device reports and pull requests are welcome. **You do not need any
hardware**: most of the code is tested against simulated devices.

- [Report a bug or ask for a feature](#report-a-bug-or-ask-for-a-feature)
- [Set up your machine](#set-up-your-machine)
- [Run it](#run-it)
- [Test it](#test-it)
- [Propose a change](#propose-a-change)

Found a security problem? Do not open an issue. Follow [SECURITY.md](SECURITY.md).

## Report a bug or ask for a feature

[Open an issue](https://github.com/gchen19/bothwire/issues/new/choose) and pick a
form. Reports about a particular device or adapter help even when you cannot say what
is wrong. Before you paste a log, remove passwords, keys and serial numbers from it.

## Set up your machine

You need **Node.js 22** and **Rust**, installed with [rustup](https://rustup.rs).
rustup reads `rust-toolchain.toml` and fetches the right version by itself.

**macOS**

```bash
xcode-select --install
brew install node@22 rustup
```

Homebrew does not put these two on your `PATH`; follow what `brew info node@22` and
`brew info rustup` say.

**Linux (Debian, Ubuntu)**

```bash
sudo apt update
sudo apt install -y build-essential pkg-config curl file libwebkit2gtk-4.1-dev \
  libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev librsvg2-dev libudev-dev
```

Install rustup and Node.js 22 from their own sites, since the packaged versions are
often too old. On other distributions, see the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and add the `libudev`
headers.

**Windows**: see [Developing on Windows](docs/dev/Windows.md).

Then, on every system:

```bash
git clone https://github.com/gchen19/bothwire.git
cd bothwire/bothwire-ui
npm ci
```

## Run it

All commands start in `bothwire-ui/`.

| Command | What you get |
|---|---|
| `npm run dev` | The user interface in a browser at <http://localhost:1421>, with made-up sessions and live reload. No Rust needed. See [Browser dev mode](docs/dev/BrowserDevMode.md). |
| `npx tauri dev` | The real app, with live reload of the interface. |
| `npx tauri build` | An installer. See [Install.md](docs/Install.md#build-from-source). |
| `cd src-tauri && cargo run --bin bothwire -- ports` | The command line. |

A development build uses the same settings and sockets as an installed Bothwire. To keep
them apart, set these for the app, the command line and the MCP server:

| Variable | What it moves |
|---|---|
| `BOTHWIRE_CONFIG_DIR` | The whole settings folder: settings, profiles, macros, decoders, Modbus clients, the command line's defaults and the MCP server's list of sessions. It is created when something is saved. |
| `BOTHWIRE_SOCKET_DIR` | The sockets through which the programs find each other. The folder must exist and have a short path. No effect on Windows: quit the installed app there. |

Use absolute paths. A relative one starts at the folder each program is started in, so two
programs may not mean the same folder. An empty `BOTHWIRE_CONFIG_DIR` counts as not set.
With either variable set, a first start does not
[copy an older version's settings](docs/Upgrading.md). `BOTHWIRE_SETTINGS_FILE` and
`BOTHWIRE_MCP_REGISTRY` move one file each, and win over the folder. An app made with
`npx tauri build` still shares what the web view keeps itself, such as the layout of the
script panel.

No device at hand? On Linux, `python3 e2e/fake-device.py /tmp/dev0` starts a simulated
one with a small shell, and `bothwire direct /tmp/dev0` talks to it. On macOS the serial
library cannot open simulated ports, so use the browser mode or a real adapter.

[Architecture](docs/dev/Architecture.md) says where things are and which rules the code
relies on.

## Test it

Run these before you open a pull request. All are part of CI.

| Command, in `bothwire-ui/` | What it checks |
|---|---|
| `npm run typecheck` | TypeScript, in the app and in its tests |
| `npm run lint` | ESLint and Stylelint. Warnings are allowed, errors are not |
| `npm test` | Components, settings, shortcuts, themes, every feature by mouse and by keyboard, and the links in the documentation |
| `cd src-tauri && cargo test` | The Rust code: serial, decoders, transfers, Modbus, sockets, CLI and MCP server |
| `cd src-tauri && cargo clippy --all-targets -- -D warnings` | Rust lint |
| `cd src-tauri && cargo fmt --check` | Rust formatting |

Run these if you touched what they cover:

| Command | When |
|---|---|
| `npm run test:browser` | You changed a layout, menu or dialog. First, once: `npx playwright install --only-shell chromium` |
| `npm run notices` | You changed a dependency. Commit the new `THIRD-PARTY-NOTICES.txt` |
| `node scripts/check-invoke-args.mjs` | You changed a call from the interface to Rust |
| `INSTA_UPDATE=always cargo test --test mcp_stdio` | You changed an MCP tool on purpose. Commit the new `.snap` files |
| `../scripts/test-install.sh` | You changed an install script |
| `cargo test --test transfer_lrzsz -- --ignored`, in `src-tauri/` (Linux) | You changed a file transfer. Needs the `lrzsz` package |
| `npm run e2e` (Linux) | You want the whole app driven in a window. Needs `xvfb`, `webkit2gtk-driver` and `cargo install tauri-driver`. [Windows](docs/dev/Windows.md#end-to-end-tests) has its own command |
| `npm run e2e:visual` | You changed how a screen looks. [Needs Docker](docs/dev/VisualRegressionTesting.md) |

[Continuous integration](docs/dev/ContinuousIntegration.md) says what runs on a pull request.
Two things run only when a maintainer starts them: the
[tests on a real RS485 bus](docs/dev/ModbusHIL-TwoFTDI.md) and the tests of the Windows app
on COM ports. If your change needs one, say so in the pull request.

## Propose a change

1. For anything bigger than a small fix, open an issue first, so that we agree on the
   approach before you spend time on it.
2. Fork the repository and make a branch from `main`, for example
   `fix/164-stale-socket`.
3. Keep it to one subject. Add a test that fails without your change. If it cannot be
   tested, say why in the pull request.
4. If users will notice the change, add a line under **Unreleased** in
   [CHANGELOG.md](CHANGELOG.md), and update the documentation.
5. Write commit subjects like the existing ones:
   `fix(mcp): explain a stale socket (#164)`. Common types are `feat`, `fix`, `docs`,
   `test`, `refactor`, `ci` and `chore`.
6. Open the pull request and fill in the form.

Text in the interface goes into both `src/i18n/locales/en.json` and `es.json`. If you do
not speak Spanish, put the English text in both and say so.

Using an AI assistant is fine. You are responsible for what you submit, so read and test
it first. [CLAUDE.md](CLAUDE.md) has notes for coding agents.

Please follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence

Bothwire is under the [Apache License 2.0](LICENSE). By submitting a contribution you
agree that it is under the same licence, as section 5 of the licence says. You keep the
copyright to your work, and there is nothing to sign. Do not submit code you have no
right to license this way.
