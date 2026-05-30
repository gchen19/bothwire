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

## 0. Path coupling — read this first

The CI workflow currently hardcodes two absolute paths in the
`Tauri (Windows)` / `E2E (Windows)` jobs:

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
  --name "$env:COMPUTERNAME" --labels windows,binate-win `
  --replace --unattended
```

`--labels windows,binate-win` matches the workflow's `runs-on: [self-hosted,
windows, binate-win]` — both labels must be present on every runner that
should pick up these jobs. If the original `binate-win` runner is still
registered, GitHub will distribute jobs across whichever is idle.

---

## 4. Switch the runner to interactive mode

Why interactive instead of a Windows service: the `E2E (Windows)` job needs
WebView2, which can't initialize in session 0 (services don't have a
desktop). The standard fix is to run the runner as a console process in a
logged-in user session with AutoLogon.

The session that originally set up the `binate-win` runner shipped two
helper scripts in the user's tools directory. Copy them over from the
existing runner, or recreate them with the same content:

- `C:\Users\user\tools\set-runner-interactive.ps1`
- `C:\Users\user\tools\harden-runner.ps1`

Both scripts are pure PowerShell and prompt for the Windows password
interactively. They are intentionally not in the repo (per-box, secret-
adjacent).

```powershell
# Elevated PowerShell
Set-ExecutionPolicy Bypass -Scope Process -Force

# 4a. Configures AutoLogon (Sysinternals Autologon64.exe, encrypted in
#     registry) and adds a Startup-folder shortcut to run.cmd.
#     Prompts once for your Windows password.
& C:\Users\user\tools\set-runner-interactive.ps1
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
& C:\Users\user\tools\harden-runner.ps1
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
