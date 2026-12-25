# Developing on Windows

The app, the CLI and the MCP server build and run on Windows 10 and 11, x64. This
page has the setup and the traps that differ from macOS and Linux.

What is tested: CI builds and lints the Windows code and runs the Rust and
TypeScript tests. It also drives the real app in a window, but without a COM port, so
the tests that connect to one run only by hand. No test uses a physical serial adapter on Windows, so reports of how yours
behaves are welcome.

## Setup

1. **Visual Studio 2022 Build Tools** with the C++ workload (6 to 8 GB). Rust uses
   its linker. Name the workload; the plain installer leaves it out.

   ```powershell
   winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.22621"
   ```

2. **Rust**, with the MSVC toolchain. `rust-toolchain.toml` picks the version.

   ```powershell
   winget install --id Rustlang.Rustup
   ```

3. **Node.js 22.**
4. **WebView2 runtime.** Windows 11 and up-to-date Windows 10 have it. If the app
   says it is missing: `winget install --id Microsoft.EdgeWebView2Runtime`.

## Build and test

From `bothwire-ui\`:

```powershell
npm ci
npm test
npx tauri build --debug --no-bundle     # src-tauri\target\debug\bothwire-ui.exe

cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test                              # tests that need a pty are skipped
```

Clippy on Windows is the only check that sees the `#[cfg(windows)]` code. Without
`--no-bundle`, Tauri downloads the WiX and NSIS tools and builds the installers.

If vitest times out while starting its workers on a slow machine, set
`VITEST_SINGLE_FORK=1`.

## End-to-end tests

```powershell
cargo install tauri-driver
npm run e2e:win          # one spec; needs no serial port
npm run e2e:win:full     # all specs; needs virtual COM ports
powershell -ExecutionPolicy Bypass -File scripts\e2e.ps1 -NoSerial   # what CI runs
```

- `msedgedriver.exe` must be on `PATH`, and its major version must match the
  **WebView2 runtime**, not the Edge browser. The runtime updates itself and the
  driver does not, so expect to replace it now and then: `scripts\sync-msedgedriver.ps1`
  downloads the right one. `scripts\e2e.ps1` checks this before it starts.
- The full suite needs [com0com](https://com0com.sourceforge.net/), a driver that
  makes pairs of connected COM ports. Create four pairs, COM91 to COM98, or name
  others in `BOTHWIRE_E2E_COM_PAIRS`.
- Run them in a logged-in desktop session. In a Windows service or over SSH,
  WebView2 has no desktop and fails with "DevToolsActivePort file doesn't exist".
- Do not run them from an administrator prompt: WebView2 150 and later ignores the
  driver's settings for an elevated app, and fails with the same message. CI has to
  run as administrator and sets a machine-wide policy for it (`build.yml`).

How the harness gets around two Windows problems (`e2e/wdio.conf.ts`):

- `npx` is `npx.cmd`, which Node refuses to start without `shell: true`.
- `msedgedriver` attaches before Tauri has opened the page and does not follow, so
  a hook opens `http://tauri.localhost/` itself.

## Local sockets

The CLI, the MCP server and scripts talk to the app over a local socket. All of it
goes through `src-tauri/src/ipc.rs`; no other file may use `std::os::unix::net`.

| | macOS and Linux | Windows |
|---|---|---|
| What it is | Unix domain socket | Named pipe, through the `interprocess` crate |
| Address | `/tmp/bothwire-<name>.sock` | `\\.\pipe\bothwire-<name>` |

Named pipes behave differently in ways that compile and then hang:

- **There is no read timeout.** `LocalStream::set_read_timeout` does nothing on
  Windows. To read with a deadline, block in a separate thread and wait on a
  channel with a timeout. See `spawn_line_reader` in `src/bin/bothwire_mcp.rs`.
- **Reading 0 bytes is not the end.** On a non-blocking pipe it means "nothing
  yet". A real disconnect is an error.
- **Half a shutdown does nothing.** `LocalWriter::shutdown` returns `Ok(())`. The
  pipe closes only when both halves are dropped, so dropping the sender alone does
  not wake the other side.

## Other differences

- Local shell sessions start `%COMSPEC%`, usually `cmd.exe`. Their tab shows the folder
  only if the shell sends it (OSC 7), because Windows has no simple way to ask a process.
- Scripts are run with `py -3`, then `python`, then `python3`, whichever is found.
- The installers do not put the CLI or the MCP server on `PATH`.
