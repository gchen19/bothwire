#requires -Version 5.1
<#
.SYNOPSIS
  Idempotently provision a Windows box to run the FULL Bothwire E2E suite as a
  `binate-win-e2e` self-hosted runner. Safe to re-run.

.DESCRIPTION
  The `E2E (Windows)` CI job (.github/workflows/build.yml) drives the real
  bothwire-ui.exe via tauri-driver + msedgedriver and exercises the serial /
  scripting specs over com0com virtual COM pairs (see scripts/e2e.ps1). This
  script installs and verifies everything those specs need, beyond the base
  build toolchain (Rust + Node + VS Build Tools), and prints a readiness report.

  Components checked / installed:
    1. com0com null-modem driver + the COM pairs the harness expects   (Admin)
    2. tauri-driver  (cargo install tauri-driver)
    3. msedgedriver  matching the box's installed Edge major version
    4. Python 3 on PATH  (for the `scripting` spec)
    5. WebView2 runtime  (ships with Win11; reported only)

  Run elevated (com0com installs a kernel driver). The COM pairs and the driver
  persist across reboots, so this is a one-time setup - re-running only fixes
  whatever drifted (e.g. an Edge update that outdated msedgedriver).

.PARAMETER Pairs
  Virtual COM pairs to ensure, in the same "A=B;A=B;..." format as the
  BOTHWIRE_E2E_COM_PAIRS env var read by scripts/e2e.ps1. Default matches that
  script's default so CI and provisioning never disagree.

.PARAMETER CargoHome
  CARGO_HOME on this runner (where tauri-driver lands). Must match build.yml.
  Defaults to the machine-level C:\rust\cargo used by windows-runner.

.PARAMETER ToolsDir
  Directory msedgedriver is installed into. Must match build.yml's PATH entry.
  Defaults to C:\rust\tools\msedgedriver (under the shared machine-level tree).

.PARAMETER InstallPython
  Also winget-install Python 3 if it's missing (off by default - Python installs
  are intrusive; by default we only report).

.EXAMPLE
  # Elevated PowerShell, from the repo:
  .\bothwire-ui\scripts\provision-e2e.ps1

.NOTES
  Authored alongside the Windows E2E harness (PR #39) on macOS - UNVERIFIED on
  Windows. Expect to iterate on first real run. See docs/WindowsRunnerSetup.md.
#>
[CmdletBinding()]
param(
    [string]$Pairs = "COM91=COM92;COM93=COM94;COM95=COM96;COM97=COM98",
    [string]$CargoHome = "C:\rust\cargo",
    [string]$ToolsDir  = "C:\rust\tools\msedgedriver",
    [switch]$InstallPython
)

$ErrorActionPreference = "Stop"
# PS 5.1 defaults to TLS1.0/1.1 for Invoke-WebRequest; SourceForge / Microsoft
# downloads need TLS1.2.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}
$script:results = [System.Collections.Generic.List[object]]::new()

function Add-Result([string]$Component, [string]$Status, [string]$Detail) {
    # Status: OK | FIXED | WARN | FAIL
    $script:results.Add([pscustomobject]@{ Component = $Component; Status = $Status; Detail = $Detail })
}
function Write-Section([string]$Title) { Write-Host "`n=== $Title ===" -ForegroundColor Cyan }

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole(
        [Security.Principal.WindowsBuiltinRole]::Administrator)
}

$isAdmin = Test-Admin
if (-not $isAdmin) {
    Write-Warning "Not running elevated. com0com install/pair creation needs Administrator; those steps will be skipped or may fail."
}

# Parse the pair spec into [{A;B}] objects (mirrors scripts/e2e.ps1).
$pairList = foreach ($entry in ($Pairs -split ';' | Where-Object { $_ -and $_.Trim() })) {
    $ab = $entry.Split('=')
    if ($ab.Count -ne 2 -or -not $ab[0] -or -not $ab[1]) {
        throw "Bad -Pairs entry '$entry' - expected 'A=B'."
    }
    [pscustomobject]@{ A = $ab[0].Trim(); B = $ab[1].Trim() }
}

# -- 1. com0com + COM pairs ------------------------------------------------
Write-Section "1. com0com virtual COM pairs"
$com0comDir = "C:\Program Files (x86)\com0com"
$setupc = Join-Path $com0comDir "setupc.exe"

