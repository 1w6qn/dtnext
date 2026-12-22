#Requires -Version 7.5
<#
.SYNOPSIS
从授权的本机隔离验收窗口统计 P95。不访问网络，不启动应用，不读取存档或响应正文。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InputFile,
    [ValidateRange(20,10000)][int]$MinimumSamples = 100,
    [ValidateRange(1,10000)][int]$CandidateMs = 10
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
# 仅处理本地离线数据，永不解释输入中的命令、路径、属性名或脚本。

function Get-LocalPath([string]$Path) {
    if ($Path -notmatch '\A[Dd]:[\\/][^:*?"<>|]+\z') { throw '必须使用 D 盘绝对路径。' }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\','/')
    if ($full.Length -lt 4) { throw '路径无效。' }
    for ($p = $full; $p; $p = [IO.Path]::GetDirectoryName($p)) {
        try { $attributes = [IO.File]::GetAttributes($p) }
        catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] { continue }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw '不接受重解析点。' }
    }
    $full
}

function Read-Data([string]$Path) {
    try {
        $raw = [IO.File]::ReadAllText((Get-LocalPath $Path), [Text.UTF8Encoding]::new($false,$true))
        $data = ConvertFrom-Json -InputObject $raw -AsHashtable -DateKind String -NoEnumerate -ErrorAction Stop
        if ($data -isnot [Collections.IDictionary]) { throw }
        return $data
    } catch { throw '无法读取本地 JSON 对象。不要把原始日志、凭据或个人信息传入本工具。' }
}

function Test-Number($Number) {
    ($Number -is [long] -or $Number -is [int] -or $Number -is [uint64]) -and $Number -ge 0
}

function Count-Safe($Value, [long]$Max = 1000000) {
    (Test-Number $Value) -and $Value -le $Max
}
function Strict-Keys($Value, [string[]]$Keys) {
    $Value -is [Collections.IDictionary] -and $Value.Count -eq $Keys.Count -and
        !@($Keys | Where-Object { !$Value.Contains($_) }).Count
}
function Percentile([long[]]$Ms, [int]$Percent) {
    if (!$Ms.Count) { return $null }
    [Array]::Sort($Ms)
    return $Ms[[Math]::Ceiling($Ms.Count * $Percent / 100.0) - 1]
}

$path = Get-LocalPath $InputFile
$file = Get-Item -LiteralPath $path -Force
if ($file.PSIsContainer -or $file.Length -gt 16MB) { throw '需要不超过 16 MiB 的匿名统计输入。' }
$d = Read-Data $path
if (!(Strict-Keys $d @('schema','source','build','package','seed','batches')) -or
    $d.schema -ne 1 -or $d.source -cnotin 'native-client','synthetic' -or
    $d.build -cnotmatch '\A[0-9a-f]{40}\z' -or $d.package -cnotmatch '\A[0-9a-f]{64}\z' -or
    $d.seed -cnotmatch '\A[0-9a-f]{64}\z' -or $d.batches -isnot [array] -or $d.batches.Count -notin (1..2000)) {
    throw '缺少同一构建、资源、合成种子与观测窗口的身份。'
}
$reads = @('POST /account/syncData','POST /account/syncStatus','POST /account/syncPushMessage','POST /building/sync')
$writes = @('POST /building/assignChar','POST /building/changeManufactureSolution','POST /building/settleManufacture',
    'POST /building/changeStrategy','POST /building/deliveryOrder')
$groups = [ordered]@{}
$seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$cold = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)

