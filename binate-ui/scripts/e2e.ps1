<#
.SYNOPSIS
  Windows end-to-end test orchestrator - the PowerShell counterpart of
  scripts/e2e.sh.

.DESCRIPTION
  Mirrors the POSIX runner:
    - POSIX creates a POOL of pty pairs (virtual-serial.py) so each serial spec
      gets its own isolated port; Windows uses a pool of com0com null-modem COM
      pairs instead (virtual-serial-win.ps1 drains the B side of each).
    - POSIX exports BINATE_EXTRA_PORTS / BINATE_E2E_PORTS with the slave paths;
      Windows exports the A-side COM port names the same way.
    - The app build (tauri build --debug, frontend embedded) + tauri-driver are
      started/stopped from wdio.conf.ts (which already branches on
      process.platform === "win32" for msedgedriver/BiDi), so this script only
      handles the serial harness + process cleanup.

  Unlike POSIX, the com0com pairs are NOT created per-run: provisioning a
  com0com pair installs a kernel driver and needs Administrator, so it's a
  one-time runner setup step (docs/WindowsRunnerSetup.md section 2.5). This script
  expects the pairs to already exist and only attaches a drainer to each B side.
  If setupc.exe (the com0com CLI) is on PATH and a pair is missing, it will try
  to create it as a convenience for local dev.

.PARAMETER WdioArgs
  Extra args forwarded to `npx wdio run e2e/wdio.conf.ts` (e.g. --spec <glob>).
  With none, all specs in e2e/specs/ run.

.NOTES
  Runs under stock Windows PowerShell 5.1. Pair list is configurable via the
  BINATE_E2E_COM_PAIRS env var ("A=B;A=B;..."); defaults to four pairs so the
  serial specs (which index BINATE_E2E_PORTS 0..2) each get a dedicated port.
#>
[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$WdioArgs
)

$ErrorActionPreference = "Stop"

# cd to binate-ui (scripts/.. ), matching `cd "$(dirname "$0")/.."` in e2e.sh.
Set-Location (Join-Path $PSScriptRoot "..")

# -- Per-run isolation (gh #134) -------------------------------------------
# Dynamic WebDriver port so a local run and a CI job on the same box don't fight
# over one tauri-driver (the old fixed 4444 silently reused whichever driver was
# already up). wdio.conf.ts reads BINATE_WDIO_PORT. Bind port 0 to have the OS
# pick a free port, then release it for tauri-driver to claim.
function Get-FreePort {
    $l = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $l.Start()
    $p = $l.LocalEndpoint.Port
    $l.Stop()
    return $p
}
if (-not $env:BINATE_WDIO_PORT) { $env:BINATE_WDIO_PORT = [string](Get-FreePort) }
if (-not $env:BINATE_WDIO_NATIVE_PORT) { $env:BINATE_WDIO_NATIVE_PORT = [string](Get-FreePort) }
Write-Host "BINATE_WDIO_PORT=$($env:BINATE_WDIO_PORT) BINATE_WDIO_NATIVE_PORT=$($env:BINATE_WDIO_NATIVE_PORT)"

# Reset the app's persisted config/data so e2e instances never read or clobber
# the real app's settings (or a prior run's). Tauri v2 keys these dirs by the
# bundle identifier. We delete just those dirs rather than redirecting %APPDATA%
# wholesale -- the latter would also relocate the tauri build cache and
# msedgedriver, forcing re-downloads and risking breakage.
$appId = "com.georgechen.binate"
function Reset-AppState {
    foreach ($base in @($env:APPDATA, $env:LOCALAPPDATA)) {
        if ($base) {
            $dir = Join-Path $base $appId
            if (Test-Path $dir) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue }
        }
    }
}

# -- Parse the com0com pair list ("A=B;A=B;...") ----------------------------
$pairsSpec = if ($env:BINATE_E2E_COM_PAIRS) {
    $env:BINATE_E2E_COM_PAIRS
} else {
    "COM91=COM92;COM93=COM94;COM95=COM96;COM97=COM98"
}

$pairs = @()
foreach ($entry in ($pairsSpec.Split(";") | Where-Object { $_ -and $_.Trim() })) {
    $ab = $entry.Split("=")
    if ($ab.Count -ne 2) {
        throw "Bad BINATE_E2E_COM_PAIRS entry '$entry' - expected 'A=B'."
    }
    $pairs += , @{ A = $ab[0].Trim(); B = $ab[1].Trim() }
}

$script:drainers = @()

function Stop-Strays {
    # Kill any drainers we spawned, plus leftover tauri-driver / msedgedriver /
    # app processes from an aborted run (the POSIX prekill equivalent). Matches
    # by process name; in CI these are dedicated to the job.
    foreach ($d in $script:drainers) {
        try { Stop-Process -Id $d.Id -Force -ErrorAction SilentlyContinue } catch { }
    }
    Get-Process -Name "tauri-driver", "msedgedriver", "binate-ui" -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
}

# Pre-flight cleanup, then ensure cleanup on any exit path.
Stop-Strays
Reset-AppState
Start-Sleep -Seconds 1

# -- Ensure the com0com A-side ports exist ----------------------------------
$present = [System.IO.Ports.SerialPort]::GetPortNames()
foreach ($pair in $pairs) {
    if ($present -notcontains $pair.A) {
        $setupc = Get-Command setupc.exe -ErrorAction SilentlyContinue
        if ($setupc) {
            Write-Host "com0com: creating pair $($pair.A) <-> $($pair.B)"
            & $setupc.Source install "PortName=$($pair.A)" "PortName=$($pair.B)" 2>&1 | Write-Host
        } else {
            throw @"
com0com port $($pair.A) not found and setupc.exe is not on PATH.
Provision the virtual COM pairs once on this runner (Administrator):
  setupc.exe install PortName=$($pair.A) PortName=$($pair.B)
See docs/WindowsRunnerSetup.md for the full one-time setup.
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
    $env:BINATE_EXTRA_PORTS = $aPorts
    $env:BINATE_E2E_PORTS = $aPorts
    Write-Host "BINATE_E2E_PORTS=$aPorts"

    # vite + tauri-driver come up inside wdio.conf.ts onPrepare.
    $runArgs = @("wdio", "run", "e2e/wdio.conf.ts")
    if ($WdioArgs) { $runArgs += $WdioArgs }
    & npx @runArgs
    if ($LASTEXITCODE -ne 0) {
        throw "wdio exited with code $LASTEXITCODE"
    }
} finally {
    Stop-Strays
}
