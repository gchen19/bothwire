# Hardens this Windows box for unattended use as a self-hosted GitHub Actions
# runner. Idempotent — safe to re-run.
#
# Why each item:
#   1. Disable hibernate: rules out hibernate as a cause of CI "lost
#      communication" drops. AC sleep is already "never," but hibernate has
#      separate triggers (low-battery, lid close, group policy).
#   2. Disable USB selective suspend: Windows can power-cycle USB devices
#      automatically; on a serial-terminal project (binate) that's worse than
#      idle CPU savings. Apply on both AC + DC for completeness.
#   3. Disable network-adapter "allow computer to turn off this device to
#      save power" on every active adapter. Common cause of intermittent
#      comms drops on long-running CI runners.
#   4. Replace the Startup shortcut with a restart-loop wrapper so the runner
#      auto-relaunches if run.cmd ever exits unexpectedly — restores the
#      service's failure-recovery behaviour we gave up when we switched the
#      runner from service mode to interactive (see set-runner-interactive.ps1).
#
# RUN THIS IN ELEVATED (Administrator) PowerShell.
# Prereq: scripts/set-runner-interactive.ps1 has already been run (this script
# overwrites the Startup shortcut that script created).

$ErrorActionPreference = 'Stop'

Write-Host ''
Write-Host '== 1. Disabling hibernate ==' -ForegroundColor Cyan
& powercfg /hibernate off
Write-Host '  hibernate disabled (hiberfil.sys removed)'

Write-Host ''
Write-Host '== 2. Disabling USB selective suspend (AC + DC) ==' -ForegroundColor Cyan
& powercfg /setacvalueindex SCHEME_CURRENT SUB_USB USBSELECTIVESUSPEND 0
& powercfg /setdcvalueindex SCHEME_CURRENT SUB_USB USBSELECTIVESUSPEND 0
& powercfg /setactive SCHEME_CURRENT
Write-Host '  USB selective suspend disabled on the active scheme'

Write-Host ''
Write-Host '== 3. Disabling power management on active network adapters ==' -ForegroundColor Cyan
Get-NetAdapterPowerManagement -ErrorAction SilentlyContinue |
    Where-Object { $_.AllowComputerToTurnOffDevice -eq 'Enabled' } |
    ForEach-Object {
        try {
            Set-NetAdapterPowerManagement -Name $_.Name -AllowComputerToTurnOffDevice Disabled -ErrorAction Stop
            Write-Host "  disabled on: $($_.Name)"
        } catch {
            Write-Host "  (skipped) $($_.Name): $($_.Exception.Message)"
        }
    }

Write-Host ''
Write-Host '== 4. Installing restart-loop wrapper for run.cmd ==' -ForegroundColor Cyan
$loopCmd = 'C:\actions-runner\run-loop.cmd'
@'
@echo off
REM Auto-restart wrapper for the GitHub Actions runner. Installed by
REM scripts/harden-runner.ps1. If run.cmd ever exits (crash, network blip,
REM GitHub revoking the session), this loop relaunches it after a short
REM delay.
:loop
cd /d C:\actions-runner
call run.cmd
echo.
echo [run-loop] run.cmd exited with errorlevel %ERRORLEVEL%; restarting in 5s...
timeout /t 5 >nul
goto loop
'@ | Set-Content -Path $loopCmd -Encoding Ascii
Write-Host "  wrote $loopCmd"

$startupDir = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup"
$lnkPath = Join-Path $startupDir 'GitHub Actions Runner.lnk'
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($lnkPath)
$sc.TargetPath = $loopCmd
$sc.WorkingDirectory = 'C:\actions-runner'
$sc.Save()
Write-Host "  updated Startup shortcut -> $loopCmd"

Write-Host ''
Write-Host 'Done.' -ForegroundColor Green
Write-Host 'The currently-running run.cmd is unaffected. The loop wrapper takes'
Write-Host '  effect on the next login (or whenever you next launch via the'
Write-Host '  Startup shortcut). To activate now without restarting your'
Write-Host '  session: Ctrl+C the running run.cmd, then launch run-loop.cmd.'
