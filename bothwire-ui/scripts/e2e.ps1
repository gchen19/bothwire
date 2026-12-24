<#
.SYNOPSIS
  Windows end-to-end test orchestrator - the PowerShell counterpart of
  scripts/e2e.sh.

.DESCRIPTION
  Mirrors the POSIX runner:
    - POSIX creates a POOL of pty pairs (virtual-serial.py) so each serial spec
      gets its own isolated port; Windows uses a pool of com0com null-modem COM
      pairs instead (virtual-serial-win.ps1 drains the B side of each).
    - POSIX exports BOTHWIRE_EXTRA_PORTS / BOTHWIRE_E2E_PORTS with the slave paths;
      Windows exports the A-side COM port names the same way.
    - The app build (tauri build --debug, frontend embedded) + tauri-driver are
      started/stopped from wdio.conf.ts (which already branches on
      process.platform === "win32" for msedgedriver/BiDi), so this script only
      handles the serial harness + process cleanup.

  Unlike POSIX, the com0com pairs are NOT created per run: com0com is a kernel
  driver and needs Administrator, so installing it is a one-time step
  (docs/dev/Windows.md, "End-to-end tests"). This script expects the pairs
  to exist and only attaches a drainer to each B side. If setupc.exe (the com0com
  CLI) is on PATH and a pair is missing, it tries to create it.

  Without com0com, -NoSerial runs the specs that open no serial session. That is
  what CI does.

.PARAMETER NoSerial
  Skip the COM pairs, and every spec that needs one (those that read
  BOTHWIRE_E2E_PORTS). The specs left out are printed.

.PARAMETER WdioArgs
  Extra args forwarded to `npx wdio run e2e/wdio.conf.ts` (e.g. --spec <glob>).
  With none, all specs in e2e/specs/ run.

.NOTES
  Runs under stock Windows PowerShell 5.1. Pair list is configurable via the
  BOTHWIRE_E2E_COM_PAIRS env var ("A=B;A=B;..."); defaults to four pairs so the
  serial specs (which index BOTHWIRE_E2E_PORTS 0..2) each get a dedicated port.

  Set BOTHWIRE_E2E_SKIP_PREFLIGHT=1 to bypass the environment preflight below.
#>
[CmdletBinding()]
param(
    [switch]$NoSerial,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$WdioArgs
)

$ErrorActionPreference = "Stop"

# cd to bothwire-ui (scripts/.. ), matching `cd "$(dirname "$0")/.."` in e2e.sh.
Set-Location (Join-Path $PSScriptRoot "..")

# -- Preflight (gh #199) ----------------------------------------------------
# Both checks below fail fast on conditions that otherwise cost 15 minutes:
# msedgedriver can only report "session not created: DevToolsActivePort file
# doesn't exist" after its own 2-minute timeout, once per spec, and that message
# names neither cause. Bypass with BOTHWIRE_E2E_SKIP_PREFLIGHT=1.

