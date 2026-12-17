# The decompiled client tree lives outside this repo; pass -Reference or set $env:ARKNIGHTS_REF.
param([string]$Reference = $env:ARKNIGHTS_REF, [switch]$Check)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
Set-Location $proj
if ([string]::IsNullOrWhiteSpace($Reference) -or -not (Test-Path -LiteralPath $Reference -PathType Container)) {
  Write-Error "reference tree not found: $Reference (pass -Reference or set `$env:ARKNIGHTS_REF)"
  exit 2
}
$args2 = @('run', '-q', '-p', 'contract-gen', '--', 'type-map', '--reference', $Reference, '--service-codes', 'contracts/service-codes.json', '--out', 'contracts/type-map.json')
if ($Check) { $args2 += '--check' }
& cargo @args2
exit $LASTEXITCODE
