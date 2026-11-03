# cargo build (debug by default; -Release for release).
param([switch]$Release)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
Set-Location $proj
if ($Release) { cargo build --workspace --release } else { cargo build --workspace }
exit $LASTEXITCODE