# 1. Interactive desktop. WebView2 needs a window station; in session 0 (a
#    Windows service) the browser process dies before it writes
#    DevToolsActivePort. On a GitHub-hosted machine this only reports: nothing
#    could be done about it there, and the specs themselves are the test.
function Assert-InteractiveDesktop {
    $sessionId = (Get-Process -Id $PID).SessionId
    $account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $serviceAccounts = @(
        "NT AUTHORITY\SYSTEM",
        "NT AUTHORITY\NETWORK SERVICE",
        "NT AUTHORITY\LOCAL SERVICE"
    )
    $isServiceAccount = $serviceAccounts -contains $account

    Write-Host "preflight: session $sessionId, account $account"
    if ($sessionId -ne 0 -and -not $isServiceAccount) { return }
    if ($env:RUNNER_ENVIRONMENT -eq "github-hosted") {
        Write-Host "preflight: WARNING - no interactive desktop; WebView2 may not start."
        return
    }

    $why = if ($sessionId -eq 0) { "session 0" } else { "the service account $account" }
    throw @"
E2E cannot run here: this process is in $why, which has no interactive desktop.
WebView2 exits immediately without a window station, so every spec would fail
with "session not created: DevToolsActivePort file doesn't exist" (gh #199).

  session id : $sessionId (must not be 0)
  account    : $account

Run it from a logged-in desktop session, not from a service or over SSH.
"@
}

# 2. Driver / runtime version match. msedgedriver refuses to drive a WebView2
#    runtime of a different major version, and reports it as the same opaque
#    DevToolsActivePort failure. Note tauri-driver resolves msedgedriver from
#    PATH (we pass no --native-driver), so check the one PATH actually picks.
function Assert-DriverMatchesWebView2 {
    $cmd = Get-Command msedgedriver.exe -ErrorAction SilentlyContinue
    if (-not $cmd) {
        Write-Host "preflight: msedgedriver.exe not on PATH; tauri-driver may download one."
        return
    }

    $driverVersion = $null
    try {
        $out = & $cmd.Source --version 2>&1 | Out-String
        if ($out -match "(\d+)\.(\d+)\.(\d+)\.(\d+)") { $driverVersion = $Matches[0] }
    } catch { }

    # WebView2 Evergreen runtime records its version under the EdgeUpdate client
    # GUID; the install can be machine-wide (64- or 32-bit view) or per-user.
    $guid = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    $runtimeVersion = $null
    foreach ($root in @("HKLM:\SOFTWARE\WOW6432Node", "HKLM:\SOFTWARE", "HKCU:\SOFTWARE")) {
        $key = Join-Path $root "Microsoft\EdgeUpdate\Clients\$guid"
        $pv = (Get-ItemProperty -Path $key -Name pv -ErrorAction SilentlyContinue).pv
        if ($pv) { $runtimeVersion = $pv; break }
    }

    if (-not $driverVersion -or -not $runtimeVersion) {
        Write-Host "preflight: skipping version check (driver='$driverVersion' runtime='$runtimeVersion')."
        return
    }

    Write-Host "preflight: msedgedriver $driverVersion ($($cmd.Source)) vs WebView2 runtime $runtimeVersion"
    $driverMajor = $driverVersion.Split(".")[0]
    $runtimeMajor = $runtimeVersion.Split(".")[0]
    if ($driverMajor -ne $runtimeMajor) {
        throw @"
msedgedriver major version $driverMajor does not match the installed WebView2
runtime major version $runtimeMajor. msedgedriver refuses to drive a runtime of
a different major version and reports it as "session not created:
DevToolsActivePort file doesn't exist" (gh #199).

  driver  : $driverVersion  ($($cmd.Source))
  runtime : $runtimeVersion

Re-sync the driver, then re-run:

  powershell -ExecutionPolicy Bypass -File bothwire-ui\scripts\sync-msedgedriver.ps1

That reads the runtime version and installs the matching driver. Put the
directory it prints first on PATH.
"@
    }
    if ($driverVersion -ne $runtimeVersion) {
        Write-Host "preflight: WARNING - driver and runtime build differ (majors match, so proceeding)."
    }

    # tauri-driver resolves msedgedriver from PATH, so a second copy earlier on
    # PATH is the one that actually runs (gh #216).
    $others = @(Get-Command msedgedriver.exe -All -ErrorAction SilentlyContinue |
                ForEach-Object { $_.Source } |
                Where-Object { $_ -and $_ -ne $cmd.Source })
    foreach ($dup in $others) {
        Write-Host "preflight: WARNING - a second msedgedriver is on PATH: $dup"
        Write-Host "preflight:           run sync-msedgedriver.ps1 -PruneDuplicates to remove it."
    }
}

if ($env:BOTHWIRE_E2E_SKIP_PREFLIGHT -eq "1") {
    Write-Host "preflight: skipped (BOTHWIRE_E2E_SKIP_PREFLIGHT=1)"
} else {
    Assert-InteractiveDesktop
    Assert-DriverMatchesWebView2
}

# -- Per-run isolation (gh #134) -------------------------------------------
# Dynamic WebDriver port so two runs on the same machine don't fight
# over one tauri-driver (the old fixed 4444 silently reused whichever driver was
# already up). wdio.conf.ts reads BOTHWIRE_WDIO_PORT. Bind port 0 to have the OS
# pick a free port, then release it for tauri-driver to claim.
function Get-FreePort {
    $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $p = $l.LocalEndpoint.Port
    $l.Stop()
    return $p
}
if (-not $env:BOTHWIRE_WDIO_PORT) { $env:BOTHWIRE_WDIO_PORT = [string](Get-FreePort) }
if (-not $env:BOTHWIRE_WDIO_NATIVE_PORT) { $env:BOTHWIRE_WDIO_NATIVE_PORT = [string](Get-FreePort) }
Write-Host "BOTHWIRE_WDIO_PORT=$($env:BOTHWIRE_WDIO_PORT) BOTHWIRE_WDIO_NATIVE_PORT=$($env:BOTHWIRE_WDIO_NATIVE_PORT)"

# Reset the app's persisted config/data so e2e instances never read or clobber
# the real app's settings (or a prior run's). Tauri v2 keys these dirs by the
# bundle identifier. We delete just those dirs rather than redirecting %APPDATA%
# wholesale -- the latter would also relocate the tauri build cache and
# msedgedriver, forcing re-downloads and risking breakage.
$appId = "io.github.gchen19.bothwire"
function Reset-AppState {
    foreach ($base in @($env:APPDATA, $env:LOCALAPPDATA)) {
        if ($base) {
            $dir = Join-Path $base $appId
            if (Test-Path $dir) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
        }
    }
}

# -- Parse the com0com pair list ("A=B;A=B;...") ----------------------------
$pairsSpec = if ($env:BOTHWIRE_E2E_COM_PAIRS) {
    $env:BOTHWIRE_E2E_COM_PAIRS
} else {
    "COM91=COM92;COM93=COM94;COM95=COM96;COM97=COM98"
}

if ($NoSerial) { $pairsSpec = "" }
$pairs = @()
foreach ($entry in ($pairsSpec.Split(";") | Where-Object { $_ -and $_.Trim() })) {
    $ab = $entry.Split("=")
    if ($ab.Count -ne 2) {
        throw "Bad BOTHWIRE_E2E_COM_PAIRS entry '$entry' - expected 'A=B'."
    }
    $pairs += , @{ A = $ab[0].Trim(); B = $ab[1].Trim() }
}

$script:drainers = @()

# -- Process ownership (gh #348) ---------------------------------------------
# Cleanup must only touch what this checkout started. Killing by name took down
# every tauri-driver, msedgedriver and bothwire-ui on the box, so any other E2E
# run there (a second runner, a local run, another project's CI) lost its
# driver mid-spec. Windows can't cheaply read another process's environment, so
# a process is ours when it carries something unique to the run:
#   tauri-driver   started by wdio.conf.ts with --port <BOTHWIRE_WDIO_PORT>
#   msedgedriver   started by tauri-driver with --port=<BOTHWIRE_WDIO_NATIVE_PORT>
#                  (tauri-driver 2.x and 3.x both use that form)
#   bothwire-ui.exe  the exact exe under this checkout's CARGO_TARGET_DIR
# The ports change every run, so the last run's are kept in a small state file
# next to the build output; that lets the pre-flight still clean up after an
# aborted run, which is what it exists for.
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Get-Location) "src-tauri\target" }
$appExe = [System.IO.Path]::GetFullPath((Join-Path $targetDir "debug\bothwire-ui.exe"))
$runStateFile = Join-Path $targetDir "e2e-last-run.json"

