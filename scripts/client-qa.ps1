#Requires -Version 7.5
<#
.SYNOPSIS
隔离 PC 手工验收。只提交证据；不操作游戏，不重发请求。见 docs/audit/workflow.md。
#>
[CmdletBinding()]
param(
    [Parameter(Position=0)][ValidateSet('Plan','New','Begin','Arm','Observe','Resolve','Abort','Supplement','Report','Verify')]
    [string]$Action='Plan',
    [string]$Root, [string]$InputFile, [string]$CaseId, [string]$AttemptId, [int]$Step=-1,
    [string]$LaunchPath, [switch]$Authorized
)

$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/lib/client-qa-journal.ps1"
. "$PSScriptRoot/lib/client-qa-capture.ps1"
. "$PSScriptRoot/lib/client-qa-report.ps1"
Import-Module "$PSScriptRoot/lib/ClientQaCoverage.psm1"
if ($Action -eq 'Plan') { return Get-ClientQaPlan }

function Read-Context {
    $d = Read-Data $InputFile
    if ($d.build -isnot [string] -or $d.build -notmatch '\A[0-9a-f]{40}\z' -or
        $d.client -isnot [string] -or $d.client -notmatch '\A[0-9]+(\.[0-9]+){2,3}\z' -or
        $d.resource -isnot [string] -or $d.resource -notmatch '\A\d{2,4}(-\d\d){5}-\d+\z' -or
        $d.package -isnot [string] -or $d.package -notmatch '\A[0-9a-f]{64}\z') { throw '构建、客户端、资源版本或内容包摘要无效。' }
    $native=$null
    if ($Authorized -or $LaunchPath) {
        if (!$Authorized -or !$LaunchPath) { throw '实机模式要求 -Authorized 及 -LaunchPath。' }
        $native=(Get-NativeContext $LaunchPath).identity
    }
    [ordered]@{
        schema=1; runId=[guid]::NewGuid().ToString('N'); mode=($native ? 'native' : 'fixture')
        declared=[ordered]@{build=$d.build;client=$d.client;resource=$d.resource;package=$d.package}
        native=$native; planSha256=Get-Digest (Convert-JsonLine $plan)
        caseVersion=$plan.version; catalogSha256=$plan.catalogSha256
        contractsSha256=$plan.contractsSha256; indexSha256=$plan.indexSha256
    }
}

function Get-UnmetDependencies($Case) {
    if (!$Case.dependsOn.Count) { return }
    # 迟报可撤销更早的结论。用与报告相同的顺序传播，不能只检查最近的直接父项。
    $current=Get-ClientQaCoverage -Plan $plan -Evidence @(Get-Evidence $attempts)
    foreach ($dep in $Case.dependsOn) {
        if ($current.cases.Where({ $_.id -eq $dep },'First')[0].status -ne 'pass') { 'dependency.'+$dep }
    }
}

function Start-Attempt {
    if (!$cases.ContainsKey($CaseId) -or $cases[$CaseId].id -cne $CaseId) { throw '用例不存在。' }
    $case=$cases[$CaseId]
    $spec=New-Spec $case (Read-Data $InputFile)
    $reason=@(
        Get-UnmetDependencies $case
        foreach ($other in $attempts.Values) {
            if ($other.state -notin 'ready','quarantine','armed') { continue }
            if ($other.id -eq $CaseId -or $other.state -eq 'armed' -or $cases[$other.id].group -eq $case.group -or
                @($case.routes | Where-Object { $_ -in $cases[$other.id].routes }).Count) { 'pending.'+$other.id }
        }
    )
    $new=[ordered]@{
        attemptId=[guid]::NewGuid().ToString('N'); id=$CaseId; spec=$spec; findings=$reason
        result=($reason.Count ? 'blocked' : 'ready')
    }
    Add-Entry ($reason.Count ? 'blocked' : 'begin') $new
}

