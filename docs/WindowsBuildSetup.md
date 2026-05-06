# Windows Build Setup

Companion to `.claude/commands/build-win.md` (the `/build-win` slash command). This doc covers one-time VM setup, known code-level blockers, and the tasks needed to reach a green Windows build.

See also: [CrossPlatformRoadmap.md](CrossPlatformRoadmap.md), [CrossPlatformDevOps.md](CrossPlatformDevOps.md), [TauriMigration.md](TauriMigration.md).

## 1. Scope

**Windows-buildable:** `binate-ui/` only — the Tauri app (Rust backend + React frontend) and the two Rust binaries (`binate`, `binate-mcp`).

**Not Windows-buildable:** `Binate.xcodeproj` / Swift CLI. AppKit, SwiftUI, SwiftTerm, and `xcodebuild` are macOS-only. On Windows we ship the Tauri app; the Swift target is not part of the Windows build matrix.

## 2. Current VM State

- UTM Windows 11 VM, reachable as `windows-vm` via SSH (`~/.ssh/config`: host `192.0.2.2`, user `user`, key `~/.ssh/windows-vm_id_ed25519`).
- Mac repo root mounted as `Z:\` on the VM. `Z:\MacTerm\binate-ui\src-tauri\Cargo.toml` is visible.
- Only .NET 8 SDK is installed (leftover from the other-project build setup). No Rust, no Node.js, no MSVC C++ Build Tools.

## 3. Prerequisites to Install

Install in the following order. All three are required before `/build-win` can do anything.

### 3.1 Visual Studio 2022 Build Tools (≈6–8 GB)

Rust on Windows links via `link.exe` from MSVC. Install the Build Tools with the C++ workload:

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools `
  --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools `
              --add Microsoft.VisualStudio.Component.Windows11SDK.22621"
```