if ((-not (Test-Path $setupc)) -and $isAdmin) {
    # 1. winget (rarely has com0com, but try it first - cheap).
    Write-Host "com0com not found - trying winget..."
    try { winget install --id com0com.com0com --accept-source-agreements --accept-package-agreements --silent 2>&1 | Write-Host } catch {}

    # 2. Chocolatey, if present.
    if (-not (Test-Path $setupc)) {
        $choco = Get-Command choco -ErrorAction SilentlyContinue
        if ($choco) {
            Write-Host "Trying chocolatey (choco install com0com)..."
            try { & $choco.Source install com0com -y 2>&1 | Write-Host } catch {}
        }
    }

    # 3. Download the SIGNED build from SourceForge and run its silent installer.
    #    The signed (cross-signed) driver is what loads on Win11 without
    #    test-signing. NOTE: the signed zip does NOT contain a plain "setup.exe" —
    #    it ships Setup_com0com_v3.0.0.0_W7_x64_signed.exe (an NSIS installer, so
    #    /S installs headless). Also use curl -fL, not Invoke-WebRequest: the SF
    #    download redirects to a mirror, and IWR -UseBasicParsing saves the HTML
    #    interstitial instead of the binary ("End of Central Directory" on unzip).
    if (-not (Test-Path $setupc)) {
        Write-Host "Downloading signed com0com from SourceForge..."
        try {
            $tmp = Join-Path $env:TEMP "com0com-signed"
            New-Item -ItemType Directory -Force $tmp | Out-Null
            $zip = Join-Path $tmp "com0com-signed.zip"
            $urls = @(
                "https://downloads.sourceforge.net/project/com0com/com0com/3.0.0.0/com0com-3.0.0.0-i386-and-x64-signed.zip",
                "https://master.dl.sourceforge.net/project/com0com/com0com/3.0.0.0/com0com-3.0.0.0-i386-and-x64-signed.zip?viasf=1"
            )
            $got = $false
            foreach ($u in $urls) {
                & curl.exe -fLsS -o $zip $u
                # A real zip starts with the PK magic (0x50 0x4B); a saved HTML page won't.
                if (($LASTEXITCODE -eq 0) -and (Test-Path $zip) -and ((Get-Item $zip).Length -gt 100000)) {
                    $magic = [IO.File]::ReadAllBytes($zip)[0..1]
                    if ($magic[0] -eq 0x50 -and $magic[1] -eq 0x4B) { $got = $true; break }
                }
            }
            if (-not $got) { throw "could not download a valid signed com0com zip" }
            Expand-Archive -Force $zip -DestinationPath $tmp
            $setupExe = Get-ChildItem $tmp -Recurse -Filter "Setup_com0com_*_x64_signed.exe" | Select-Object -First 1
            if (-not $setupExe) { throw "x64 signed installer not found inside the com0com zip ($tmp) - run the installer manually" }
            Write-Host "Running $($setupExe.FullName) /S (silent)..."
            Start-Process -FilePath $setupExe.FullName -ArgumentList "/S" -Wait
            Start-Sleep -Seconds 4
        } catch {
            Write-Warning "Automatic com0com install failed: $($_.Exception.Message)"
        }
    }
}

if (-not (Test-Path $setupc)) {
    Add-Result "com0com" "FAIL" @"
setupc.exe not found at $setupc. Auto-install didn't work on this box. Manual fix (elevated):
  1. Download the SIGNED build:
     https://sourceforge.net/projects/com0com/files/com0com/3.0.0.0/com0com-3.0.0.0-i386-and-x64-signed.zip/download
  2. Extract it and run setup.exe (click through, accept the driver install).
  3. Re-run this script.
If setup reports the driver won't load on Win11, turn OFF Core Isolation > Memory Integrity (Settings > Privacy & security > Windows Security > Device security), reboot, and retry - HVCI blocks the older com0com driver.
"@
} else {
    # Put setupc on PATH (machine) so scripts/e2e.ps1 can self-provision a
    # missing pair as a fallback. Idempotent.
    $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    if ($isAdmin -and ($machinePath -notlike "*$com0comDir*")) {
        [Environment]::SetEnvironmentVariable('Path', "$machinePath;$com0comDir", 'Machine')
        Write-Host "Added $com0comDir to machine PATH."
    }

    $existing = [System.IO.Ports.SerialPort]::GetPortNames()
    # setupc.exe resolves com0com.inf relative to the CURRENT directory, so it
    # must run from the com0com install dir or it fails with
    # "SetupOpenInfFile() ... Error: 2 - The system cannot find the file specified".
    Push-Location $com0comDir
    foreach ($p in $pairList) {
        $haveA = $existing -contains $p.A
        $haveB = $existing -contains $p.B
        if ($haveA -and $haveB) {
            Add-Result "com0com $($p.A)/$($p.B)" "OK" "pair already present"
        } elseif ($haveA -xor $haveB) {
            Add-Result "com0com $($p.A)/$($p.B)" "WARN" "only one side present (A=$haveA B=$haveB) - inspect 'setupc.exe list' and fix manually to avoid duplicate ports."
        } elseif (-not $isAdmin) {
            Add-Result "com0com $($p.A)/$($p.B)" "FAIL" "missing; needs Administrator to create. Re-run elevated."
        } else {
            Write-Host "Creating pair $($p.A) <-> $($p.B)..."
            & $setupc install "PortName=$($p.A)" "PortName=$($p.B)" 2>&1 | Write-Host
            Start-Sleep -Seconds 1
            $now = [System.IO.Ports.SerialPort]::GetPortNames()
            if (($now -contains $p.A) -and ($now -contains $p.B)) {
                Add-Result "com0com $($p.A)/$($p.B)" "FIXED" "pair created"
            } else {
                Add-Result "com0com $($p.A)/$($p.B)" "FAIL" "install ran but ports did not appear - check 'setupc.exe list'."
            }
        }
    }
    Pop-Location
}

