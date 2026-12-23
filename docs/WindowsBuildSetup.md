# Windows Build

**Status — Windows is a supported build target.** The Tauri app (`bothwire-ui/`)
builds, tests, and runs on Windows, and a `Tauri (Windows)` CI job gates it on
every push/PR (see [§6](#6-ci)). This doc is the native-Windows build guide; it
supersedes the earlier UTM-VM-over-SSH plan.

See also: [TauriMigration.md](TauriMigration.md), [CrossPlatformDevOps.md](CrossPlatformDevOps.md), [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md).

## 1. Scope

**Windows-buildable:** `bothwire-ui/` only — the Tauri app (Rust backend + React
frontend) and the two extra Rust binaries (`bothwire` CLI, `bothwire-mcp`).

**Not Windows-buildable:** `Binate.xcodeproj` / the Swift CLI. AppKit, SwiftUI,
SwiftTerm, and `xcodebuild` are macOS-only. On Windows we ship the Tauri app
only.

## 2. Prerequisites

Install in this order. The first three are required to build.

### 2.1 Visual Studio 2022 Build Tools (≈6–8 GB)

Rust on Windows links via MSVC's `link.exe`. Install the Build Tools with the
**C++ workload** (the bare installer skips it — name the component explicitly):

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools `
  --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools `
              --add Microsoft.VisualStudio.Component.Windows11SDK.22621"
```

Verify with `cl.exe` — it should print its banner, not "not recognized".
`rustc` locates this linker automatically via `vswhere`.

### 2.2 Rust (stable, MSVC toolchain)

```powershell
winget install --id Rustlang.Rustup
# new shell to pick up PATH:
rustup default stable-x86_64-pc-windows-msvc
```

This repo is verified on Rust **1.96** (`stable-x86_64-pc-windows-msvc`).

### 2.3 Node.js 22

```powershell
winget install --id OpenJS.NodeJS.LTS   # or a portable node-v22.x-win-x64
```

### 2.4 WebView2 Runtime (runtime-only, not needed to compile)

Windows 11 ships WebView2 preinstalled. Only install if the app complains at
launch:

```powershell
winget install --id Microsoft.EdgeWebView2Runtime
```

## 3. Cross-platform local IPC (`src/ipc.rs`)

Bothwire's CLI, MCP server, and per-session script bridge talk to the app over a
local socket. On Unix that's a filesystem Unix-domain socket
(`/tmp/bothwire-*.sock`); Windows has no such thing, so the socket layer is
abstracted behind [`bothwire-ui/src-tauri/src/ipc.rs`](../bothwire-ui/src-tauri/src/ipc.rs):

| | Unix | Windows |
|---|------|---------|
| Backend | `std::os::unix::net` (no extra dep) | named pipes via the [`interprocess`](https://crates.io/crates/interprocess) crate (`2.x`, pulled in only under `[target.'cfg(windows)'.dependencies]`) |
| Address | `/tmp/bothwire-{name}.sock` | `\\.\pipe\bothwire-{name}` |
| Split | `UnixStream::try_clone()` | `Stream::split()` → `(RecvHalf, SendHalf)` |

`ipc.rs` exposes platform-agnostic `LocalListener` / `LocalStream` /
`LocalReader` / `LocalWriter` plus the address helpers `socket_path`,
`app_socket_path`, `session_socket_path`, `socket_available`, and
`list_session_ids`. Every former direct use of `std::os::unix::net` in
`app_control_server.rs`, `script_server.rs`, `bin/bothwire.rs`, and
`bin/bothwire_mcp.rs` now goes through these wrappers, so the rest of the codebase
is socket-agnostic.

## 4. Windows-specific gotchas (already handled — read before touching this code)

These bit us during the port; the fixes are in the tree, but the reasoning
isn't obvious from the diff:

- **Named pipes have no per-read timeout.** `interprocess` returns
  `Unsupported` for `set_read_timeout`/`set_timeout` on a pipe, so the Windows
  `LocalStream::set_read_timeout` is a no-op. Blocking readers that relied on a
  timeout to poll a stop-flag instead use **`set_nonblocking(true)` + a poll
  loop**. In particular, the CLI's `StreamingSocketClient` reader treats
  `Ok(0)` from a `PIPE_NOWAIT` no-data read as "nothing yet → sleep 20ms and
  retry" on Windows (on Unix `Ok(0)` is EOF and breaks the loop). A real
  disconnect surfaces as `Err`, not `Ok(0)`.
- **Half-shutdown is a no-op.** Named-pipe halves close on drop; there's no
  `shutdown(Both)`. `LocalWriter::shutdown` returns `Ok(())` on Windows. Tests
  that need to unblock a peer's read drop the writer/reader before stopping the
  server.
- **Shell sessions default to `cmd.exe`.** `pty_session.rs` opens
  `%COMSPEC%`/`cmd.exe` on Windows where Unix uses `/bin/bash`.
- **`python3`-dependent tests are `#[cfg(unix)]`-gated** in `scripts.rs` — the
  Windows runner has no `python3` on PATH and these exercise the Unix script
  launcher path.
- **vitest does not run in Windows CI.** The self-hosted Windows runner is too
  slow to boot a vitest worker within vitest's hardcoded, non-configurable 60s
  worker-start budget. The TS unit tests are platform-agnostic (React
  components) and run on the Linux `tauri` job; Windows still type-checks +
  builds the frontend via `tauri build` (tsc + vite, no worker pool). See the
  note in [`.github/workflows/build.yml`](../.github/workflows/build.yml).
- **E2E runs the EMBEDDED binary (`e2e/wdio.conf.ts`).** The harness builds the
  app with `tauri build --debug --no-bundle` so the webview loads the bundled
  frontend from a *local* origin (`http://tauri.localhost` on Windows,
  `tauri://localhost` on Linux/macOS) instead of a vite dev server. This is what
  lets the script-bridge specs (batch-debug / interactive-debug) run on Windows:
  the earlier dev-binary setup loaded the vite devUrl (a *remote* origin) and
  force-navigated to it, so Tauri classified the origin as remote and the specs'
  injected `event.listen`/`invoke` calls raced against remote-origin IPC routing
  on WebView2 (gh #52, #92). A local origin removes that whole class of flake.
  - **Two Windows-only fixups remain** (gated on `process.platform === "win32"`):
    - **`npx` spawn:** the build spawns `npx`, which resolves to `npx.cmd`;
      Node 20+ refuses to launch a `.cmd` without `shell: true`
      (CVE-2024-27980 mitigation — surfaces as `Error: spawn EINVAL`), so the
      spawn passes `shell: isWin`.
    - **Explicit `before` navigation:** msedgedriver attaches the WebDriver
      session while the WebView2 is still on `about:blank`, *before* Tauri
      navigates to the app, and never follows that navigation. A `before` hook
      calls `browser.url("http://tauri.localhost/")` to force it onto the
      embedded app's (local) origin. On Linux, WebKitWebDriver auto-loads the
      app's `tauri://localhost`, so no kick is needed.

## 5. Build & test runbook

From `bothwire-ui/`:

```powershell
npm install                     # frontend deps (first run pulls a lot)

# Rust — run from bothwire-ui/src-tauri:
cargo clippy --all-targets -- -D warnings   # lints the named-pipe IPC backend
cargo test                                   # full Rust suite (cfg(unix) tests skipped)

# Build the app .exe (skip the WiX/NSIS installer toolchains):
npx tauri build --debug --no-bundle          # bothwire-ui.exe under src-tauri/target/debug/

# Drive the running app via WebDriver (Tauri + WebView2).
# Prereqs (one-time, see §6): `cargo install tauri-driver` and a matching
# msedgedriver on PATH.
npm run e2e:win        # smoke spec only — no virtual serial needed
npm run e2e:win:full   # full suite — needs com0com pairs (see §6 / WindowsRunnerSetup §2.5)
```

`clippy` on Windows is the only gate that lints the `#[cfg(windows)]` IPC code —
the Linux/macOS jobs never compile it.

For a full installer (`.msi` / `.exe`), drop `--no-bundle`; Tauri downloads the
WiX and NSIS toolchains on first use.

## 6. CI

Two jobs in [`.github/workflows/build.yml`](../.github/workflows/build.yml) run
on the self-hosted Windows runner (labels `windows`, `binate-win`):

- **`Tauri (Windows)`** mirrors the build runbook above: `npm install` → clippy
  → `cargo test` → `tauri build --debug --no-bundle`. Its specific value is
  compiling + testing the Windows-only named-pipe IPC backend, which no other
  job builds.
- **`E2E (Windows)`** runs after the build job and drives the real `.exe` via
  `tauri-driver` + `msedgedriver` + WebView2, executing the **full** spec suite
  (`smoke` + `batch-debug` + `interactive-debug` + `scripting`) through the
  com0com-backed orchestrator `npm run e2e:win:full`. Catches Windows-specific
  *runtime* regressions — WebView2 init, named-pipe IPC at runtime, the React
  app actually mounting, and opening a real serial session — that compile +
  unit tests can't.

**Additional runner prereqs (one-time install on the box):**

- `cargo install tauri-driver` → puts `tauri-driver.exe` in `%CARGO_HOME%\bin`.
- An `msedgedriver.exe` whose **major version matches the box's WebView2 runtime**
  — not the same thing as a one-time install, because the Evergreen runtime
  auto-updates and the driver doesn't. The E2E job prepends
  `C:\rust\tools\msedgedriver` to PATH and expects it there. Install or re-sync
  it with `bothwire-ui\scripts\sync-msedgedriver.ps1`; `e2e.ps1`'s preflight fails
  fast and names that script when the two have drifted (gh #216, and see
  [WindowsRunnerSetup.md §2b](WindowsRunnerSetup.md#2b-keeping-msedgedriver-in-step-gh-216)).
- **com0com** null-modem driver + virtual COM pairs for the full E2E serial
  specs — one-time provisioning in [WindowsRunnerSetup.md §2.5](WindowsRunnerSetup.md#25-install-com0com--provision-virtual-com-pairs-full-e2e).

> **Windows scripting-bridge caveat (tracked in issue #26).** The serial specs
> pass on Windows because they tolerate a script that does nothing (they only
> capture events / screenshots and don't hard-assert on script *success*). For
> the Python scripting bridge to actually *run* a script on Windows end-to-end,
> two POSIX-only assumptions still need lifting: `scripts.rs` launches the
> interpreter as `python3` (Windows ships `py` / `python`), and the Python
> client (`python/bothwire/client.py`) connects via `AF_UNIX` (Windows uses the
> `\\.\pipe\bothwire-*` named pipe from `ipc.rs`). Until both land, the serial
> specs validate the *app + serial + WebDriver* path on Windows, not the full
> Python round-trip.

Runner-environment notes baked into the job (see the YAML comments for the why):

- **`shell:` is `powershell -ExecutionPolicy Bypass`** — the runner defaults to
  `Restricted`, which otherwise blocks the per-step temp scripts.
- **Rust is put on `PATH` manually** rather than via `dtolnay/rust-toolchain`
  (that action runs through bash, which isn't on this runner's PATH). The
  toolchain is pre-installed on the box.
- **`CARGO_HOME`/`RUSTUP_HOME` are set explicitly** in the job `env` — rustup is
  per-user, and the runner user's interactive profile isn't always loaded
  (e.g. when the runner was a service), so `%USERPROFILE%` isn't reliable.

## 7. Runner mode + reliability hardening

> **Setting up a new runner from scratch?** See
> [WindowsRunnerSetup.md](WindowsRunnerSetup.md) — that's the step-by-step
> procedure with concrete commands. This section explains *why* the runner is
> configured the way it is.

The `binate-win` runner is registered against the repo but **runs as a regular
console process in a logged-in user session — not a Windows service**. WebView2
needs a desktop context to initialize, and services in session 0 don't have
one (msedgedriver fails with *"session not created: DevToolsActivePort file
doesn't exist"*). The standard Windows + GUI CI pattern is AutoLogon + a
Startup-folder shortcut to `run.cmd` in the user's session.

> **Which launcher a given box uses — check before running anything below.**
> There are two interactive-runner recipes in this repo and they are *not*
> interchangeable: running both on one box gives you two launchers fighting over
> the same runner.
>
> - **`scripts/set-runner-interactive.ps1`** — AutoLogon + a Startup-folder
>   shortcut (the original `binate-win` recipe, described here).
> - **`bothwire-ui/scripts/convert-runner-interactive.ps1`** — AutoLogon (set up
>   separately) + an at-logon **scheduled task**, which auto-restarts the runner
>   3× on exit. This is what **windows-runner** runs today; see
>   [WindowsRunnerSetup.md](WindowsRunnerSetup.md) §4.
>
> Either way the runner service must be gone, not merely disabled — starting it
> is the recovery that caused gh #199. On the scheduled-task path,
> `bothwire-ui/scripts/remove-runner-service.ps1` does that with a safety
> preflight; `set-runner-interactive.ps1` folds it into step 1.

Two one-shot setup scripts live in [`scripts/`](../scripts/). Both are
idempotent and prompt for the Windows password interactively when needed —
the password never leaves the box.

- [**`scripts/set-runner-interactive.ps1`**](../scripts/set-runner-interactive.ps1) — uninstalls the runner service via
  `sc.exe delete` (keeping the runner *registered* against the repo), enables
  Windows AutoLogon via Sysinternals `Autologon64.exe` (encrypted in registry,
  not the plaintext registry knobs), and creates a Startup-folder shortcut.
- [**`scripts/harden-runner.ps1`**](../scripts/harden-runner.ps1) — applied after the interactive switch. Does four
  things: disables hibernate (`powercfg /hibernate off`); disables USB
  selective suspend on both AC and DC (`SUB_USB USBSELECTIVESUSPEND 0`)
  because waking USB serial devices mid-test is worse than the idle savings;
  disables *"allow computer to turn off this device to save power"* on every
  active network adapter via `Set-NetAdapterPowerManagement`; and **replaces
  the Startup-folder shortcut with a restart-loop wrapper** (`run-loop.cmd`)
  so the runner auto-relaunches if `run.cmd` ever exits — restoring the
  service's failure-recovery behaviour the interactive mode gave up.

See the **"Setting up a self-hosted runner → Windows runner"** section of the
[root README](../README.md#setting-up-a-self-hosted-runner) for the end-to-end
sequence (download → register → set-runner-interactive → harden-runner).