function Read-Facts($Data, $Row) {
    foreach ($side in 'business','ui') {
        if (!$Data.Contains($side)) { 'capture.missing.'+$side; continue }
        try { $record[$side]=@(Convert-Facts $Data[$side]) }
        catch { 'capture.invalid.'+$side; continue }
        $expected=$Row[$side].expected
        $actual=$record[$side]
        if ($actual.Count -ne $expected.Count) { 'capture.length.'+$side }
        for ($i=0; $i -lt [math]::Min($expected.Count,$actual.Count); $i++) {
            if ((Convert-JsonLine $actual[$i]) -cne (Convert-JsonLine $expected[$i])) { "$side.mismatch.$i" }
        }
    }
}

function Save-Observation {
    if ($attempt.state -ne 'armed') { throw '没有待回读步骤；禁止重做操作。' }
    $record.routes=@()
    $record.unknownRouteHashes=@()
    $record.window=$null
    $start=$ledger.events[$attempt.events[-1]-1].utc
    $record.operatorWindowMs=[math]::Round(([datetime]::UtcNow-[datetimeoffset]::Parse($start).UtcDateTime).TotalMilliseconds)
    $record.outcome='uncertain'
    $data=@{}
    $problems=@(
        try {
            $data=Read-Data $InputFile
            if ($data['outcome'] -is [string] -and $data['outcome'] -cin 'completed','uncertain','denied','aborted') {
                $record.outcome=$data.outcome
            }
        } catch { 'capture.invalid-input' }
        if ($record.operatorWindowMs -lt 0) { 'capture.clock' }
        if ($record.outcome -ne 'completed') { 'outcome.'+$record.outcome }
        Read-Facts $data $row
        try { $record.window=Get-Window $attempt.baseline $data }
        catch { 'capture.unavailable' }
        Compare-Window $attempt.baseline $record.window $row.routes $record
    )
    $record.findings=$problems
    $record.result = if ($record.outcome -ne 'completed' -or @($problems | Where-Object { $_ -match '^(capture|network)\.' }).Count) {
        'quarantine'
    } elseif ($problems.Count) { 'failed' }
    elseif ($Step+1 -lt $attempt.spec.steps.Count) { 'ready' }
    else { 'complete' }
    Add-Entry 'observe' $record
}

function Invoke-Step {
    if (!$attempts.Contains($AttemptId)) { throw '找不到尝试。' }
    $attempt=$attempts[$AttemptId]
    $record=[ordered]@{ attemptId=$attempt.attemptId; step=$attempt.next; findings=@() }
    if ($Action -eq 'Abort') {
        if ($attempt.state -notin 'ready','armed') { throw '当前状态不能再次中断。' }
        $record.result=($attempt.state -eq 'armed' ? 'quarantine' : 'aborted')
        $record.findings=@('outcome.aborted')
        return Add-Entry 'abort' $record
    }
    if ($Action -eq 'Supplement') {
        if ($attempt.state -eq 'armed') { throw '先回读当前操作再补记。' }
        if ($Step -lt 0 -or $Step -ge $attempt.next) { throw '补记必须指向已观察的步骤。' }
        $extra=Read-Data $InputFile
        if ($extra.incident -isnot [string] -or $extra.incident -cnotin 'unity','ui','business','network' -or
            $extra.ref -isnot [string] -or [string]::IsNullOrWhiteSpace($extra.ref)) { throw '缺少补记类型或证据索引。' }
        $record.step=$Step
        $record.refSha256=Get-Digest $extra.ref
        $record.findings=@('late.'+$extra.incident)
        $record.result='review'
        return Add-Entry 'supplement' $record
    }
    if ($Action -eq 'Resolve') {
        if ($attempt.state -notin 'armed','quarantine') { throw '没有待核对的操作。' }
        $data=Read-Data $InputFile
        $last=@($attempt.events | Where-Object { $ledger.events[$_-1].kind -eq 'arm' })
        $record.step=$ledger.events[$last[-1]-1].data.step
        $record.findings=@(Read-Facts $data $attempt.spec.steps[$record.step])
        if (@($record.findings | Where-Object { $_ -like 'capture.*' }).Count) { throw '解除隔离必须同时核对完整业务与页面。' }
        $record.result='resolved'
        return Add-Entry 'resolve' $record
    }
    if ($Step -ne $attempt.next -or $Step -ge $attempt.spec.steps.Count) { throw '步骤序号过期或缺失；禁止重放。' }
    $row=$attempt.spec.steps[$Step]
    if ($Action -eq 'Observe') { return Save-Observation }
    if (@(Get-UnmetDependencies $cases[$attempt.id]).Count) { throw '依赖结论已改变，请中断并复核。' }
    if ($attempt.state -ne 'ready' -or @($attempt.findings | Where-Object { $_.problem -like 'late.*' }).Count -or @($attempts.Values | Where-Object { $_.state -eq 'armed' }).Count) {
        throw '已有操作待回读，或本次尝试已结束。'
    }
    $data=Read-Data $InputFile
    $record.before=@(Convert-Facts $data.before)
    try {
        $record.baseline=Get-Window $null $data
        foreach ($e in $ledger.events) {
            if ($e.kind -ne 'observe' -or !$e.data.window) { continue }
            $old=$e.data.window
            $now=$record.baseline
            if ($old.pid -eq $now.pid -and $old.start -eq $now.start -and ($old.net -gt $now.net -or $old.unity -gt $now.unity)) {
                throw '同一进程采集游标回退。'
            }
        }
        $record.result='armed'
    } catch {
        $record.findings=@('capture.baseline')
        $record.result='aborted'
        return Add-Entry 'abort' $record
    }
    Add-Entry 'arm' $record
}