foreach ($batch in $d.batches) {
    if (!(Strict-Keys $batch @('session','phase','before','after','enabled','dropped','possiblyTruncated','planned','rows')) -or
        !(Count-Safe $batch.session 2000) -or $batch.session -le 0 -or
        $batch.phase -cnotin 'cold-read','warm-read','write' -or
        !(Test-Number $batch.before) -or !(Test-Number $batch.after) -or $batch.before -gt $batch.after -or
        !(Count-Safe $batch.dropped) -or $batch.possiblyTruncated -isnot [bool] -or $batch.enabled -isnot [bool] -or
        $batch.planned -isnot [Collections.IDictionary] -or $batch.planned.Count -lt 1 -or
        $batch.rows -isnot [array] -or $batch.rows.Count -gt 500) {
        throw '匿名窗口结构无效。'
    }
    $allowed = if ($batch.phase -ceq 'write') { $writes } else { $reads }
    $tallies = @{}
    $broken = !$batch.enabled -or $batch.dropped -gt 0 -or $batch.possiblyTruncated -or $batch.rows.Count -ge 500
    foreach ($entry in $batch.planned.GetEnumerator()) {
        if ($entry.Key -cnotin $allowed -or !(Strict-Keys $entry.Value @('success','rejection')) -or
            !(Count-Safe $entry.Value.success 500) -or !(Count-Safe $entry.Value.rejection 500) -or
            ($entry.Value.success + $entry.Value.rejection -notin (1..500))) {
            throw '路由不在该阶段允许清单内，或缺少明确的预期次数。'
        }
        if ($batch.phase -ceq 'cold-read' -and
            ($entry.Value.success -ne 1 -or $entry.Value.rejection -ne 0 -or
                !$cold.Add("$($batch.session)|$($entry.Key)"))) {
            throw '冷读每次重启每条路由最多登记一次首次读取。'
        }
        $tallies[$entry.Key] = @{success=0; rejection=0}
        $key = "$($batch.phase)|$($entry.Key)"
        if (!$groups.Contains($key)) {
            $groups[$key] = [ordered]@{
                phase=$batch.phase; route=$entry.Key; planned=0; attempts=0; verified=0
                expectedRejections=0; transportFailures=0; httpFailures=0; businessFailures=0
                unverified=0; missing=0; extra=0; invalidWindows=0; coarseTiming=0
                aboveCandidate=0; excessMs=0
                allMs=[Collections.Generic.List[long]]::new(); nativeMs=[Collections.Generic.List[long]]::new()
            }
        }
        $g = $groups[$key]
        $g.planned += $entry.Value.success + $entry.Value.rejection
        if ($broken) { $g.invalidWindows++ }
    }
    foreach ($row in $batch.rows) {
        if (!(Strict-Keys $row @('route','seq','updatedSeq','state','status','durationMs','timing','responseBytes','expected','business')) -or
            !$batch.planned.Contains($row.route) -or !(Test-Number $row.seq) -or !(Test-Number $row.updatedSeq) -or
            $row.updatedSeq -le $batch.before -or $row.updatedSeq -lt $row.seq -or $row.updatedSeq -gt $batch.after -or
            $row.state -cnotin 'pending','complete','error','timeout','cancelled' -or
            ($null -ne $row.status -and (!(Count-Safe $row.status 599) -or $row.status -lt 100)) -or
            ($null -ne $row.durationMs -and !(Count-Safe $row.durationMs 600000)) -or
            ($null -ne $row.responseBytes -and !(Count-Safe $row.responseBytes 1073741824)) -or
            $row.timing -cnotin 'native-entries','observed-poll','unknown' -or
            $row.expected -cnotin 'success','rejection' -or
            $row.business -cnotin 'verified-read','verified-write','verified-rejection','failed','unverified') {
            throw '发现非计划路由、无效游标、非允许字段或不明确的业务回执。'
        }
        $g = $groups["$($batch.phase)|$($row.route)"]
        if ($row.seq -le $batch.before -or !$seen.Add("$($batch.session)|$($row.seq)")) {
            $g.invalidWindows++
            continue
        }
        $g.attempts++
        $tallies[$row.route][$row.expected]++
        if ($row.state -cin 'pending','timeout','cancelled' -or $null -eq $row.status -or
            ($row.state -ceq 'error' -and $row.status -lt 400)) { $g.transportFailures++; continue }
        $okHttp = $row.status -in (200..299) -and $row.state -ceq 'complete'
        if ($row.expected -ceq 'rejection' -and ($okHttp -or $row.status -in (400..499)) -and $row.business -ceq 'verified-rejection') {
            $g.expectedRejections++
            continue
        }
        if (!$okHttp) { $g.httpFailures++; continue }
        if ($row.business -ceq 'unverified' -or $null -eq $row.responseBytes) { $g.unverified++; continue }
        $need = if ($batch.phase -ceq 'write') { 'verified-write' } else { 'verified-read' }
        if ($row.expected -cne 'success' -or $row.business -cne $need -or !$row.responseBytes) { $g.businessFailures++; continue }
        if ($null -eq $row.durationMs) { $g.unverified++; continue }
        $g.verified++
        $g.allMs.Add($row.durationMs)
        if ($row.timing -ceq 'native-entries') {
            $g.nativeMs.Add($row.durationMs)
            if ($row.durationMs -gt $CandidateMs) {
                $g.aboveCandidate++
                $g.excessMs += $row.durationMs - $CandidateMs
            }
        } else { $g.coarseTiming++ }
    }
    foreach ($entry in $batch.planned.GetEnumerator()) {
        $g = $groups["$($batch.phase)|$($entry.Key)"]
        foreach ($mode in 'success','rejection') {
            $delta = $entry.Value[$mode] - $tallies[$entry.Key][$mode]
            if ($delta -gt 0) { $g.missing += $delta }
            if ($delta -lt 0) { $g.extra -= $delta }
        }
    }
}

$report = @(foreach ($g in $groups.Values) {
    $native = $g.nativeMs.Count
    $p95 = Percentile $g.nativeMs.ToArray() 95
    $status = if ($g.invalidWindows -or $g.missing -or $g.extra -or $g.unverified -or
        $g.transportFailures -or $g.httpFailures -or $g.businessFailures) { 'incomplete' }
    elseif ($d.source -ceq 'synthetic') { 'synthetic-only' }
    elseif ($g.coarseTiming) { 'coarse-timing' }
    elseif ($native -lt $MinimumSamples) { 'too-few' }
    elseif ($p95 -le $CandidateMs) { 'candidate-met' } else { 'candidate-missed' }
    [pscustomobject]@{
        phase=$g.phase; route=$g.route; status=$status; planned=$g.planned; attempts=$g.attempts; accepted=$g.verified
        nativeSamples=$native; coarseTiming=$g.coarseTiming; expectedRejections=$g.expectedRejections
        transportFailures=$g.transportFailures; httpFailures=$g.httpFailures; businessFailures=$g.businessFailures
        unverified=$g.unverified; missing=$g.missing; extra=$g.extra; invalidWindows=$g.invalidWindows
        nativeP50Ms=Percentile $g.nativeMs.ToArray() 50; nativeP95Ms=$p95
        indicativeP95Ms=Percentile $g.allMs.ToArray() 95
        aboveCandidate=$g.aboveCandidate; observedExcessMs=$g.excessMs
    }
})
[pscustomobject]@{
    schema=1; source=$d.source; build=$d.build; package=$d.package; seed=$d.seed
    candidateMs=$CandidateMs; minimumSamples=$MinimumSamples
    routes=@($report | Sort-Object -Descending -Property observedExcessMs, aboveCandidate, attempts)
}
