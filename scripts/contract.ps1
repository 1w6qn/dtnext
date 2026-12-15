# contract-gen: regenerate (default), -Check to verify freshness, -Report for surface coverage.
[CmdletBinding()]
param([switch]$Check, [switch]$Report, [switch]$RouteIndex)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
Set-Location $proj
$args2 = @('run', '-q', '-p', 'contract-gen', '--', '--manifest', 'contracts/endpoints.json', '--surface', 'contracts/service-codes.json', '--type-map', 'contracts/type-map.json', '--errors', 'contracts/errors.json', '--results', 'contracts/results.json', '--out', 'crates/dtnext-contract/src/generated.rs')
if ($Check) { $args2 += '--check' }
if ($Report) { $args2 += '--report' }
if ($RouteIndex) { $args2 += '--route-index' }
& cargo @args2
exit $LASTEXITCODE
