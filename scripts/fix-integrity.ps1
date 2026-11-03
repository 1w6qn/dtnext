<#
.SYNOPSIS
  Restore Medium integrity level for this repository working tree.

.DESCRIPTION
  Windows shows an "Open File - Security Warning" ("unknown publisher") dialog
  when Explorer launches an executable whose integrity level is Low. A sandboxed
  agent runtime can mark a workspace directory as Low Mandatory Level
  (NW = no-write-up); every file created afterwards inherits Low, including
  target\release\dtnext.exe. This script sets the tree back to Medium, which is
  the normal level for files in a user profile.

  Run it again if the warning ever comes back (for example after a sandboxed
  tool re-applies its ACLs to the workspace).

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fix-integrity.ps1

.NOTES
  Changing an integrity label on files you own normally works without admin
  rights; if icacls reports access denied, run the script from an elevated shell.
#>
[CmdletBinding()]
param(
    [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
)

$ErrorActionPreference = 'Continue'

function Get-IntegrityLabel([string]$Path) {
    $line = icacls $Path 2>&1 | Select-String 'Mandatory Label' | Select-Object -First 1
    if ($null -eq $line) { return 'NO-LABEL (Medium default)' }
    return ($line.ToString() -replace '\s+', ' ').Trim()
}

if (-not (Test-Path -LiteralPath $Root)) {
    Write-Error "root not found: $Root"
    exit 1
}

$probeExe = Join-Path $Root 'target\release\dtnext.exe'

Write-Host "root   : $Root"
Write-Host "before : $(Get-IntegrityLabel $Root)"
if (Test-Path -LiteralPath $probeExe) {
    Write-Host "exe    : $(Get-IntegrityLabel $probeExe)"
}

Write-Host 'setting Mandatory Level = Medium recursively (this can take a while)...'
$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
$out = icacls $Root /setintegritylevel '(OI)(CI)Medium' /T /C 2>&1
$stopwatch.Stop()

$summary = $out | Select-String 'Successfully processed' | Select-Object -Last 1
if ($summary) { Write-Host $summary.ToString().Trim() }
Write-Host ("elapsed: {0:N1}s" -f ($stopwatch.ElapsedMilliseconds / 1000.0))

$failedLine = $out | Select-String 'Failed processing' | Select-Object -First 1
if ($failedLine -and ($failedLine.ToString() -notmatch 'Failed processing 0 files')) {
    Write-Warning $failedLine.ToString().Trim()
    Write-Warning 'if access was denied, re-run from an elevated shell'
}

Write-Host "after  : $(Get-IntegrityLabel $Root)"
if (Test-Path -LiteralPath $probeExe) {
    Write-Host "exe    : $(Get-IntegrityLabel $probeExe)"
}

Write-Host ''
Write-Host 'next: double-click target\release\dtnext.exe (or target\debug\dtnext.exe);'
Write-Host '      the security warning should no longer appear.'
Write-Host 'note: only this tree is fixed; the parent D:\develop keeps its own label.'
