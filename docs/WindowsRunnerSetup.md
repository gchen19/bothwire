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

## 0. Windows CI topology — read this first

All **gating** Windows CI runs on **one** fully-provisioned box —
**windows-runner** — whose runner is **interactive** (a scheduled task in
a logged-in desktop session, reached unattended via AutoLogon — see §4) so it
can run both the headless build and the WebView2-driven E2E suite on the same
machine. There is deliberately **no runner service** on this box; a session-0
service cannot host WebView2 (gh #199). The windows-runner-2/3 boxes are demoted to a
**non-gating** build smoke job.

| Job | `runs-on` label | Box | Runner mode | Gating? |
|-----|-----------------|-----|-------------|---------|
| `Tauri (Windows)` (build/clippy/cargo test) | `binate-win-build` | **windows-runner** | interactive (scheduled task) | yes |
| `E2E (Windows)` (WebdriverIO) | `binate-win-e2e` | **windows-runner** | interactive (scheduled task) | yes |
| `Windows build smoke` (clippy/cargo test) | `binate-win-smoke` | windows-runner-2 / windows-runner-3 | interactive | **no** (`continue-on-error`) |

Key points:

- **windows-runner runs the runner interactively, not as a service.** `E2E (Windows)`
  needs WebView2, which cannot initialize in session 0 (a Windows service has no
  desktop — see §4). The same interactive runner also runs the build job, so both
  land on one machine and E2E reuses the build's freshly-built `bothwire-ui.exe`
  (`clean: false` + wdio mtime-skip) instead of a cold rebuild.

- **Rust lives machine-level at `C:\rust\{cargo,rustup}`** on windows-runner, ACL'd for
  the interactive user *and* `NETWORK SERVICE`, so the paths hold no matter how
  the runner is launched. All E2E tooling (tauri-driver, msedgedriver) also lives
  under `C:\rust` (see §2). Both the `windows` and `windows-e2e` jobs set
  `CARGO_HOME: C:\rust\cargo` / `RUSTUP_HOME: C:\rust\rustup`.

  ```powershell
  New-Item -ItemType Directory -Force C:\rust | Out-Null
  # grant BOTH the interactive user and the service account access
  icacls C:\rust /grant "NETWORK SERVICE:(OI)(CI)M" "$env:USERNAME`:(OI)(CI)M"
  $env:CARGO_HOME='C:\rust\cargo'; $env:RUSTUP_HOME='C:\rust\rustup'
  # then run rustup-init with those env vars (see §1)
  ```

- **windows-runner-2 / windows-runner-3** carry `binate-win-smoke` and run only the
  advisory `windows-smoke` job (headless clippy + cargo test). They proved flaky
  for interactive WebView2 E2E (gh #136); `continue-on-error: true` means a flake
  there never reds the required gate. They keep their own per-user Rust at
  `C:\Users\user\.cargo` (matching the `windows-smoke` job's env).

Keep `binate-win-build` + `binate-win-e2e` on **exactly one box** (windows-runner).
To add a second build/E2E box, provision it identically (this guide) and mirror
the `C:\rust` layout — or parametrize the job paths via the runner's `.env`
(`CARGO_HOME` / `RUSTUP_HOME` / `MSEDGEDRIVER_DIR`) if you outgrow a single box.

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

# 2b. msedgedriver matching the box's WebView2 runtime
powershell -ExecutionPolicy Bypass -File bothwire-ui\scripts\sync-msedgedriver.ps1
```

### 2b. Keeping msedgedriver in step (gh #216)

**This is not a one-time step.** The WebView2 Evergreen runtime auto-updates on
Microsoft's schedule; msedgedriver is a file someone copied onto the box. They
drift, and msedgedriver refuses to drive a runtime of a different *major*
version — reported as the same opaque `session not created: DevToolsActivePort
file doesn't exist` that every other E2E environment fault produces. That is the
third distinct way gh #199's symptom has been reached.

[`bothwire-ui/scripts/sync-msedgedriver.ps1`](../bothwire-ui/scripts/sync-msedgedriver.ps1)
closes the loop: it reads the runtime version from the registry, resolves the
matching driver (the exact build when Microsoft publishes one, else the newest in
that major series via `LATEST_RELEASE_<major>_WINDOWS`), verifies the downloaded
binary reports the version asked for, and installs it into
`C:\rust\tools\msedgedriver` — the directory `build.yml` prepends to PATH for
the E2E job. The old driver is kept alongside as `msedgedriver.<major>.bak`.

```powershell
# See what's out of step, change nothing:
powershell -ExecutionPolicy Bypass -File bothwire-ui\scripts\sync-msedgedriver.ps1 -DryRun -PruneDuplicates

# Do it:
powershell -ExecutionPolicy Bypass -File bothwire-ui\scripts\sync-msedgedriver.ps1 -PruneDuplicates
```

Two things worth knowing:

- **`LATEST_RELEASE_<major>_WINDOWS` is served as UTF-16 with a BOM.** Read as
  text it gives NUL-separated digits that look like a version and match nothing.
  Decode the bytes (`[Text.Encoding]::Unicode.GetString($resp.Content)`).
- **`tauri-driver` resolves msedgedriver from PATH** (we pass no
  `--native-driver`), so a second copy earlier on PATH is the one that actually
  runs. This box carried two at different builds for a while, which meant
  reproducing a CI driver problem by hand silently exercised a *different binary*
  than CI did. `-PruneDuplicates` moves the extras aside; `e2e.ps1`'s preflight
  warns when it sees one.

### Why the sync is not wired into the E2E job

Deliberate, and worth not undoing. `e2e.ps1`'s preflight stays **fail-fast**:
auto-fetching inside the job would hide the drift and put a network dependency in
every run. The argument is in the numbers — the preflight identified a WebView2
major bump *by name* in 24 seconds, where the same condition cost 15 minutes of
unexplained `DevToolsActivePort` timeouts before gh #207. The failure message
names this script as the fix; that is the whole contract.

### Why the WebView2 runtime is not pinned

Considered and rejected. Disabling Evergreen's auto-update would make version
moves deliberate, but a stale WebView2 runtime is its own risk — it is the
browser engine the shipped app runs on, and users get the updated one whether we
do or not. Testing against a frozen engine trades a loud, cheap, well-diagnosed
CI failure for a quiet divergence from what users actually run.

---

## 2.5. Install com0com + provision virtual COM pairs (full E2E)

The `E2E (Windows)` job runs the **full** spec suite, including the serial /
scripting specs (`batch-debug`, `interactive-debug`, `scripting`). Those open a
real serial session, so they need a virtual serial port. POSIX uses a pty pair
(`e2e/virtual-serial.py`); Windows has no ptys, so we use **com0com** — a
signed, open-source null-modem driver that creates pairs of cross-wired,
kernel-emulated COM ports the app can open like real hardware. The orchestrator
([`bothwire-ui/scripts/e2e.ps1`](../bothwire-ui/scripts/e2e.ps1)) attaches a drainer
to the B side of each pair ([`bothwire-ui/e2e/virtual-serial-win.ps1`](../bothwire-ui/e2e/virtual-serial-win.ps1))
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
`BOTHWIRE_E2E_COM_PAIRS` env var (`"A=B;A=B;..."`); the default matches the four
pairs above. The serial specs index `BOTHWIRE_E2E_PORTS` 0..2, so at least three
pairs are required.

---

## 2.6. One-shot provisioning (recommended)

Rather than doing §2.4 (msedgedriver), §2.5 (com0com) and the Python check by
hand, run the idempotent provisioner, which installs/verifies all of them and
prints a readiness report. Run it **elevated** (com0com installs a driver):

```powershell
# Elevated PowerShell, from a checkout of the repo:
.\bothwire-ui\scripts\provision-e2e.ps1
# add Python too (off by default):
.\bothwire-ui\scripts\provision-e2e.ps1 -InstallPython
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
$token = (& gh api -X POST repos/gchen19/bothwire/actions/runners/registration-token --jq .token)

# 3c. Register (no --runasservice — we'll set up interactive mode in §4).
#     Pick a unique --name; this is how the runner appears in the repo UI.
.\config.cmd --url https://github.com/gchen19/bothwire --token $token `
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
E2E can reuse the build's prebuilt `bothwire-ui.exe` again) is tracked as a
follow-up; it requires provisioning the E2E toolchain + interactive mode on the
build box first.

---

## 4. Switch the runner to interactive mode

Why interactive instead of a Windows service: the `E2E (Windows)` job needs
WebView2, which can't initialize in session 0 (services don't have a
desktop). The fix is to run the runner in the logged-in desktop session
instead of under the service account.

