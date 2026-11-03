# cargo test (workspace).
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
Set-Location $proj
cargo test --workspace 2>&1
exit $LASTEXITCODE
