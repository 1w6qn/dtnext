#requires -Version 7.3
<#
.SYNOPSIS
    手动测量离线规划器经过 stdin/stdout 的实际延迟，输出单份 JSON。
.DESCRIPTION
    每次启动一个全新进程，先记录冷准备时间，再逐条提交观测并等到终态。
    TickSpan=1 反复重算开局；默认循环观察开局前 60 帧，不修改费用或部署。
    每次提交完整状态，不执行任何动作，不启动游戏，不读写存档。
    Wall 包含两端管道与 PowerShell 读取开销；Planner 是程序自报的计算耗时。
    可单独设置热身预算。first_model_clear 和 first_perfect 按正式样本计数，
    sum_response_us 为此前各次响应耗时之和加本次首次达标的耗时，不含样本间处理。
    这里衡量同一关卡的热启动延迟，不是不同关卡的通过率或客户端验证。
.EXAMPLE
    ./Measure-Stream.ps1 -Planner D:/build/release/dtnext-planner.exe -Stage 3-8 -BudgetMs 5
.EXAMPLE
    ./Measure-Stream.ps1 -Planner D:/build/release/dtnext-planner.exe -Stage 7-18 -Resources 'D:/DTNext/data/resources' -Cache 'D:/DTNext/data/resource-cache/bundles' -BudgetMs 16
.EXAMPLE
    ./Measure-Stream.ps1 -Planner D:/build/release/dtnext-planner.exe -Stage 3-8 -TickSpan 1 -Warmup 1 -WarmupBudgetMs 100 -BudgetMs 1
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Planner,
    [ValidateNotNullOrEmpty()][string]$Stage = 'H8-4',
    [ValidateRange(1, 60000)][int]$BudgetMs = 5,
    [ValidateRange(1, 100000)][int]$Samples = 200,
    [ValidateRange(0, 1000)][int]$Warmup = 10,
    [ValidateRange(1, 60000)][int]$WarmupBudgetMs = $BudgetMs,
    [ValidateRange(1, 432000)][int]$TickSpan = 60,
    [string]$Game,
    [string]$Release,
    [string]$Resources,
    [string]$Cache,
    [switch]$IncludeSamples
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
function Measure-Latency([long[]]$Values, [long]$Limit) {
    $n = $Values.Length
    if ($n -eq 0) { return [ordered]@{ samples = 0 } }
    [array]::Sort($Values)
    $late = 0
    foreach ($x in $Values) { if ($x -gt $Limit) { ++$late } }
    return [ordered]@{
        samples = $n
        p50_us = $Values[[math]::Ceiling($n * 0.50) - 1]
        p95_us = $Values[[math]::Ceiling($n * 0.95) - 1]
        p99_us = $Values[[math]::Ceiling($n * 0.99) - 1]
        max_us = $Values[-1]
        over_budget = $late
        over_budget_percent = [math]::Round(100.0 * $late / $n, 3)
    }
}

$exe = Get-Item -LiteralPath $Planner
if ($exe.PSIsContainer) { throw 'Planner 必须指向规划器的可执行文件。' }
$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = $exe.FullName
$info.WorkingDirectory = (Resolve-Path -LiteralPath "$PSScriptRoot/../../..").ProviderPath
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$info.StandardInputEncoding = [Text.UTF8Encoding]::new($false)
$info.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
# Explicit directories are resolved relative to the caller, not the executable
# or the checkout containing this script. Omitted settings use CLI defaults.
$directories = [ordered]@{ '--resources' = $Resources; '--cache' = $Cache; '--game' = $Game }
foreach ($key in $directories.Keys) {
    if (!$directories[$key]) { continue }
    $dir = Get-Item -LiteralPath $directories[$key]
    if ($dir -isnot [IO.DirectoryInfo]) { throw "$key 必须指向本地目录。" }
    $info.ArgumentList.Add($key)
    $info.ArgumentList.Add($dir.FullName)
}
if ($Release) {
    $info.ArgumentList.Add('--release')
    $info.ArgumentList.Add($Release)
}
foreach ($item in @('stream', '--stage', $Stage)) { $info.ArgumentList.Add($item) }

