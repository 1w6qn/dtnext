# Prepare or run an isolated 1-7 replay branch witness. Does not change the installed client.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Stage,
    [Parameter(Mandatory)][string]$PreparedTask,
    [Parameter(Mandatory)][string]$Output,
    [switch]$PrepareOnly
)
$ErrorActionPreference = 'Stop'
$stageDir = (Resolve-Path -LiteralPath $Stage).Path
$task = (Resolve-Path -LiteralPath $PreparedTask).Path
$outDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
foreach ($p in @($stageDir,$task,$outDir)) {
    if ($p -notmatch '^D:\\') { throw "Expected D: drive: $p" }
}
if (Test-Path -LiteralPath $outDir) { throw 'Use a new output directory.' }
$manifest = Get-Content -LiteralPath (Join-Path $stageDir 'stage-manifest.json') -Raw | ConvertFrom-Json
if ($manifest.engineReady -ne $false -or $manifest.productName -ne 'DTWorker_' -or $manifest.output -ne $stageDir) {
    throw 'Expected an explicit staged Worker manifest.'
}
foreach ($p in @((Get-Item -LiteralPath (Split-Path -Parent $outDir)),(Get-Item -LiteralPath $stageDir))) {
    while ($p) {
        if ($p.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected reparse point: $p" }
        $p = $p.Parent
    }
}
$source = [IO.File]::ReadAllText($task).Replace(([string][char]13 + [char]10),[string][char]10)
$cut = [regex]::Matches($source, '(?m)^local ticks=0\nlocal checkpointJson')
if ($cut.Count -ne 1 -or $source -notmatch '(?m)^local workerNativeAutoDeploy=false$' -or
    $source -notmatch '(?m)^local workerObserveTick=nil$' -or $source -notmatch '(?m)^local workerPredictTick=nil$' -or
    $source -notmatch '(?m)^local workerRewindOperation=nil$') { throw 'Expected an ordinary prepared native replay task.' }
$head = $source.Substring(0,$cut[0].Index)
$path = [regex]::Matches($head,'(?m)^local workerResultPath=.*$')
if ($path.Count -ne 1) { throw 'Expected a single result path.' }
$probe = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../lua/worker/branch_probe.lua'))
New-Item -ItemType Directory -Path $outDir | Out-Null
$utf8 = [Text.UTF8Encoding]::new($false)
foreach ($mode in @('baseline','repeat','branch')) {
    $dir = Join-Path $outDir $mode
    New-Item -ItemType Directory -Path $dir | Out-Null
    $result = (Join-Path $dir 'result.json').Replace('\','/')
    $bytes = ($utf8.GetBytes($result) | ForEach-Object { '\' + $_.ToString('000') }) -join ''
    $h = $head.Replace($path[0].Value,('local workerResultPath="' + $bytes + '"'))
    $prefix = 'local probeBranch=' + ($mode -eq 'branch').ToString().ToLowerInvariant() + [char]10
    [IO.File]::WriteAllText((Join-Path $dir 'task.lua'),$prefix + $h + $probe,$utf8)
}
if ($PrepareOnly) { Write-Output $outDir; return }

$oldTemp = $env:TEMP; $oldTmp = $env:TMP; $oldTmpDir = $env:TMPDIR
$env:TEMP = $outDir; $env:TMP = $outDir; $env:TMPDIR = $outDir
try {
    foreach ($mode in @('baseline','repeat','branch')) {
        $dir = Join-Path $outDir $mode
        $report = Join-Path $dir 'host.json'
        $script = Join-Path $dir 'task.lua'
        $workerArgs = @('--report',('"' + $report + '"'),'--timeout-seconds','38','--script',('"' + $script + '"'),'--owned-process-exit')
        $p = Start-Process -FilePath (Join-Path $stageDir 'worker.exe') -WorkingDirectory $stageDir -ArgumentList $workerArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $dir 'stdout.log') -RedirectStandardError (Join-Path $dir 'stderr.log')
        if (-not $p.WaitForExit(45000)) { $p.Kill(); $p.WaitForExit(); throw "$mode Worker timed out." }
        if (-not (Test-Path -LiteralPath $report)) { throw "$mode Worker stopped before it produced evidence (exit $($p.ExitCode)); see $dir" }
        $hostResult = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
        if ($p.ExitCode -ne 0 -or $hostResult.status -ne 'passed') {
            throw "$mode Worker failed (exit $($p.ExitCode)): $($hostResult.details.error); see $report"
        }
    }
} finally {
    $env:TEMP = $oldTemp; $env:TMP = $oldTmp; $env:TMPDIR = $oldTmpDir
}
$a,$b,$c = foreach ($mode in @('baseline','repeat','branch')) {
    Get-Content -LiteralPath (Join-Path $outDir "$mode/result.json") -Raw | ConvertFrom-Json
}
function Shape($v) { ConvertTo-Json -InputObject $v -Depth 12 -Compress }
if ((Shape $a) -cne (Shape $b) -or (Shape $a.checkpoint) -cne (Shape $c.checkpoint) -or
    -not $a.replayEnabled -or $c.replayEnabled -or $a.units.Count -ne 2 -or $c.units.Count -ne 0) {
    throw 'Native branch witness did not match the required baseline/branch conditions.'
}
[pscustomobject]@{status='passed'; checkpointTick=$a.checkpoint.tick; comparedThroughTick=$a.tick; output=$outDir}