function Get-OwnedProcessIds {
    param([string]$WdioPort, [string]$NativePort)
    $ids = @()
    $filter = "Name='tauri-driver.exe' OR Name='msedgedriver.exe' OR Name='bothwire-ui.exe'"
    foreach ($p in @(Get-CimInstance Win32_Process -Filter $filter -ErrorAction SilentlyContinue)) {
        $cl = [string]$p.CommandLine
        switch ($p.Name.ToLowerInvariant()) {
            "tauri-driver.exe" {
                if ($WdioPort -and $cl -match "--port[= ]$WdioPort(\s|`"|$)") { $ids += $p.ProcessId }
            }
            "msedgedriver.exe" {
                if ($NativePort -and $cl -match "--port=$NativePort(\s|`"|$)") { $ids += $p.ProcessId }
            }
            "bothwire-ui.exe" {
                if ($p.ExecutablePath -and
                    ([System.IO.Path]::GetFullPath($p.ExecutablePath) -ieq $appExe)) { $ids += $p.ProcessId }
            }
        }
    }
    return $ids
}

function Stop-OwnedProcesses {
    param([string]$WdioPort, [string]$NativePort)
    foreach ($id in (Get-OwnedProcessIds -WdioPort $WdioPort -NativePort $NativePort)) {
        Write-Host "e2e: cleanup: stopping this run's process $id"
        Stop-Process -Id $id -Force -ErrorAction SilentlyContinue
    }
}

