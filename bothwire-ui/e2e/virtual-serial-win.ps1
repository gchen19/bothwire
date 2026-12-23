<#
.SYNOPSIS
  Windows equivalent of e2e/virtual-serial.py - drains one side of a virtual
  COM-port pair so the app's writes never block.

.DESCRIPTION
  POSIX uses a pty pair (master/slave): the harness holds the master open and
  drains it while the app opens the slave like a real serial device. Windows
  has no ptys; the equivalent is a com0com null-modem pair (two real,
  kernel-emulated COM ports cross-wired). The app opens the A side; this script
  opens and continuously drains the B side so the pair behaves like a loopback
  sink - matching the POSIX harness, which also just discards what the app
  writes (it never echoes).

  Provisioning the com0com pair itself is a one-time runner setup step (see
  docs/WindowsRunnerSetup.md); this script only attaches to the B side and
  drains it, then exits cleanly when terminated by the orchestrator.

  Uses System.IO.Ports.SerialPort from the .NET BCL, so it runs under stock
  Windows PowerShell 5.1 with no extra dependencies.

.PARAMETER Port
  The B-side COM port name to open and drain (e.g. "COM92").

.PARAMETER Baud
  Baud rate to open at. Irrelevant for a virtual pair (com0com ignores line
  timing), but SerialPort requires one. Defaults to 115200 to match the app.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Port,
    [int]$Baud = 115200
)

$ErrorActionPreference = "Stop"

$sp = New-Object System.IO.Ports.SerialPort `
    $Port, $Baud, ([System.IO.Ports.Parity]::None), 8, ([System.IO.Ports.StopBits]::One)
$sp.ReadTimeout = 500
$sp.WriteTimeout = 500

$sp.Open()
Write-Host "virtual serial drainer ready: $Port @ $Baud"

try {
    while ($true) {
        # ReadExisting() returns immediately with whatever is buffered (or "")
        # - no exception on idle - so this loop just discards inbound bytes.
        try { $null = $sp.ReadExisting() } catch { }
        Start-Sleep -Milliseconds 100
    }
} finally {
    try { $sp.Close() } catch { }
}