$Root=Get-LocalPath $Root
if ($LaunchPath) { Import-Module "$PSScriptRoot/lib/ClientRuntimeAudit.psm1" }
if ($Action -eq 'New') {
    if ([IO.Directory]::Exists($Root)) { throw '目录已存在。请用新目录，或 Verify/Report 恢复旧轮。' }
    $plan=Get-ClientQaPlan
    $context=Read-Context
    $null=[IO.Directory]::CreateDirectory($Root)
}
$mode=($Action -eq 'New' ? 'CreateNew' : 'Open')
$lockPath=Get-LocalPath (Join-Path $Root 'writer.lock')
$lock=[IO.File]::Open($lockPath,$mode,'ReadWrite','None')
try {
    if ($Action -eq 'New') {
        $ledger=[pscustomobject]@{
            dir=$Root; events=[Collections.Generic.List[object]]::new()
            manifest=[Collections.Generic.List[string]]::new(); prev='0'*64
        }
        $null=Add-Entry 'new' ([ordered]@{context=$context; plan=$plan})
        return [pscustomobject]$context
    }
    $ledger=Read-Ledger $Root
    $context=$ledger.events[0].data.context
    $plan=$ledger.events[0].data.plan
    if ($context.schema -ne 1 -or $context.planSha256 -cne (Get-Digest (Convert-JsonLine $plan))) { throw '快照或版本不符。' }
    if ($context.mode -eq 'fixture' -and ($LaunchPath -or $Authorized)) { throw '合成轮禁止实机参数。' }
    $cases=@{}
    foreach ($case in $plan.cases) { $cases[$case.id]=$case }
    $inventory=[Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
    foreach ($item in $plan.inventory) { if ($item.scope -eq 'game') { $inventory.Add($item.route,$item.expectedStatus) } }
    $attempts=Get-Attempts $ledger
    switch ($Action) {
        'Begin' { Start-Attempt }
        'Report' { New-Report $attempts }
        'Verify' {
            foreach ($path in [IO.Directory]::GetFiles($Root,'report.*.json')) {
                $hash=(Get-FileHash -LiteralPath (Get-LocalPath $path)).Hash
                if ([IO.Path]::GetFileName($path) -cne "report.$hash.json") { throw '报告被改动。' }
            }
            [pscustomobject]@{
                runId=$context.runId; mode=$context.mode; head=$ledger.prev; events=$ledger.events.Count
                uncommitted=@([IO.Directory]::GetFiles($Root,'*.part')).Count
                attempts=@($attempts.Values | Select-Object -Property @{n='attemptId';e={ $_.attemptId }},@{n='id';e={ $_.id }},
                    @{n='state';e={ $_.state }},@{n='next';e={ $_.next }},@{n='status';e={ $_.status }})
            }
        }
        default { Invoke-Step }
    }
} finally { $lock.Dispose() }
