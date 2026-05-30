# Switch the binate-win self-hosted GitHub Actions runner from "Windows
# service" to "interactive user session" so it can launch GUI apps.
#
# Why: the E2E (Windows) CI job drives the real Tauri .exe through
# tauri-driver + msedgedriver + WebView2. WebView2 needs a desktop context
# to initialize — services in Windows session 0 don't have one, and
# msedgedriver returns "session not created: DevToolsActivePort file
# doesn't exist". The standard fix on Windows is to run the runner as a
# regular console process in a logged-in user session.
#
# What this does:
#   1. Stops + uninstalls the runner service (keeps the runner registered
#      against the repo; only the service wrapper goes away).
#   2. Configures Windows AutoLogon via Sysinternals Autologon64.exe so the
#      box signs in this user automatically on boot. AutoLogon encrypts the
#      password in registry (more private than the plaintext registry knobs).
#   3. Adds a Startup-folder shortcut to C:\actions-runner\run.cmd so the
#      runner launches in this user's interactive desktop session at login.
#
# RUN THIS IN ELEVATED (Administrator) PowerShell.
# Prompts once for your Windows password (used by AutoLogon).
#
# After running: reboot OR sign out + sign in (AutoLogon takes over) OR open
# a regular non-elevated PowerShell and run `C:\actions-runner\run.cmd`
# yourself to start the runner immediately in the current session.
#
# Follow-up: run scripts/harden-runner.ps1 to disable hibernate / USB
# selective suspend / NIC power management and install the restart-loop
# wrapper around run.cmd.

$ErrorActionPreference = 'Stop'

Write-Host ''
Write-Host '== 1. Stopping + uninstalling the runner service ==' -ForegroundColor Cyan
Set-Location 'C:\actions-runner'
# The Windows actions-runner package only ships config.cmd / run.cmd — no
# svc.cmd (that exists on Linux/macOS via svc.sh). Manage the service via
# the underlying Windows SCM instead, which keeps the runner registration
# intact (only the service wrapper is removed).
$svc = Get-Service 'actions.runner.*' -ErrorAction SilentlyContinue
if ($svc) {
    if ($svc.Status -eq 'Running') {
        Stop-Service $svc -Force
        Write-Host "  stopped $($svc.Name)"
    }
    & sc.exe delete $svc.Name | Out-Null
    Write-Host "  deleted service $($svc.Name)"
} else {
    Write-Host '  no runner service installed; skipping.'
}

Write-Host ''
Write-Host '== 2. Configuring Windows AutoLogon ==' -ForegroundColor Cyan
# Stash Autologon64.exe in a per-user tools dir so re-runs don't re-download.
$tools = Join-Path $env:USERPROFILE 'tools'
New-Item -ItemType Directory -Force -Path $tools | Out-Null
$autologon = Join-Path $tools 'Autologon64.exe'
if (-not (Test-Path $autologon)) {
    Write-Host '  downloading Sysinternals AutoLogon...'
    $zip = Join-Path $tools 'AutoLogon.zip'
    & curl.exe -fLsS -o $zip 'https://download.sysinternals.com/files/AutoLogon.zip'
    Expand-Archive -Force $zip -DestinationPath $tools
}
$cred = Get-Credential -UserName "$env:COMPUTERNAME\$env:USERNAME" `
            -Message "Windows password for $env:USERNAME (AutoLogon credential)"
$pass = $cred.GetNetworkCredential().Password
& $autologon /accepteula $env:USERNAME $env:COMPUTERNAME $pass | Out-Null

Write-Host ''
Write-Host '== 3. Adding Startup shortcut for run.cmd ==' -ForegroundColor Cyan
$startupDir = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup"
$lnkPath = Join-Path $startupDir 'GitHub Actions Runner.lnk'
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($lnkPath)
$sc.TargetPath = 'C:\actions-runner\run.cmd'
$sc.WorkingDirectory = 'C:\actions-runner'
$sc.Save()
Write-Host "  created $lnkPath"

Write-Host ''
Write-Host 'Done.' -ForegroundColor Green
Write-Host 'To start the runner now (without rebooting): open a regular'
Write-Host '  (non-elevated) PowerShell and run:  C:\actions-runner\run.cmd'
Write-Host 'On next boot, AutoLogon signs in automatically and the runner'
Write-Host '  starts in the desktop session.'
Write-Host ''
Write-Host 'Next: run scripts/harden-runner.ps1 (also elevated) to disable'
Write-Host '  hibernate / USB suspend / NIC power-mgmt and add a restart-loop'
Write-Host '  wrapper around run.cmd.'
