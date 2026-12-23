# Test windows-sign.ps1 with a stub signer (gh #367). Signing is off until there
# is a certificate, so without this its first run would be a signed release.
$ErrorActionPreference = 'Stop'
$sign = Join-Path $PSScriptRoot 'windows-sign.ps1'
$work = Join-Path ([IO.Path]::GetTempPath()) "bothwire sign test $PID"
$log = Join-Path $work 'calls.txt'
$failed = 0
function Check($name, $ok) {
    if ($ok) { Write-Host "  ok   $name" } else { Write-Host "  FAIL $name"; $script:failed++ }
}
function Sign($command, $file) {
    $env:WINDOWS_SIGN_COMMAND = $command
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File $sign $file 2>&1
    $script:LastSign = $LASTEXITCODE
    if ($LASTEXITCODE -ne 0) { Write-Host "       (signer output: $($out | Select-Object -First 1))" }
}

$saved = $env:WINDOWS_SIGN_COMMAND
try {
    # Spaces and parentheses, as in C:\Program Files (x86).
    $dir = Join-Path $work 'Signer Kits (x86)'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $stub = Join-Path $dir 'stub signer.cmd'
    # One line per argument; exits 7 when asked to.
    [IO.File]::WriteAllText($stub, "@echo off`r`n:next`r`nif `"%~1`"==`"`" exit /b 0`r`nif `"%~1`"==`"fail`" exit /b 7`r`n>>`"$log`" echo [%~1]`r`nshift`r`ngoto next`r`n")
    $target = Join-Path $work 'my app.exe'
    Set-Content $target 'x'

    $eap = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    Sign "`"$stub`" sign /n `"My Company`" /fd sha256 %1" $target
    Check 'a quoted signer path with spaces runs' ($LastSign -eq 0)
    $calls = if (Test-Path $log) { (Get-Content $log) -join '' } else { '' }
    Check 'quoted arguments arrive whole, with the file last' ($calls -eq "[sign][/n][My Company][/fd][sha256][$target]")

    Remove-Item $log -ErrorAction SilentlyContinue
    Sign "`"$stub`" `"%1`"" $target
    Check 'an already quoted %1 is not quoted twice' (((Get-Content $log) -join '') -eq "[$target]")

    Sign "`"$stub`" fail %1" $target
    Check 'a failing signer fails the script' ($LastSign -ne 0)
    Sign "`"$stub`" sign" $target
    Check 'a command without %1 is refused' ($LastSign -ne 0)
    $ErrorActionPreference = $eap

    $overlay = Join-Path $work 'overlay.json'
    & $sign -Overlay $overlay
    $command = (Get-Content -Raw $overlay | ConvertFrom-Json).bundle.windows.signCommand
    Check 'the Tauri overlay uses the form that is not split on spaces' (
        $command.cmd -eq 'powershell' -and $command.args[-2] -eq $sign -and $command.args[-1] -eq '%1')
    Check 'the overlay has no BOM' ([IO.File]::ReadAllBytes($overlay)[0] -eq [byte][char]'{')
} finally {
    $env:WINDOWS_SIGN_COMMAND = $saved
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
if ($failed) { throw "$failed check(s) failed" }
Write-Host 'windows-sign.ps1: all checks passed'
