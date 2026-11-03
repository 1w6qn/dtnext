# Light-load bench (server must be running).
param(
    [string]$Url = 'http://127.0.0.1:19100/general/v1/server_time',
    [int]$Connections = 64,
    [int]$Duration = 5
)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $proj 'target\release\dtnext-bench.exe'
if (-not (Test-Path $bin)) { $bin = Join-Path $proj 'target\debug\dtnext-bench.exe' }
if (-not (Test-Path $bin)) { throw "missing dtnext-bench; run scripts/build.ps1" }
& $bin --url $Url --connections $Connections --duration $Duration
exit $LASTEXITCODE
