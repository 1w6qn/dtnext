# contract-gen: regenerate (default) or check (-Check) the generated endpoint table.
param([switch]$Check)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
Set-Location $proj
$args2 = @('run', '-q', '-p', 'contract-gen', '--', '--manifest', 'contracts/endpoints.json', '--out', 'crates/dtnext-contract/src/generated.rs')
if ($Check) { $args2 += '--check' }
& cargo @args2
exit $LASTEXITCODE