$limit = [long]$BudgetMs * 1000
$wait = [TimeSpan]::FromMilliseconds([math]::Max($BudgetMs, $WarmupBudgetMs) + 10000)
$deadline = [TimeSpan]::FromSeconds(120)
$plannerUs = [long[]]::new($Samples)
$wallUs = [long[]]::new($Samples)
$firstUs = [Collections.Generic.List[long]]::new()
$rows = [Collections.Generic.List[object]]::new()
$stops = @{}
$quality = @{}
$cleared = 0
$sumUs = 0L
$firstClear = $null
$firstPerfect = $null
$warmupLast = $null
$sha = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash
$timer = [Diagnostics.Stopwatch]::StartNew()
$proc = [Diagnostics.Process]::Start($info)
try {
    $out = $proc.StandardOutput
    $writer = $proc.StandardInput
    $writer.AutoFlush = $true
    $raw = $out.ReadLineAsync().WaitAsync($deadline).GetAwaiter().GetResult()
    $coldUs = [long]($timer.Elapsed.Ticks / 10)
    if (!$raw) { throw '未收到 ready，请检查上方错误、资源版本和关卡。' }
    $ready = [Text.Json.Nodes.JsonNode]::Parse($raw)
    if ($ready['event'].ToString() -ne 'ready') { throw $raw }
    for ($i = -$Warmup; $i -lt $Samples; ++$i) {
        $rev = 1 + $Warmup + $i
        $tick = [math]::Max(0, $i) % $TickSpan
        $requestMs = if ($i -lt 0) { $WarmupBudgetMs } else { $BudgetMs }
        $line = '{"revision":' + $rev + ',"budget_ms":' + $requestMs + ',"observation":{"tick":' + $tick + '}}'
        $first = $null
        $timer.Restart()
        $writer.WriteLine($line)
        while ($true) {
            $raw = $out.ReadLineAsync().WaitAsync($wait).GetAwaiter().GetResult()
            $wall = [long]($timer.Elapsed.Ticks / 10)
            if (!$raw) { throw "版本 $rev 的响应提前结束。" }
            $v = [Text.Json.Nodes.JsonNode]::Parse($raw)
            if ($v['event'].ToString() -eq 'error') { throw $raw }
            if ($v['revision'].GetValue[long]() -ne $rev) { throw "响应版本与请求 $rev 不符。" }
            if ($v['event'].ToString() -eq 'accepted') { continue }
            if ($v['event'].ToString() -ne 'result') { throw $raw }
            if ($null -eq $first -and $null -ne $v['verified_us']) { $first = $wall }
            if ($i -ge 0 -and $null -eq $firstPerfect -and $v['model_clear'].GetValue[bool]()) {
                $point = [ordered]@{ sample = $i + 1; revision = $rev; wall_us = $wall; sum_response_us = $sumUs + $wall }
                if ($null -eq $firstClear) { $firstClear = $point }
                if ($v['quality'].ToString() -eq 'perfect') { $firstPerfect = $point }
            }
            if ($null -ne $v['stop']) { break }
        }
        if ($i -lt 0) {
            if ($i -eq -1) {
                $warmupLast = [ordered]@{ stop = $v['stop'].ToString(); wall_us = $wall
                    quality = if ($null -eq $v['quality']) { 'none' } else { $v['quality'].ToString() } }
            }
            continue
        }
        $sumUs += $wall
        $plannerUs[$i] = $v['elapsed_us'].GetValue[long]()
        $wallUs[$i] = $wall
        if ($null -ne $first) { $firstUs.Add($first) }
        $stop = $v['stop'].ToString()
        $kind = if ($null -eq $v['quality']) { 'none' } else { $v['quality'].ToString() }
        $stops[$stop] = 1 + $stops[$stop]
        $quality[$kind] = 1 + $quality[$kind]
        if ($v['model_clear'].GetValue[bool]()) { ++$cleared }
        if ($IncludeSamples) {
            $rows.Add([ordered]@{ revision = $rev; tick = $tick; planner_us = $plannerUs[$i]
                    wall_us = $wall; first_candidate_wall_us = $first; stop = $stop; quality = $kind
                    improvements = $v['improvements'].GetValue[long]()
                    fingerprint = if ($null -ne $v['plan']) { $v['plan']['fingerprint'].ToString() } else { $null } })
        }
    }
    $writer.WriteLine('{"quit":true}')
    $writer.Close()
    $raw = $out.ReadLineAsync().WaitAsync($wait).GetAwaiter().GetResult()
    if (!$raw -or [Text.Json.Nodes.JsonNode]::Parse($raw)['event'].ToString() -ne 'quit') { throw '规划器未确认退出。' }
    if (!$proc.WaitForExit(10000) -or $proc.ExitCode -ne 0) { throw '规划器未正常退出。' }
    $summary = [ordered]@{
        scope = '热进程，逐条完整观测；格点模型复验，不等同真实客户端通关。'
        stage = $Stage; planner_sha256 = $sha
        identity = ($ready['identity'].ToJsonString() | ConvertFrom-Json -AsHashtable)
        warnings = ($ready['warnings'].ToJsonString() | ConvertFrom-Json -AsHashtable -NoEnumerate)
        budget_ms = $BudgetMs; warmup = $Warmup; tick_span = $TickSpan; ready_us = $coldUs
        warmup_budget_ms = $WarmupBudgetMs; warmup_last = $warmupLast
        first_model_clear = $firstClear; first_perfect = $firstPerfect; sum_response_us = $sumUs
        wall = Measure-Latency $wallUs $limit
        planner = Measure-Latency $plannerUs $limit
        first_candidate_wall = Measure-Latency $firstUs.ToArray() $limit
        stop = $stops; quality = $quality; model_clear = $cleared; client_verified = $false
    }
    if ($IncludeSamples) { $summary['observations'] = $rows }
    $summary | ConvertTo-Json -Depth 8
}
finally {
    if (!$proc.HasExited) { $proc.Kill() }
    $proc.Dispose()
}