After install, reboot the VM (MSVC installers register env vars that don't propagate to existing SSH sessions otherwise).

### 3.2 Rust (stable, MSVC toolchain, ≈300 MB)

Use `rustup` so you can update the toolchain later:

```powershell
winget install --id Rustlang.Rustup
# After install, start a new PowerShell (to pick up PATH):
rustup default stable-x86_64-pc-windows-msvc
rustup update
```

### 3.3 Node.js 20 LTS + npm

```powershell
winget install --id OpenJS.NodeJS.LTS
```

### 3.4 WebView2 Runtime

Required at runtime (not build time). Win11 ships with it preinstalled — only install if a `tauri build` run later complains that it's missing:

```powershell
winget install --id Microsoft.EdgeWebView2Runtime
```

## 4. Verification

From the Mac, after install + reboot:

```bash
ssh windows-vm "cargo --version; rustc --version; node --version; npm --version; cl.exe 2>&1 | Select-Object -First 1"
```

All four version lines should print, and `cl.exe` (MSVC compiler) should report its banner rather than "not recognized". Once this passes, `/build-win` is unblocked at the tooling layer — but the code itself still has blockers (§5).

## 5. Known Code-Level Blockers

The Tauri app uses POSIX Unix domain sockets directly, unconditionally. These imports do not resolve on Windows and will produce `error[E0432]: unresolved import std::os::unix`:

| File | Lines | Use |
|------|-------|-----|
| `src/app_control_server.rs` | 22, 230, 648, 1265 | `/tmp/binate-app.sock` — app-level control server |
| `src/script_server.rs` | 15, 1420 (tests) | `/tmp/binate-{session-id}.sock` — per-session script/CLI bridge |
| `src/bin/binate.rs` | 17 | CLI client connecting to the above |
| `src/bin/binate_mcp.rs` | 20, 415 (tests) | MCP server connecting to the app-level socket |

Hard-coded socket paths (`/tmp/binate-*.sock`) also appear in:

- `src/app_control_server.rs:64` — `DEFAULT_APP_SOCKET_PATH`
- `src/app_control_server.rs:334, 363` — per-session paths returned in JSON to CLI clients
- Test files — hardcoded `/tmp/binate-test-*` paths

Secondary concerns (not blockers, but worth verifying once the Unix-socket refactor is in):

- `src/scripts.rs:105` has a `#[cfg(unix)]` block — check what the Windows branch should do.
- `src/lib.rs:1638` has a `#[cfg(unix)]` block — same check.
- `#[cfg(target_os = "linux")]` blocks in `session.rs`, `router.rs`, `serial.rs`, `modbus/ascii_transport.rs`, `modbus/transport.rs` — confirm the Windows branch is covered (usually via the `serialport` crate, but verify).
- Python scripting bridge (`python/binate/`) — the client also uses Unix sockets. Separate cross-platform task.

## 6. Tasks to a Green Windows Build

Ordered. Each task has a concrete acceptance criterion.

### Task W1 — Cross-platform IPC abstraction

**Goal:** introduce a platform-agnostic local-socket type so the four files in §5 stop importing `std::os::unix::net` directly.

**Approach:** add the [`interprocess`](https://crates.io/crates/interprocess) crate (battle-tested, used by many Tauri projects). Its `local_socket::LocalSocketStream` / `LocalSocketListener` maps to Unix domain sockets on Unix and Windows Named Pipes on Windows.

**Steps:**
1. Add `interprocess = "2"` to `binate-ui/src-tauri/Cargo.toml`.
2. Introduce a small module `src/ipc.rs` with two public types: `LocalListener` and `LocalStream`, each re-exporting or wrapping the `interprocess` equivalents. Centralise `Read`/`Write`/`try_clone`/`set_nonblocking` so the rest of the code is socket-agnostic.
3. Replace every `UnixListener` / `UnixStream` in `app_control_server.rs`, `script_server.rs`, `bin/binate.rs`, `bin/binate_mcp.rs` with the new abstraction. Match semantics exactly — `try_clone`, `shutdown`, timeouts.
4. Replace hard-coded `/tmp/binate-*.sock` strings with a helper `ipc::default_socket_path(kind: SocketKind) -> String` that returns:
   - Unix: `/tmp/binate-{id}.sock` (unchanged)
   - Windows: `\\.\pipe\binate-{id}`

**Acceptance:** `cd binate-ui/src-tauri && cargo check --bins --tests` passes on macOS, Linux, and Windows (the VM). No behaviour change on macOS (existing tests green: `cargo test`).

### Task W2 — Audit `#[cfg(unix)]` blocks

**Goal:** decide the Windows branch for each existing `cfg(unix)` site.

**Steps:**
1. For `src/scripts.rs:105` and `src/lib.rs:1638`, inspect what the Unix branch does and write the Windows equivalent (or a no-op + log if the feature genuinely doesn't apply).
2. For `#[cfg(target_os = "linux")]` sites, verify they have macOS/Windows fallbacks or are behind runtime feature flags.

**Acceptance:** `cargo check --target x86_64-pc-windows-msvc` on the VM produces zero `unresolved import` or `missing item` errors in these files.

### Task W3 — Tauri app compiles on Windows

**Goal:** `cargo check` passes on the VM.

**Steps:**
1. Complete W1 and W2.
2. Run `/build-win` (default mode = `cargo check`).
3. Work through any remaining compile errors. Likely suspects:
   - `portable-pty`'s `ConPty` backend on Windows — should just work but may need an explicit feature flag.
   - `serialport` crate — expect a newer Windows-specific dependency (e.g. `winapi` or `windows-sys`). Should build cleanly.
   - Path-separator assumptions in `profiles.rs`, `settings.rs`, `logger.rs` — audit for any hard-coded `/`.
   - `chrono` timezone support — verify the VM's system locale doesn't break parsing.

**Acceptance:** `/build-win` (check mode) reports `Finished dev [unoptimized + debuginfo] target(s)` with 0 errors.

### Task W4 — Tauri app runs on Windows (debug)

**Goal:** `/build-win debug` produces `binate-ui.exe` and it launches.

**Steps:**
1. Run `/build-win debug`. Fix any codegen- or link-time errors surfaced by the full build (distinct from `cargo check`).
2. On the VM, launch `C:\Users\user\Binate\binate-ui\src-tauri\target\debug\binate-ui.exe` interactively; confirm the window comes up.

**Acceptance:** App window renders; no panic on startup; `app_control_server` successfully binds to its Named Pipe (log line `AppControlServer: listening on \\.\pipe\binate-app`).

### Task W5 — Rust tests pass on Windows

**Goal:** `cargo test` produces the same green status on Windows as on macOS.

**Steps:**
1. `/build-win test` (add this mode to the skill if needed).
2. Expect failures in tests that hardcode `/tmp/...` paths, assume fork semantics, or use POSIX-only PTY flags — fix each.

**Acceptance:** `cargo test` on the VM has the same pass count as on macOS, modulo tests explicitly gated `#[cfg(unix)]`.

### Task W6 — Release bundle

**Goal:** `/build-win release` produces `.msi` and `.exe` installers.

**Steps:**
1. Run `/build-win release`. Expect `wix` (MSI) and `nsis` (exe) toolchains to be invoked by Tauri; these are downloaded on demand the first time.
2. Install the MSI on a clean Windows session; verify the app launches from the Start menu.

**Acceptance:** Installer produces a working Start-menu shortcut; app launches and a serial session can be opened against a test USB adapter passed through to the VM.

### Task W7 — CI for Windows

**Goal:** add a Windows build job to `.github/workflows/build.yml` so regressions are caught automatically.

**Steps:**
1. Add a `windows-latest` matrix entry that installs rustup + Node, runs `cargo check` against the Tauri workspace, runs `npm run build`, and runs `cargo test`.
2. Cache `~/.cargo` and `target/` between runs.

**Acceptance:** PRs to `main` show a green Windows build check.

## 7. Runbook Once Setup Is Done

After §3 is complete and Tasks W1–W3 have landed:

```bash
# From the Mac, repo root:
/build-win              # cargo check only — fastest
/build-win debug        # tauri build --debug --no-bundle
/build-win release      # full installer build
/build-win clean        # cargo clean + remove node_modules + rebuild (cargo check)
```

Rebuild times on a healthy VM (8 GB RAM / 4 vCPU):
- `cargo check` clean: 5–10 min (downloads ~600 crates)
- `cargo check` incremental: <30 s
- `tauri build --debug`: 8–15 min clean, ~1 min incremental
- `tauri build` (release + installers): 15–25 min clean
