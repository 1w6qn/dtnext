#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/tool-catalog.ps1')
$gui = Join-Path $repo (Get-DtnextToolCatalog)['gui'].WindowsPath
if (-not (Test-Path -LiteralPath $gui -PathType Leaf)) { throw '请先运行 ./dev.ps1 run gui -BuildOnly。' }
$options = @('--desktop-job','client-plugins','-CheckOnly')
if ($GameDir) { $options += @('-GameDir', $GameDir) }
& $gui @options | Out-String | Write-Output
exit $LASTEXITCODE