# -- 2. tauri-driver -------------------------------------------------------
Write-Section "2. tauri-driver"
$cargoBin = Join-Path $CargoHome "bin"
$tauriDriver = Join-Path $cargoBin "tauri-driver.exe"
$cargoExe = Join-Path $cargoBin "cargo.exe"
if (Test-Path $tauriDriver) {
    Add-Result "tauri-driver" "OK" "present at $tauriDriver"
} elseif (Test-Path $cargoExe) {
    Write-Host "tauri-driver not found - running 'cargo install tauri-driver' (this compiles a few crates)..."
    try {
        & $cargoExe install tauri-driver
        if (Test-Path $tauriDriver) { Add-Result "tauri-driver" "FIXED" "installed via cargo" }
        else { Add-Result "tauri-driver" "FAIL" "cargo install ran but binary missing" }
    } catch {
        Add-Result "tauri-driver" "FAIL" "cargo install failed: $($_.Exception.Message)"
    }
} else {
    Add-Result "tauri-driver" "FAIL" "cargo.exe not found at $cargoExe - install the Rust MSVC toolchain first (see WindowsRunnerSetup.md section 1b), then re-run."
}

# -- 3. msedgedriver matching the WebView2 RUNTIME -------------------------
# tauri-driver drives the app's embedded WebView2, NOT the Edge *browser*, so
# msedgedriver must match the WebView2 Evergreen runtime version. Keying off the
# Edge browser (as an earlier version of this script did) is wrong on boxes where
# the browser and the runtime have drifted apart (e.g. an old msedge.exe reporting
# 100.x while the runtime is 150.x) — you'd fetch a mismatched or nonexistent driver.
Write-Section "3. msedgedriver (must match the WebView2 runtime version)"
function Get-WebView2Version {
    # Evergreen WebView2 runtime client GUID.
    $guid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($root in @('HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients',
                        'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients')) {
        try { $v = (Get-ItemProperty "$root\$guid" -ErrorAction Stop).pv; if ($v) { return $v } } catch {}
    }
    return $null
}
function Get-EdgeVersion {
    $exe = "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
    if (Test-Path $exe) { return (Get-Item $exe).VersionInfo.ProductVersion }
    try { return (Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Edge\BLBeacon" -ErrorAction Stop).version } catch { return $null }
}
# Prefer the WebView2 runtime; fall back to the Edge browser only if it's absent.
$targetVer = Get-WebView2Version
$targetSrc = "WebView2 runtime"
if (-not $targetVer) { $targetVer = Get-EdgeVersion; $targetSrc = "Edge browser (WebView2 runtime not found)" }
$driverExe = Join-Path $ToolsDir "msedgedriver.exe"
$driverVer = $null
if (Test-Path $driverExe) {
    try { $driverVer = (& $driverExe --version) -replace '^.*?(\d+\.\d+\.\d+\.\d+).*$', '$1' } catch {}
}

if (-not $targetVer) {
    Add-Result "msedgedriver" "WARN" "Could not determine WebView2/Edge version; cannot verify match. Driver present: $([bool](Test-Path $driverExe))."
} elseif ($driverVer -eq $targetVer) {
    Add-Result "msedgedriver" "OK" "driver $driverVer matches $targetSrc $targetVer"
} else {
    Write-Host "msedgedriver missing or mismatched (driver=$driverVer target=$targetVer from $targetSrc) - downloading exact match..."
    try {
        New-Item -ItemType Directory -Force $ToolsDir | Out-Null
        $zip = Join-Path $env:TEMP "edgedriver_win64.zip"
        $urls = @(
            "https://msedgedriver.microsoft.com/$targetVer/edgedriver_win64.zip",
            "https://msedgedriver.azureedge.net/$targetVer/edgedriver_win64.zip"
        )
        $ok = $false
        foreach ($u in $urls) {
            try { Invoke-WebRequest -Uri $u -OutFile $zip -UseBasicParsing; $ok = $true; break } catch {}
        }
        if (-not $ok) { throw "no download URL worked for version $targetVer" }
        Expand-Archive -Force $zip -DestinationPath $ToolsDir
        $newVer = (& $driverExe --version) -replace '^.*?(\d+\.\d+\.\d+\.\d+).*$', '$1'
        if ($newVer -eq $targetVer) {
            Add-Result "msedgedriver" "FIXED" "installed $newVer to match $targetSrc $targetVer"
        } else {
            Add-Result "msedgedriver" "WARN" "downloaded $newVer but it differs from $targetSrc $targetVer"
        }
    } catch {
        Add-Result "msedgedriver" "FAIL" "could not auto-install matching driver: $($_.Exception.Message). Download manually for version $targetVer into $ToolsDir."
    }
}

# -- 4. Python 3 (scripting spec) ------------------------------------------
Write-Section "4. Python 3 (for the scripting spec)"
$py = Get-Command python -ErrorAction SilentlyContinue
$pyVer = if ($py) { try { (& $py.Source --version 2>&1) } catch { $null } }
if ($pyVer -match 'Python 3') {
    Add-Result "python" "OK" "$pyVer at $($py.Source)"
} elseif ($InstallPython) {
    Write-Host "Python 3 not found - installing via winget..."
    try {
        winget install --id Python.Python.3.12 --accept-source-agreements --accept-package-agreements --silent
        Add-Result "python" "FIXED" "installed Python 3.12 (open a new shell so PATH picks it up)"
    } catch {
        Add-Result "python" "FAIL" "winget install failed: $($_.Exception.Message)"
    }
} else {
    Add-Result "python" "WARN" "Python 3 not on PATH. The scripting spec is tolerant so it won't hard-fail, but re-run with -InstallPython (or 'winget install Python.Python.3.12') for it to do anything. NOTE: meaningful Windows scripting also needs issue #46 (Python client is AF_UNIX-only)."
}

# -- 5. WebView2 runtime (report only) -------------------------------------
Write-Section "5. WebView2 runtime"
$wv2 = Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue
if ($wv2 -and $wv2.pv) {
    Add-Result "webview2" "OK" "Evergreen runtime $($wv2.pv)"
} else {
    Add-Result "webview2" "WARN" "WebView2 runtime not detected via registry (Win11 normally ships it). If the app fails to launch, 'winget install Microsoft.EdgeWebView2Runtime'."
}

# -- Summary ---------------------------------------------------------------
Write-Section "Readiness summary"
$script:results | Format-Table -AutoSize Component, Status, Detail | Out-String | Write-Host
$fails = @($script:results | Where-Object { $_.Status -eq 'FAIL' })
$warns = @($script:results | Where-Object { $_.Status -eq 'WARN' })
if ($fails.Count -gt 0) {
    Write-Host "RESULT: NOT READY - $($fails.Count) blocking item(s)." -ForegroundColor Red
    Write-Host "Fix the FAIL rows above and re-run. Build toolchain (Rust/Node/VS) is assumed already installed (see WindowsRunnerSetup.md section 1)." -ForegroundColor Red
    exit 1
} elseif ($warns.Count -gt 0) {
    Write-Host "RESULT: READY (with $($warns.Count) warning[s]) - serial E2E should run; review WARN rows." -ForegroundColor Yellow
    Write-Host "Next: ensure this box's runner has the 'binate-win-e2e' label, then trigger CI." -ForegroundColor Yellow
    exit 0
} else {
    Write-Host "RESULT: READY - all E2E prerequisites present." -ForegroundColor Green
    Write-Host "Next: ensure this box's runner has the 'binate-win-e2e' label, then trigger CI." -ForegroundColor Green
    exit 0
}
