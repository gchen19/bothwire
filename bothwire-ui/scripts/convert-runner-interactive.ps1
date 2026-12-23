# convert-runner-interactive.ps1  -  RUN ELEVATED
#   Right-click Windows PowerShell -> "Run as administrator", then:
#   powershell -ExecutionPolicy Bypass -File <path>\convert-runner-interactive.ps1
#
# Converts the Bothwire GitHub Actions runner (windows-runner) from a
# Windows *service* (session 0 - cannot host WebView2, so E2E fails) to an
# *interactive* runner that runs in the logged-in desktop session, so both the
# build and the E2E (WebView2 + tauri-driver) jobs can run on this one box.
#
# It mirrors the existing, working "other-project E2E Runner (interactive)" task on
# this machine: an interactive scheduled task triggered at logon that launches
# run.cmd. LogonType=Interactive stores NO password - it attaches to whatever
# desktop session user is already logged into.
#
# Reboot caveat: because the trigger is at-logon, someone must log in as user
# before the runner comes back. On windows-runner that is handled by AutoLogon
# (Sysinternals Autologon64.exe), configured separately - see
# docs/WindowsRunnerSetup.md section 4. Without it the runner can sit offline
# indefinitely and nobody notices; that is exactly how gh #199 started (five
# days offline, then someone "fixed" it by starting the service).
#
# Then run remove-runner-service.ps1 to delete the service outright. This script
# only Stops + Disables it, which is not enough: starting it remains a reachable
# and always-wrong recovery.

$ErrorActionPreference = 'Stop'

$RunnerDir   = 'C:\actions-runner-Binate'
$ServiceName = 'actions.runner.gchen19-Binate.windows-runner'
$TaskName    = 'Binate E2E Runner (interactive)'
$RunUser     = 'user'

function Section($t){ Write-Host "`n=== $t ===" -ForegroundColor Cyan }

# --- elevation guard ---
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
          ).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) { Write-Host "NOT ELEVATED. Re-open PowerShell as Administrator and re-run." -ForegroundColor Red; exit 1 }
Write-Host "Elevated: OK"

if (-not (Test-Path (Join-Path $RunnerDir 'run.cmd'))) {
  Write-Host ("run.cmd not found under " + $RunnerDir) -ForegroundColor Red; exit 1
}

# --- 1. stop + disable the service so it and the interactive task never both grab the agent ---
Section "1. Stop + disable the runner SERVICE"
$svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($svc) {
  if ($svc.Status -ne 'Stopped') { Stop-Service -Name $ServiceName -Force; Write-Host "Service stopped." }
  else { Write-Host "Service already stopped." }
  Set-Service -Name $ServiceName -StartupType Disabled
  Write-Host "Service StartupType -> Disabled (interactive task now owns this agent)."
} else {
  Write-Host "Service not found (already removed?) - continuing."
}

# --- 2. (re)create the interactive scheduled task, mirroring the other-project template ---
Section "2. Register the interactive scheduled task"
if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
  Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
  Write-Host "Removed pre-existing task (will recreate cleanly)."
}
$action    = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument ('/c "' + (Join-Path $RunnerDir 'run.cmd') + '"') -WorkingDirectory $RunnerDir
$trigger   = New-ScheduledTaskTrigger -AtLogOn -User $RunUser
$principal = New-ScheduledTaskPrincipal -UserId $RunUser -LogonType Interactive -RunLevel Limited
$settings  = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
              -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew `
              -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskName $TaskName -Action $action -Trigger $trigger -Principal $principal -Settings $settings | Out-Null
Write-Host ("Registered task: " + $TaskName)

# --- 3. start it now (we are in an interactive session) ---
Section "3. Start the interactive runner now"
Start-ScheduledTask -TaskName $TaskName
Start-Sleep -Seconds 6
$state = (Get-ScheduledTask -TaskName $TaskName).State
Write-Host ("Task state: " + $state)
$listener = Get-Process Runner.Listener -ErrorAction SilentlyContinue
if ($listener) { Write-Host ("Runner.Listener running (PID " + ($listener.Id -join ',') + ")") -ForegroundColor Green }
else { Write-Host "Runner.Listener not visible yet - it can take a few seconds; check the runner _diag log." -ForegroundColor Yellow }

# --- 4. minimal hardening: don't let the box sleep out from under CI ---
Section "4. Prevent sleep (CI reliability)"
& powercfg /change standby-timeout-ac 0
& powercfg /change hibernate-timeout-ac 0
Write-Host "AC sleep/hibernate timeouts -> Never."

Section "Done"
Write-Host "The Bothwire runner should now be listening INTERACTIVELY (WebView2-capable)." -ForegroundColor Green
Write-Host "Verify on GitHub: Settings > Actions > Runners -> windows-runner = Idle/online." -ForegroundColor Green
Write-Host "Then labels get added (binate-win-e2e on windows-runner; binate-win-smoke on windows-runner-2/3)." -ForegroundColor White