One idempotent helper does the whole conversion —
[`bothwire-ui/scripts/convert-runner-interactive.ps1`](../bothwire-ui/scripts/convert-runner-interactive.ps1).
Run it **once, elevated**, from a checkout of the repo:

```powershell
powershell -ExecutionPolicy Bypass -File <repo>\bothwire-ui\scripts\convert-runner-interactive.ps1
```

**What it does (mirrors this box's existing `other-project E2E Runner`
interactive task):**

1. **Stops + disables** the `actions.runner.gchen19-Binate.windows-runner`
   Windows service, so the service and the interactive task never both try to
   claim the same runner agent.
2. **Registers a scheduled task** `Binate E2E Runner (interactive)` with
   `LogonType = Interactive`, an *at-logon* trigger for the desktop user, and
   action `cmd.exe /c C:\actions-runner-Binate\run.cmd` (restart 3×/1 min,
   no time limit). `LogonType=Interactive` means **no password is stored** —
   the task attaches to whatever desktop session the user is already logged
   into, which is where WebView2 works.
3. **Starts it immediately** (you're already logged in) and reports whether
   `Runner.Listener` came up.
4. Sets AC sleep/hibernate to **Never** so the box can't sleep out from under
   a CI run.

**Reboot behaviour — AutoLogon is required, and on windows-runner it is configured.**
The script itself does *not* set up AutoLogon: `LogonType=Interactive` stores no
password, so the at-logon trigger only fires once somebody actually logs in.
Without AutoLogon a reboot leaves the runner offline until a human notices —
which is precisely what happened before gh #199 (the runner sat offline for five
days, and "just start the service" then looked like a safe recovery; it isn't).

So on **windows-runner**, AutoLogon *is* configured, via Sysinternals
`Autologon64.exe` — it sets `AutoAdminLogon` / `DefaultUserName` /
`DefaultDomainName` under
`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon` and stores the
password as an encrypted LSA secret (**not** a readable `DefaultPassword`
registry value; if you see one of those, someone configured AutoLogon the unsafe
way — remove it and re-run `Autologon64.exe`). Reboot recovery is therefore
automatic: boot → AutoLogon as `user` → at-logon trigger → runner online.

Verify with:

```powershell
$w = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
Get-ItemProperty $w | Select-Object AutoAdminLogon, DefaultUserName, DefaultDomainName
# AutoAdminLogon should be 1; DefaultPassword should NOT be present
(Get-ScheduledTask -TaskName 'Binate E2E Runner (interactive)').Triggers.CimClass.CimClassName
# MSFT_TaskLogonTrigger
```

This does store a credential on the box, so it is a deliberate trade: a CI
runner that cannot silently disappear for days, at the cost of a machine that
logs itself in. If you provision a second box without AutoLogon, expect to babysit
it after every reboot.

**Recovering an offline runner — do NOT start the service (gh #199).** When the
box shows offline, the fix is to log in as the desktop user and start the
scheduled task:

```powershell
Start-ScheduledTask -TaskName 'Binate E2E Runner (interactive)'
Get-ScheduledTask -TaskName 'Binate E2E Runner (interactive)' | Select-Object State
```

Starting the `actions.runner.gchen19-Binate.windows-runner` service
instead *looks* like it works — the box goes online and `Tauri (Windows)`
passes, because a build needs no desktop — but the service runs as
`NT AUTHORITY\NETWORK SERVICE` in session 0, so every E2E spec dies on
`DevToolsActivePort file doesn't exist`. That happened on 2026-07-31 and cost
three 15-minute red runs.

Two things now stand between that mistake and a red board:

1. **The service is deleted on windows-runner**, not merely `Disabled` —
   `bothwire-ui/scripts/remove-runner-service.ps1` (run elevated). `Disabled` only
   made the wrong recovery a bad idea; deleting makes it unreachable. The script
   refuses to run unless the interactive task is Running with a live
   `Runner.Listener`, so it can't take the box offline, and it leaves the runner
   *registration* alone — only the Windows service goes. If you ever need it
   back: `C:\actions-runner-Binate\config.cmd --runasservice`.
2. **`e2e.ps1` preflights** for session 0 and for a service account, and fails in
   about a second naming this cause and the correct recovery — instead of seven
   two-minute WebDriver timeouts that name nothing.

On a newly provisioned box, run `remove-runner-service.ps1` right after
`convert-runner-interactive.ps1`.

---

## 5. Harden the box (optional)

`convert-runner-interactive.ps1` already covers the essentials CI needs — the
scheduled task auto-restarts the runner 3× on exit, and AC sleep/hibernate are
set to Never. For a long-lived box you may additionally want to disable USB
selective suspend and NIC power management (Device Manager → each device →
Power Management), which can otherwise perturb a com0com/serial E2E run.

---

## 6. Verify the runner is listening

The conversion script starts the runner for you; confirm it interactively:

```powershell
# The service should not exist at all (Stopped + Disabled if you haven't yet run
# remove-runner-service.ps1); the task should be Running.
Get-Service actions.runner.gchen19-Binate.windows-runner -ErrorAction SilentlyContinue |
    Select Status,StartType
Get-ScheduledTask -TaskName 'Binate E2E Runner (interactive)' | Select State
Get-Process Runner.Listener -ErrorAction SilentlyContinue | Select Id,StartTime
```

On GitHub (Settings → Actions → Runners) `windows-runner` should show
**Idle/online**. For a true unattended check, **reboot** and — without touching
the box — confirm the runner returns to `Listening for Jobs` on its own. That is
the one test that proves AutoLogon plus the at-logon trigger actually close the
loop; everything else only proves the runner is up *right now*.

---

## 7. Validate end-to-end

Confirm the new runner is registered and idle:

```powershell
& gh api repos/gchen19/bothwire/actions/runners --jq '.runners[] | "\(.name) [\(.status)] labels=\(.labels | map(.name) | join(\",\"))"'
```

You should see your new runner alongside any existing ones, with
`status=online`.

Then trigger a CI run on `main` (or any branch) and watch where the
Windows jobs land:

```powershell
& gh workflow run "Build & Test" --repo gchen19/bothwire --ref main
# Wait a few seconds, then:
& gh run list --repo gchen19/bothwire --branch main --limit 1
& gh run view <run-id> --repo gchen19/bothwire --json jobs --jq '.jobs[] | select(.name | startswith("Tauri (Windows)") or startswith("E2E (Windows)")) | "\(.name) on \(.runner_name): \(.status)"'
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
$token = (& gh api -X POST repos/gchen19/bothwire/actions/runners/remove-token --jq .token)
.\config.cmd remove --token $token
```

Or remove via web UI: Settings → Actions → Runners → ⋯ → Remove runner.
