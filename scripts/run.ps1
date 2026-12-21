<#
.SYNOPSIS
    Starts the already-built Windows exe without running cargo.

.DESCRIPTION
    Launches target\<profile>\sweepspot.exe directly (default: fast). If it has not been built
    yet, prints a message and exits instead of compiling anything.

.EXAMPLE
    .\scripts\run.ps1            # run target\fast\sweepspot.exe
    .\scripts\run.ps1 -Demo      # same, in demo mode
    .\scripts\run.ps1 -Release   # run target\release\sweepspot.exe
#>
param(
    [switch]$Demo,
    [switch]$Release,
    [switch]$DebugBuild
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$exeName = 'sweepspot.exe'
if ($DebugBuild) {
    $profileDir = 'debug'
} elseif ($Release) {
    $profileDir = 'release'
} else {
    $profileDir = 'fast'
}
$exe = Join-Path $root "target\$profileDir\$exeName"

if (-not (Test-Path -LiteralPath $exe)) {
    Write-Host "ERROR: $exe does not exist. Build it first with .\scripts\build.ps1 (or Rider: Build)." -ForegroundColor Red
    exit 1
}

$appArgs = @()
if ($Demo) { $appArgs += '--demo' }
Write-Host "==> Starting $exeName $appArgs ($profileDir profile, no build)"
$p = if ($appArgs.Count -gt 0) {
    Start-Process -FilePath $exe -ArgumentList $appArgs -WorkingDirectory $root -NoNewWindow -PassThru
} else {
    Start-Process -FilePath $exe -WorkingDirectory $root -NoNewWindow -PassThru
}
[void]$p.Handle # keeps the exit code readable in Windows PowerShell 5.1
$p.WaitForExit()
exit $p.ExitCode
