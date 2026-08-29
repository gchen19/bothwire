# remove-runner-service.ps1  -  RUN ELEVATED
#   Right-click Windows PowerShell -> "Run as administrator", then:
#   powershell -ExecutionPolicy Bypass -File <path>\remove-runner-service.ps1
#
# Deletes the leftover GitHub Actions runner *service* on windows-runner,
# the counterpart to convert-runner-interactive.ps1 (gh #199).
#
# Why (gh #199): the box serves CI from an interactive scheduled task, because
# WebView2 needs a window station. The old service runs as
# NT AUTHORITY\NETWORK SERVICE in session 0, which has none - every E2E spec
# dies on "session not created: DevToolsActivePort file doesn't exist", each
# after its own 2-minute timeout, while `Tauri (Windows)` keeps passing because
# a build needs no desktop.
#
# convert-runner-interactive.ps1 left the service Stopped + Disabled, which is
# not enough: when the box shows offline, "start the runner service" is a
# reachable, plausible-looking, always-wrong recovery, and on 2026-07-31 someone
# (correctly reasoning that the runner was down) did exactly that and burned
# three 15-minute red runs. Disabled only makes it a bad idea; deleting makes it
# impossible.
#
# This does NOT unregister the runner from GitHub - it removes only the Windows
# service. The runner registration (.runner/.credentials) and run.cmd are
# untouched, and the interactive task keeps serving jobs throughout. To put the
# service back (you shouldn't), re-run:
#   C:\actions-runner-Binate\config.cmd --runasservice

$ErrorActionPreference = 'Stop'

$RunnerDir   = 'C:\actions-runner-Binate'
$ServiceName = 'actions.runner.gchen19-Binate.windows-runner'
$TaskName    = 'Binate E2E Runner (interactive)'

function Section($t) { Write-Host "`n=== $t ===" -ForegroundColor Cyan }

# --- elevation guard ---
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
          ).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host "NOT ELEVATED. Re-open PowerShell as Administrator and re-run." -ForegroundColor Red
    exit 1
}
Write-Host "Elevated: OK"

Section "Preflight: the interactive task must be the live listener"

# Deleting the service is only safe if the *other* listener is actually serving
# jobs. If the interactive task is missing or stopped, the service may be the
# only thing keeping this runner online, and removing it would take the box
# offline with no obvious way back. Fix the task first, then re-run.
$task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
if (-not $task) {
    Write-Host "Scheduled task '$TaskName' not found." -ForegroundColor Red
    Write-Host "Run convert-runner-interactive.ps1 first - deleting the service now would" -ForegroundColor Red
    Write-Host "leave this box with no runner at all." -ForegroundColor Red
    exit 1
}
Write-Host "Task '$TaskName': State=$($task.State), LogonType=$($task.Principal.LogonType), User=$($task.Principal.UserId)"
if ($task.State -ne 'Running') {
    Write-Host "Task is not Running. Start it and confirm the runner is online first:" -ForegroundColor Red
    Write-Host "  Start-ScheduledTask -TaskName '$TaskName'" -ForegroundColor Red
    exit 1
}

$listener = Get-Process -Name 'Runner.Listener' -ErrorAction SilentlyContinue
if (-not $listener) {
    Write-Host "No Runner.Listener process is running - the task is scheduled but not" -ForegroundColor Red
    Write-Host "actually listening. Investigate before deleting the service." -ForegroundColor Red
    exit 1
}
Write-Host "Runner.Listener: pid $($listener.Id -join ', ') - runner is live"

Section "Service"

$svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if (-not $svc) {
    Write-Host "Service '$ServiceName' is already gone. Nothing to do."
} else {
    Write-Host "Found: Status=$($svc.Status), StartType=$($svc.StartType)"
    if ($svc.Status -ne 'Stopped') {
        Write-Host "Stopping it first..."
        Stop-Service -Name $ServiceName -Force -Confirm:$false
        (Get-Service -Name $ServiceName).WaitForStatus('Stopped', '00:00:30')
    }
    Write-Host "Deleting..."
    sc.exe delete $ServiceName | Out-Host
    Start-Sleep -Seconds 1
    if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
        Write-Host "Service still present - a pending-delete usually clears on reboot." -ForegroundColor Yellow
    } else {
        Write-Host "Service deleted." -ForegroundColor Green
    }
}

Section "Runner .service marker"

# The runner writes this file when configured with --runasservice; it is how
# config.cmd decides whether a service exists. Leaving it behind after the
# service is gone makes `config.cmd remove` try to delete a service that isn't
# there.
$marker = Join-Path $RunnerDir '.service'
if (Test-Path $marker) {
    $backup = "$marker.removed"
    Write-Host "Moving $marker -> $backup (contents: $(Get-Content $marker))"
    Move-Item -Path $marker -Destination $backup -Force
} else {
    Write-Host "No .service marker present."
}

Section "Verify"

$svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
Write-Host "Service present: $([bool]$svc)"
Write-Host "Task state:     $((Get-ScheduledTask -TaskName $TaskName).State)"
Write-Host "Listener pids:  $((Get-Process -Name 'Runner.Listener' -ErrorAction SilentlyContinue).Id -join ', ')"
Write-Host ""
Write-Host "Done. The only way to run this runner is now the interactive task -" -ForegroundColor Green
Write-Host "which is the only way that works for WebView2 E2E." -ForegroundColor Green
