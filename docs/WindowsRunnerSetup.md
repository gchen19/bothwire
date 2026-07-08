# Windows Runner Setup

Step-by-step guide for provisioning a fresh Windows 11 box as a self-hosted
GitHub Actions runner for this repository. End state: the new machine runs
the `Tauri (Windows)` and `E2E (Windows)` CI jobs alongside (or in place of)
the original `binate-win` runner.

Companion to [WindowsBuildSetup.md](WindowsBuildSetup.md) — that doc covers
*how the Windows build works* (toolchain, IPC backend, gotchas); this one
covers *how to wire up a runner that builds it*.

> **Time:** ~90–120 min wall clock, mostly waiting on Visual Studio Build
> Tools (~6–8 GB) and `cargo install tauri-driver` to compile.
>
> **Privileges required:** local Administrator on the target box.

---

## 0. Two Windows runners — read this first

As of the `binate-win-build` split, the two Windows CI jobs run on **different
boxes**, targeted by different labels:

| Job | `runs-on` label | Box | Runner mode | Rust location |
|-----|-----------------|-----|-------------|---------------|
| `Tauri (Windows)` (build/clippy/cargo test) | `binate-win-build` | **windows-runner** | **service** (`NT AUTHORITY\NETWORK SERVICE`) | `C:\rust\{cargo,rustup}` (machine-level, ACL'd) |
| `E2E (Windows)` (WebdriverIO) | `binate-win-e2e` | windows-runner-2 / windows-runner-3 | **interactive** (AutoLogon as `user`) | `C:\Users\user\.rustup` |

Why the difference:

- The **build box** runs the runner as a Windows **service** for
  unattended reliability. A service account has **no interactive user profile**,
  so `$USERPROFILE` points at the service profile — a per-user
  `C:\Users\<you>\.cargo` install would be both wrong and inaccessible. Install
  Rust to a **machine-level** dir instead and grant the service account access:

  ```powershell
  New-Item -ItemType Directory -Force C:\rust | Out-Null
  icacls C:\rust /grant "NETWORK SERVICE:(OI)(CI)M"
  $env:CARGO_HOME='C:\rust\cargo'; $env:RUSTUP_HOME='C:\rust\rustup'
  # then run rustup-init with those env vars (see §1)
  ```

  The `windows` job sets `CARGO_HOME: C:\rust\cargo` / `RUSTUP_HOME: C:\rust\rustup`.

- The **E2E box** must run the runner **interactively** (WebView2 can't init in
  session 0 — see §4), so it has a real user profile and keeps the
  `C:\Users\user\.rustup` install. Its `windows-e2e` job still hardcodes those
  paths + `C:\Users\user\tools\msedgedriver`.

`binate-win-build` must live on **exactly one box**. Transitioning E2E + the
vitest unit tests onto windows-runner is tracked in follow-up issues.

---

## 0b. Path coupling for the E2E box

The `E2E (Windows)` job hardcodes these absolute paths:

```yaml
env:
  CARGO_HOME: C:\Users\user\.cargo
  RUSTUP_HOME: C:\Users\user\.rustup
# ...and later:
Add-Content -Path $env:GITHUB_PATH -Value "C:\Users\user\tools\msedgedriver"
```

Pick one of these strategies before you start:

**A. Match the paths (simplest, zero workflow changes).** Create a local
Windows account named **`user`** on the new box, do all subsequent steps
while signed in as that account. Both runners then share the same paths —
nothing else needs to change.

**B. Use your own username, make the workflow portable (one small PR).**
Pick whatever username you want, then swap the hardcoded paths in
`.github/workflows/build.yml` for `$env:USERPROFILE`-derived equivalents.
Example diff:

```diff
-    env:
-      CARGO_HOME: C:\Users\user\.cargo
-      RUSTUP_HOME: C:\Users\user\.rustup
+    # Each runner sets CARGO_HOME/RUSTUP_HOME/MSEDGEDRIVER_DIR in its
+    # .env file before the Listener starts — see WindowsRunnerSetup.md §3.
```

…and in the runner's `.env`:

```
CARGO_HOME=C:\Users\<user>\.cargo
RUSTUP_HOME=C:\Users\<user>\.rustup
MSEDGEDRIVER_DIR=C:\Users\<user>\tools\msedgedriver
```

…with the workflow's "Put X on PATH" step reading `MSEDGEDRIVER_DIR` instead
of a literal. This is the right long-term shape if you're ever going to
have more than two runners.

The rest of this guide assumes strategy **A** for concreteness. Strategy B
is the same flow with `<user>` substituted everywhere and the workflow
change applied first.

---

## 1. Install the build toolchain

Sign in as `user` (or your chosen account). Open an **elevated PowerShell**
and run:

```powershell
# Bypass execution policy for this one session so we can run scripts.
Set-ExecutionPolicy Bypass -Scope Process -Force

# 1a. Visual Studio 2022 Build Tools — C++ workload (~6-8 GB)
# Rust on Windows links via MSVC's link.exe; the bare installer skips the
# C++ workload, so name the components explicitly.
winget install --id Microsoft.VisualStudio.2022.BuildTools `
  --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools `
              --add Microsoft.VisualStudio.Component.Windows11SDK.22621"

# 1b. Rust (stable, MSVC toolchain)
winget install --id Rustlang.Rustup
# Open a NEW shell so the PATH change takes effect, then:
rustup default stable-x86_64-pc-windows-msvc

# 1c. Node 22 LTS
winget install --id OpenJS.NodeJS.LTS

# 1d. (Recommended) GitHub CLI for diagnostics
winget install --id GitHub.cli
```

**Reboot** after the VS Build Tools install — it registers environment
variables that don't propagate to existing shells.

**Verify** in a fresh shell:

```powershell
cl.exe        # MSVC compiler — should print its banner
cargo --version
rustc --version
node --version
```

WebView2 ships with Windows 11; only install if a future step complains:

```powershell
winget install --id Microsoft.EdgeWebView2Runtime
```

---

## 2. Install the E2E driver toolchain

The `E2E (Windows)` job drives the real `.exe` through `tauri-driver` →
`msedgedriver` → WebView2. Both helpers need to exist on the runner.

```powershell
# 2a. tauri-driver — Rust binary, lands in %CARGO_HOME%\bin
cargo install tauri-driver
# ~5-10 min on first install (compiles a couple dozen crates)

# 2b. msedgedriver matching the box's installed Edge
$edgeVer = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{56EB18F8-B008-4CBD-B6D2-8C97FE7E9062}' -ErrorAction SilentlyContinue).pv
if (-not $edgeVer) {
    # Fallback: read the Application directory name (a version folder)
    $edgeVer = (Get-ChildItem 'C:\Program Files (x86)\Microsoft\Edge\Application' |
                Where-Object Name -match '^\d' | Select-Object -First 1).Name
}
Write-Host "Edge version: $edgeVer"

$dir = 'C:\Users\user\tools\msedgedriver'
New-Item -ItemType Directory -Force $dir | Out-Null
Set-Location $dir
& curl.exe -fLsS -o edgedriver_win64.zip "https://msedgedriver.microsoft.com/$edgeVer/edgedriver_win64.zip"
Expand-Archive -Force edgedriver_win64.zip -DestinationPath .
& .\msedgedriver.exe --version  # confirm it matches $edgeVer
```

---

## 2.5. Install com0com + provision virtual COM pairs (full E2E)

The `E2E (Windows)` job runs the **full** spec suite, including the serial /
scripting specs (`batch-debug`, `interactive-debug`, `scripting`). Those open a
real serial session, so they need a virtual serial port. POSIX uses a pty pair
(`e2e/virtual-serial.py`); Windows has no ptys, so we use **com0com** — a
signed, open-source null-modem driver that creates pairs of cross-wired,
kernel-emulated COM ports the app can open like real hardware. The orchestrator
([`binate-ui/scripts/e2e.ps1`](../binate-ui/scripts/e2e.ps1)) attaches a drainer
to the B side of each pair ([`binate-ui/e2e/virtual-serial-win.ps1`](../binate-ui/e2e/virtual-serial-win.ps1))
— the Windows analogue of the pty master drain.

Provisioning installs a kernel driver and needs Administrator, so it's a
**one-time** setup step (the pairs persist across reboots), not a per-run action.

```powershell
# Elevated PowerShell.

# 2.5a. Install com0com. The official build is on SourceForge; the signed
# (com0com-3.0.0.0-i386-and-x64-signed) package is required so Windows loads
# the driver without test-signing mode. winget has it on most channels:
winget install --id com0com.com0com
# If winget can't find it, download the *signed* installer from
# https://sourceforge.net/projects/com0com/files/com0com/ and run it. During
# setup, DON'T rely on the default CNCA0/CNCB0 pair — we name ours explicitly
# below so the serialport crate sees them as COMxx.

# 2.5b. setupc.exe is the com0com CLI; it lands in the install dir.
$com0com = "C:\Program Files (x86)\com0com"
Set-Location $com0com

# 2.5c. Create the four pairs the harness expects (A side -> app, B side ->
# drainer). Naming them COM91..COM98 keeps them clear of any real hardware.
.\setupc.exe install PortName=COM91 PortName=COM92
.\setupc.exe install PortName=COM93 PortName=COM94
.\setupc.exe install PortName=COM95 PortName=COM96
.\setupc.exe install PortName=COM97 PortName=COM98

# 2.5d. Verify the ports are present.
[System.IO.Ports.SerialPort]::GetPortNames() | Sort-Object
# Expect COM91..COM98 to appear.

# 2.5e. (Recommended) put setupc.exe on PATH so e2e.ps1 can self-provision a
# missing pair as a fallback, and so future maintenance is one command.
[Environment]::SetEnvironmentVariable(
  "Path", "$([Environment]::GetEnvironmentVariable('Path','Machine'));$com0com", "Machine")
```

The A-side port names the harness uses are configurable via the
`BINATE_E2E_COM_PAIRS` env var (`"A=B;A=B;..."`); the default matches the four
pairs above. The serial specs index `BINATE_E2E_PORTS` 0..2, so at least three
pairs are required.

---

## 2.6. One-shot provisioning (recommended)

Rather than doing §2.4 (msedgedriver), §2.5 (com0com) and the Python check by
hand, run the idempotent provisioner, which installs/verifies all of them and
prints a readiness report. Run it **elevated** (com0com installs a driver):

```powershell
# Elevated PowerShell, from a checkout of the repo:
.\binate-ui\scripts\provision-e2e.ps1
# add Python too (off by default):
.\binate-ui\scripts\provision-e2e.ps1 -InstallPython
```

It ensures: the four com0com pairs (COM91..COM98), `tauri-driver` (via
`cargo install`), an `msedgedriver` matching the box's Edge major version
(auto-downloaded if missing/outdated), Python 3 on PATH, and WebView2. It exits
non-zero with a `NOT READY` summary if anything is still blocking. Re-run it
after an Edge update to refresh msedgedriver. It does **not** install the base
build toolchain (Rust/Node/VS Build Tools) — that's §1.

> Authored on macOS alongside the harness (PR #39) and **unverified on Windows**;
> expect to iterate on the first real run.

---

## 3. Register the GitHub Actions runner

```powershell
# 3a. Download + extract the runner (latest stable version — check
#     https://github.com/actions/runner/releases for newer)
mkdir C:\actions-runner -Force | Out-Null
Set-Location C:\actions-runner
Invoke-WebRequest -Uri https://github.com/actions/runner/releases/download/v2.334.0/actions-runner-win-x64-2.334.0.zip -OutFile runner.zip
Expand-Archive -Path runner.zip -DestinationPath .

# 3b. Get a fresh registration token from the repo. Either:
#   - Web UI: Settings → Actions → Runners → "New self-hosted runner"
#   - gh CLI (one-liner):
$token = (& gh api -X POST repos/gchen19/Binate/actions/runners/registration-token --jq .token)

# 3c. Register (no --runasservice — we'll set up interactive mode in §4).
#     Pick a unique --name; this is how the runner appears in the repo UI.
.\config.cmd --url https://github.com/gchen19/Binate --token $token `
  --name "$env:COMPUTERNAME" --labels windows,binate-win,binate-win-e2e `
  --replace --unattended
```

**Labels — build vs E2E are now split across two boxes.** The two Windows jobs
target **different** labels (see §0):

- `Tauri (Windows)` (build/clippy/cargo test) → `runs-on: [self-hosted, windows,
  binate-win-build]` → **windows-runner** (runner as a **service**; needs
  only the Rust MSVC toolchain + VS Build Tools, §1).
- `E2E (Windows)` (WebdriverIO) → `runs-on: [self-hosted, windows,
  binate-win-e2e]` → windows-runner-2 / windows-runner-3 (runner **interactive**,
  §4; needs the full E2E toolchain — tauri-driver / msedgedriver / com0com /
  Python, §2–§2.6).

So a **build-only** box (this section's outcome for windows-runner)
registers with just `--labels windows,binate-win-build` and can run as a
service — skip §2/§2.5/§2.6 (E2E toolchain) and §4 (interactive mode). An
**E2E** box registers with `--labels windows,binate-win,binate-win-e2e` and
does the full guide.

Give **each** of `binate-win-build` and `binate-win-e2e` to **exactly one box**
— jobs pin there, and a box carrying a label but missing that job's toolchain
will fail whenever GitHub picks it. Consolidating both jobs onto one box (so
E2E can reuse the build's prebuilt `binate-ui.exe` again) is tracked as a
follow-up; it requires provisioning the E2E toolchain + interactive mode on the
build box first.

---

## 4. Switch the runner to interactive mode

Why interactive instead of a Windows service: the `E2E (Windows)` job needs
WebView2, which can't initialize in session 0 (services don't have a
desktop). The standard fix is to run the runner as a console process in a
logged-in user session with AutoLogon.

Two helper scripts live in the repo at [`scripts/`](../scripts/). They're
pure PowerShell and prompt for the Windows password interactively — the
password never leaves the box.

- [`scripts/set-runner-interactive.ps1`](../scripts/set-runner-interactive.ps1)
- [`scripts/harden-runner.ps1`](../scripts/harden-runner.ps1) (used in §5)

```powershell
# Elevated PowerShell, from a checkout of the repo
Set-ExecutionPolicy Bypass -Scope Process -Force

# 4a. Configures AutoLogon (Sysinternals Autologon64.exe, encrypted in
#     registry) and adds a Startup-folder shortcut to run.cmd.
#     Prompts once for your Windows password.
& <repo>\scripts\set-runner-interactive.ps1
```

**What this changes:** the box will sign in as `user` automatically on
every boot, and a `cmd.exe` window running the runner appears in the
desktop session.

---

## 5. Harden the box

```powershell
# Same elevated PowerShell as §4.

# Disables hibernate, USB selective suspend (AC+DC), NIC power management,
# and installs a restart-loop wrapper so run.cmd auto-relaunches if it ever
# exits (interactive mode loses the SCM's failure-recovery actions).
& <repo>\scripts\harden-runner.ps1
```

---

## 6. Start the runner

```powershell
# Open a regular (NON-elevated) PowerShell — this is what AutoLogon would
# use too. The Startup shortcut now points at run-loop.cmd from §5.
Set-Location C:\actions-runner
.\run-loop.cmd
```

You should see version info, then `Connected to GitHub`, then
`Listening for Jobs`. Leave the window open (or minimised); closing it
stops the runner.

For a true unattended verification, **reboot**. AutoLogon will sign you
in, the Startup shortcut launches `run-loop.cmd`, and the runner should
reach `Listening for Jobs` on its own.

---

## 7. Validate end-to-end

Confirm the new runner is registered and idle:

```powershell
& gh api repos/gchen19/Binate/actions/runners --jq '.runners[] | "\(.name) [\(.status)] labels=\(.labels | map(.name) | join(\",\"))"'
```

You should see your new runner alongside any existing ones, with
`status=online`.

Then trigger a CI run on `main` (or any branch) and watch where the
Windows jobs land:

```powershell
& gh workflow run "Build & Test" --repo gchen19/Binate --ref main
# Wait a few seconds, then:
& gh run list --repo gchen19/Binate --branch main --limit 1
& gh run view <run-id> --repo gchen19/Binate --json jobs --jq '.jobs[] | select(.name | startswith("Tauri (Windows)") or startswith("E2E (Windows)")) | "\(.name) on \(.runner_name): \(.status)"'
```

A successful first run on the new box validates the full chain: toolchain
present, runner registered, interactive session up, WebView2 launches.

---

## 8. Troubleshooting

- **"session not created: DevToolsActivePort file doesn't exist"** during
  the `E2E (Windows)` job → the runner is in session 0 (still a service,
  or `run.cmd` was launched from an elevated shell that isolates from the
  desktop). Re-run §4 and re-launch from a non-elevated PowerShell.
- **`Error: spawn EINVAL` during `npm` calls** → unrelated to runner mode;
  this is the Node 20+ CVE-2024-27980 mitigation for `.cmd`/`.bat` files.
  The workflow's wdio config already handles it (`shell: true` on Windows).
- **`PSSecurityException` on step scripts** → the runner inherited
  `ExecutionPolicy=Restricted`. The workflow uses
  `shell: "powershell -ExecutionPolicy Bypass -Command \". '{0}'\""` to
  bypass per-step. No machine-wide policy change needed.
- **"The self-hosted runner lost communication"** → transient network/
  GitHub event, NOT a code failure. Re-run the failed jobs (`gh run rerun
  <id> --failed`). The hardening in §5 reduces the likelihood by
  disabling NIC power management.
- **Workspace path mismatch** → if you went with strategy B (different
  username) but didn't update the workflow, jobs will fail at the
  `CARGO_HOME` line. Either match the path (strategy A) or land the
  workflow change.

---

## 9. Decommissioning a runner

To remove a runner (e.g. when retiring an old box):

```powershell
# On the runner box, in C:\actions-runner:
$token = (& gh api -X POST repos/gchen19/Binate/actions/runners/remove-token --jq .token)
.\config.cmd remove --token $token
```

Or remove via web UI: Settings → Actions → Runners → ⋯ → Remove runner.
