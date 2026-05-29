# Windows Build

**Status — Windows is a supported build target.** The Tauri app (`binate-ui/`)
builds, tests, and runs on Windows, and a `Tauri (Windows)` CI job gates it on
every push/PR (see [§6](#6-ci)). This doc is the native-Windows build guide; it
supersedes the earlier UTM-VM-over-SSH plan.

See also: [TauriMigration.md](TauriMigration.md), [CrossPlatformDevOps.md](CrossPlatformDevOps.md), [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md).

## 1. Scope

**Windows-buildable:** `binate-ui/` only — the Tauri app (Rust backend + React
frontend) and the two extra Rust binaries (`binate` CLI, `binate-mcp`).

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

Binate's CLI, MCP server, and per-session script bridge talk to the app over a
local socket. On Unix that's a filesystem Unix-domain socket
(`/tmp/binate-*.sock`); Windows has no such thing, so the socket layer is
abstracted behind [`binate-ui/src-tauri/src/ipc.rs`](../binate-ui/src-tauri/src/ipc.rs):

| | Unix | Windows |
|---|------|---------|
| Backend | `std::os::unix::net` (no extra dep) | named pipes via the [`interprocess`](https://crates.io/crates/interprocess) crate (`2.x`, pulled in only under `[target.'cfg(windows)'.dependencies]`) |
| Address | `/tmp/binate-{name}.sock` | `\\.\pipe\binate-{name}` |
| Split | `UnixStream::try_clone()` | `Stream::split()` → `(RecvHalf, SendHalf)` |

`ipc.rs` exposes platform-agnostic `LocalListener` / `LocalStream` /
`LocalReader` / `LocalWriter` plus the address helpers `socket_path`,
`app_socket_path`, `session_socket_path`, `socket_available`, and
`list_session_ids`. Every former direct use of `std::os::unix::net` in
`app_control_server.rs`, `script_server.rs`, `bin/binate.rs`, and
`bin/binate_mcp.rs` now goes through these wrappers, so the rest of the codebase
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

## 5. Build & test runbook

From `binate-ui/`:

```powershell
npm install                     # frontend deps (first run pulls a lot)

# Rust — run from binate-ui/src-tauri:
cargo clippy --all-targets -- -D warnings   # lints the named-pipe IPC backend
cargo test                                   # full Rust suite (cfg(unix) tests skipped)

# Build the app .exe (skip the WiX/NSIS installer toolchains):
npx tauri build --debug --no-bundle          # binate-ui.exe under src-tauri/target/debug/
```

`clippy` on Windows is the only gate that lints the `#[cfg(windows)]` IPC code —
the Linux/macOS jobs never compile it.

For a full installer (`.msi` / `.exe`), drop `--no-bundle`; Tauri downloads the
WiX and NSIS toolchains on first use.

## 6. CI

The `Tauri (Windows)` job in
[`.github/workflows/build.yml`](../.github/workflows/build.yml) runs on a
self-hosted Windows runner (labels `windows`, `binate-win`) and mirrors the
runbook above: `npm install` → clippy → `cargo test` → `tauri build --debug
--no-bundle`. Its specific value is exercising the Windows-only named-pipe IPC
backend, which no other job compiles.

Runner-environment notes baked into the job (see the YAML comments for the why):

- **`shell:` is `powershell -ExecutionPolicy Bypass`** — the runner defaults to
  `Restricted`, which otherwise blocks the per-step temp scripts.
- **Rust is put on `PATH` manually** rather than via `dtolnay/rust-toolchain`
  (that action runs through bash, which isn't on this runner's PATH). The
  toolchain is pre-installed on the box.
- **`CARGO_HOME`/`RUSTUP_HOME` are set explicitly** in the job `env` — rustup is
  per-user, but the runner *service* account doesn't load the interactive
  user's profile, so `%USERPROFILE%` isn't reliable.

For registering the Windows self-hosted runner as a service, see the
**"Setting up a self-hosted runner → Windows runner"** section of the
[root README](../README.md#setting-up-a-self-hosted-runner).
