<#
.SYNOPSIS
    Install the msedgedriver that matches this box's WebView2 runtime (gh #216).

.DESCRIPTION
    The WebView2 Evergreen runtime auto-updates on Microsoft's schedule.
    msedgedriver does not — it is a file someone once copied onto the box. So
    they drift, and msedgedriver refuses to drive a runtime of a different major
    version, reporting it as the same opaque

        session not created: DevToolsActivePort file doesn't exist

    that every other E2E environment fault produces (gh #199). `e2e.ps1`'s
    preflight catches this in ~24 s and names it (gh #207) — this script is the
    one command that message points at.

    Deliberately NOT wired into the CI job. Auto-fetching inside a run would hide
    the drift and add a network dependency to every E2E execution; the preflight
    stays fail-fast and a human runs this once per major bump. See gh #216.

.PARAMETER TargetDir
    Where the driver CI uses lives. Defaults to C:\rust\tools\msedgedriver, which
    build.yml prepends to PATH for the E2E job.

.PARAMETER Version
    Install this exact driver build instead of the one matching the runtime.
    For pinning or for rolling back.

.PARAMETER PruneDuplicates
    Rename every OTHER msedgedriver.exe reachable on PATH to *.duplicate.bak, so
    exactly one driver is reachable. Off by default: it moves files outside
    TargetDir. Without it, duplicates are reported and left alone.

.PARAMETER DryRun
    Report what would happen and change nothing.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File bothwire-ui\scripts\sync-msedgedriver.ps1

.EXAMPLE
    # See what's out of step without touching the box:
    ...\sync-msedgedriver.ps1 -DryRun -PruneDuplicates
#>
[CmdletBinding()]
param(
    [string] $TargetDir = 'C:\rust\tools\msedgedriver',
    [string] $Version,
    [switch] $PruneDuplicates,
    [switch] $DryRun
)

$ErrorActionPreference = 'Stop'
# PowerShell 5.1 still negotiates TLS 1.0 by default on some boxes; msedgedriver.microsoft.com refuses it.
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Section($t) { Write-Host "`n=== $t ===" -ForegroundColor Cyan }
function Note($t)    { Write-Host "  $t" }
function Warn($t)    { Write-Host "  $t" -ForegroundColor Yellow }
function Good($t)    { Write-Host "  $t" -ForegroundColor Green }

# ── The two versions that have to agree ──────────────────────────────────────

# WebView2 Evergreen records its version under the EdgeUpdate client GUID; the
# install may be machine-wide (64- or 32-bit view) or per-user. Kept identical to
# e2e.ps1's preflight on purpose — if these two ever disagree about where the
# runtime version lives, the preflight and its remediation disagree too.
function Get-WebView2Version {
    $guid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($root in @('HKLM:\SOFTWARE\WOW6432Node', 'HKLM:\SOFTWARE', 'HKCU:\SOFTWARE')) {
        $key = Join-Path $root "Microsoft\EdgeUpdate\Clients\$guid"
        $pv = (Get-ItemProperty -Path $key -Name pv -ErrorAction SilentlyContinue).pv
        if ($pv) { return $pv }
    }
    return $null
}

function Get-DriverVersion([string] $exe) {
    if (-not (Test-Path $exe)) { return $null }
    try {
        $out = & $exe --version 2>&1 | Out-String
        if ($out -match '(\d+)\.(\d+)\.(\d+)\.(\d+)') { return $Matches[0] }
    } catch { }
    return $null
}

# Does a driver build exist for this exact version?
function Test-DriverBuild([string] $v) {
    try {
        $u = "https://msedgedriver.microsoft.com/$v/edgedriver_win64.zip"
        (Invoke-WebRequest -Uri $u -Method Head -UseBasicParsing -TimeoutSec 30).StatusCode -eq 200
    } catch { $false }
}

# LATEST_RELEASE_<major>_WINDOWS is served as **UTF-16** with a BOM. Reading it
# as text gives you NUL-separated digits that look like a version and match
# nothing; decode the bytes.
function Get-LatestDriverForMajor([string] $major) {
    $u = "https://msedgedriver.microsoft.com/LATEST_RELEASE_${major}_WINDOWS"
    $resp = Invoke-WebRequest -Uri $u -UseBasicParsing -TimeoutSec 30
    $text = [System.Text.Encoding]::Unicode.GetString($resp.Content)
    $text = $text.Trim([char]0xFEFF, [char]0xFFFE)
    $text = $text.Trim()
    if ($text -match '(\d+)\.(\d+)\.(\d+)\.(\d+)') { return $Matches[0] }
    throw "Could not parse a version from $u (got '$text')"
}

Section 'Installed versions'

$target = Join-Path $TargetDir 'msedgedriver.exe'
$runtime = Get-WebView2Version
$current = Get-DriverVersion $target

Note "WebView2 runtime : $(if ($runtime) { $runtime } else { '(not found)' })"
Note "driver ($TargetDir) : $(if ($current) { $current } else { '(not installed)' })"

if (-not $runtime -and -not $Version) {
    throw @'
No WebView2 runtime version found in the registry, and no -Version given.
Either the Evergreen runtime is not installed, or it is registered somewhere
this script does not look (see Get-WebView2Version). Install the runtime, or
pass -Version <x.y.z.w> to install a specific driver.
'@
}

# ── Which driver do we want? ─────────────────────────────────────────────────

Section 'Resolving the driver to install'

if ($Version) {
    $wanted = $Version
    Note "using -Version $wanted"
} else {
    # Prefer an exact build match: the preflight warns (but proceeds) when the
    # majors agree and the builds don't, and an exact match makes that quiet.
    # Microsoft does not publish a driver for every runtime build, so fall back
    # to the newest driver in the runtime's major series, which is what actually
    # has to match.
    if (Test-DriverBuild $runtime) {
        $wanted = $runtime
        Note "exact build $wanted is published"
    } else {
        $major = $runtime.Split('.')[0]
        $wanted = Get-LatestDriverForMajor $major
        Note "no driver for build $runtime; newest in the $major series is $wanted"
    }
}

if ($current -eq $wanted) {
    Good "Already at $wanted - nothing to do."
} elseif ($DryRun) {
    Warn "DRY RUN: would install $wanted over $(if ($current) { $current } else { 'nothing' })"
} else {

    # ── Install ──────────────────────────────────────────────────────────────

    Section "Installing msedgedriver $wanted"

    # A running driver holds the file open; CI leaves them behind on a hard fail.
    $running = Get-Process -Name msedgedriver -ErrorAction SilentlyContinue
    if ($running) {
        Note "stopping $($running.Count) running msedgedriver process(es)"
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("msedgedriver-" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null
    try {
        $zip = Join-Path $tmp 'edgedriver_win64.zip'
        $url = "https://msedgedriver.microsoft.com/$wanted/edgedriver_win64.zip"
        Note "downloading $url"
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing -TimeoutSec 300

        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        $fresh = Join-Path $tmp 'msedgedriver.exe'
        if (-not (Test-Path $fresh)) { throw "The archive did not contain msedgedriver.exe" }

        # Trust the binary, not the URL: a redirect to the wrong build would
        # otherwise install silently and fail 15 minutes later inside a spec.
        $freshVersion = Get-DriverVersion $fresh
        if ($freshVersion -ne $wanted) {
            throw "Downloaded driver reports $freshVersion but $wanted was requested."
        }
        Note "downloaded driver verifies as $freshVersion"

        New-Item -ItemType Directory -Path $TargetDir -Force | Out-Null
        if ($current) {
            $backup = Join-Path $TargetDir "msedgedriver.$($current.Split('.')[0]).bak"
            Note "keeping the old $current alongside as $(Split-Path -Leaf $backup)"
            Move-Item -Path $target -Destination $backup -Force
        }
        Copy-Item -Path $fresh -Destination $target -Force
        Good "installed: $target -> $(Get-DriverVersion $target)"
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

# ── Exactly one driver reachable ─────────────────────────────────────────────
#
# tauri-driver resolves msedgedriver from PATH (we pass no --native-driver), so
# a second copy earlier on PATH is the one that actually runs. The box carried
# two at different builds for a while, which meant reproducing a CI driver
# problem by hand silently exercised a different binary than CI did (gh #216).

Section 'Duplicates on PATH'

$onPath = @(Get-Command msedgedriver.exe -All -ErrorAction SilentlyContinue |
            ForEach-Object { $_.Source } |
            Where-Object { $_ -and ((Resolve-Path $_).Path -ne (Resolve-Path $target -ErrorAction SilentlyContinue).Path) })

if (-not $onPath) {
    Good "no other msedgedriver.exe on PATH"
} else {
    foreach ($dup in $onPath) {
        $dv = Get-DriverVersion $dup
        if ($PruneDuplicates -and -not $DryRun) {
            $bak = "$dup.duplicate.bak"
            Move-Item -Path $dup -Destination $bak -Force
            Good "pruned $dup ($dv) -> $bak"
        } elseif ($PruneDuplicates) {
            Warn "DRY RUN: would prune $dup ($dv)"
        } else {
            Warn "another driver is on PATH: $dup ($dv)"
            Warn "  re-run with -PruneDuplicates to move it aside"
        }
    }
}

Section 'Result'

$resolved = (Get-Command msedgedriver.exe -ErrorAction SilentlyContinue).Source
Note "WebView2 runtime : $runtime"
Note "driver installed : $target -> $(Get-DriverVersion $target)"
Note "PATH resolves    : $(if ($resolved) { $resolved } else { '(nothing)' })"

if (-not $resolved) {
    # CI is fine either way — build.yml adds $TargetDir to GITHUB_PATH for the
    # E2E job and invokes the driver by absolute path. But a human reproducing
    # a CI driver problem by hand now gets "not found", so say so rather than
    # leaving them to discover it mid-debug.
    Warn "No msedgedriver on this shell's PATH (pruning removed the copy that was)."
    Warn "  CI is unaffected: build.yml puts $TargetDir on PATH for the E2E job."
    Warn "  For interactive use, add this directory to your own PATH:"
    Warn "    $TargetDir"
} elseif ((Resolve-Path $resolved).Path -ne (Resolve-Path $target).Path) {
    Warn "PATH resolves to a DIFFERENT driver than the one just installed."
    Warn "  Re-run with -PruneDuplicates, or reorder PATH so $TargetDir wins."
}

Write-Host ""
Write-Host "Re-run e2e.ps1 (or push) to confirm the preflight is satisfied." -ForegroundColor Green
