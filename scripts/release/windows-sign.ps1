# Sign files with the command in WINDOWS_SIGN_COMMAND (gh #140, #367).
#
#   windows-sign.ps1 <file>             sign one file
#   windows-sign.ps1 -Overlay <path>    write the Tauri config that makes
#                                       `tauri build` call this script
#
# WINDOWS_SIGN_COMMAND is one command line with %1 where the file goes, quoted
# as you would type it in cmd.exe:
#   "C:\Program Files (x86)\...\signtool.exe" sign /n "My Company" /fd sha256 %1
#
# Tauri's own string form splits the command on spaces and ignores quotes, so a
# signer under Program Files fails with os error 123. Its {cmd, args} form does
# not split, so Tauri is given this script and cmd.exe does the parsing, here
# and nowhere else.
param(
    [Parameter(Position = 0)][string]$File,
    [string]$Overlay
)
$ErrorActionPreference = 'Stop'

if ($Overlay) {
    $config = @{ bundle = @{ windows = @{ signCommand = @{
        cmd  = 'powershell'
        args = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $PSCommandPath, '%1')
    } } } }
    # Not Set-Content: Windows PowerShell's utf8 starts with a BOM, which Tauri's
    # JSON parser rejects.
    [IO.File]::WriteAllText($Overlay, ($config | ConvertTo-Json -Depth 6))
    exit 0
}

if (-not $env:WINDOWS_SIGN_COMMAND) { throw 'WINDOWS_SIGN_COMMAND is not set' }
if (-not $env:WINDOWS_SIGN_COMMAND.Contains('%1')) { throw 'WINDOWS_SIGN_COMMAND has no %1 for the file' }
$full = (Resolve-Path -LiteralPath $File).ProviderPath
$line = $env:WINDOWS_SIGN_COMMAND.Replace('"%1"', '%1').Replace('%1', "`"$full`"")

# /s: strip exactly the outer quotes and leave the rest as written. Started
# through .NET because PowerShell versions disagree on how to pass quotes on.
$start = New-Object Diagnostics.ProcessStartInfo $env:ComSpec, "/d /s /c `"$line`""
$start.UseShellExecute = $false
$process = [Diagnostics.Process]::Start($start)
$process.WaitForExit()
if ($process.ExitCode -ne 0) { throw "signing $full exited $($process.ExitCode)" }