function Stop-Strays {
    # Kill the drainers we spawned, then this run's tauri-driver / msedgedriver /
    # app (the POSIX prekill equivalent). Never anything another run started.
    foreach ($d in $script:drainers) {
        try { Stop-Process -Id $d.Id -Force -ErrorAction SilentlyContinue } catch { }
    }
    Stop-OwnedProcesses -WdioPort $env:BOTHWIRE_WDIO_PORT -NativePort $env:BOTHWIRE_WDIO_NATIVE_PORT
}

# Pre-flight cleanup: whatever an aborted earlier run of this checkout left
# behind (its ports come from the state file), then record this run's ports.
if (Test-Path $runStateFile) {
    try {
        $last = Get-Content $runStateFile -Raw | ConvertFrom-Json
        Stop-OwnedProcesses -WdioPort ([string]$last.wdioPort) -NativePort ([string]$last.nativePort)
    } catch {
        Write-Host "e2e: ignoring unreadable $runStateFile ($_)"
    }
}
Stop-Strays
try {
    New-Item -ItemType Directory -Force -Path $targetDir | Out-Null
    @{ wdioPort = $env:BOTHWIRE_WDIO_PORT; nativePort = $env:BOTHWIRE_WDIO_NATIVE_PORT } |
        ConvertTo-Json | Set-Content -Path $runStateFile -Encoding ASCII
} catch {
    # Only costs the next run's stray cleanup; never a reason to fail this one.
    Write-Host "e2e: could not write $runStateFile ($_)"
}
Reset-AppState
Start-Sleep -Seconds 1

# -- Ensure the com0com A-side ports exist ----------------------------------
$present = if ($pairs) { [System.IO.Ports.SerialPort]::GetPortNames() } else { @() }
foreach ($pair in $pairs) {
    if ($present -notcontains $pair.A) {
        $setupc = Get-Command setupc.exe -ErrorAction SilentlyContinue
        if ($setupc) {
            Write-Host "com0com: creating pair $($pair.A) <-> $($pair.B)"
            & $setupc.Source install "PortName=$($pair.A)" "PortName=$($pair.B)" 2>&1 | Write-Host
        } else {
            throw @"
com0com port $($pair.A) not found and setupc.exe is not on PATH.
Create the virtual COM pairs once (Administrator):
  setupc.exe install PortName=$($pair.A) PortName=$($pair.B)
See "End-to-end tests" in docs/dev/Windows.md, or pass -NoSerial to run
only the specs that need no port.
"@
        }
    }
}

try {
    # -- Spawn a drainer per B-side port (~ the pty master drain) -----------
    $drainerScript = Join-Path $PSScriptRoot "..\e2e\virtual-serial-win.ps1"
    foreach ($pair in $pairs) {
        $proc = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList @(
            "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", $drainerScript, "-Port", $pair.B
        )
        $script:drainers += $proc
        Write-Host "drainer started for $($pair.B) (pid $($proc.Id))"
    }

    # Expose the A-side ports to the app + specs, exactly like e2e.sh does for
    # the pty slave paths.
    $aPorts = ($pairs | ForEach-Object { $_.A }) -join ","
    $env:BOTHWIRE_EXTRA_PORTS = $aPorts
    $env:BOTHWIRE_E2E_PORTS = $aPorts
    Write-Host "BOTHWIRE_E2E_PORTS=$aPorts"

    # vite + tauri-driver come up inside wdio.conf.ts onPrepare.
    $runArgs = @("wdio", "run", "e2e/wdio.conf.ts")
    if ($NoSerial) {
        $specs = Get-ChildItem "e2e/specs/*.e2e.ts"
        $serial = @($specs | Where-Object { Select-String -Path $_.FullName -Pattern "BOTHWIRE_E2E_PORTS" -Quiet })
        Write-Host "e2e: no serial ports. Left out: $(($serial | ForEach-Object { $_.BaseName -replace '\.e2e$', '' }) -join ', ')"
        foreach ($spec in $specs) {
            if ($serial.FullName -notcontains $spec.FullName) { $runArgs += @("--spec", "e2e/specs/$($spec.Name)") }
        }
    }
    if ($WdioArgs) { $runArgs += $WdioArgs }
    & npx @runArgs
    if ($LASTEXITCODE -ne 0) {
        throw "wdio exited with code $LASTEXITCODE"
    }
} finally {
    Stop-Strays
    Remove-Item $runStateFile -Force -ErrorAction SilentlyContinue
}
