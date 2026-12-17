#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [ValidatePattern('^journey(Inbox[0-9]{1,6}|Gate[A-Za-z0-9_~-]{1,53}|Shop(?:[0-9]{1,6}_[A-Za-z0-9_-]{1,42})?|Target[0-9]{1,19})$')][string]$Journey,
    [ValidatePattern('\A[0-9a-f]{16}\z')][string]$TraceId
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
# The process can be visible just before its management listener is ready.
$session = $null
for ($attempt = 0; $attempt -lt 4; $attempt++) {
    try { $session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId; break }
    catch {
        if ($attempt -eq 3 -or $_.Exception.Message -cne '本窗口启动的服务尚未就绪，不会查询其他实例。') { throw }
        Start-Sleep -Milliseconds 200
    }
}
try {
    if ($Journey) {
        $view = Invoke-DesktopManageRequest $session "players/1/partitions/$Journey"
        if ($view.uid -cne '1' -or $view.key -cne $Journey -or $null -eq $view.json) { throw '玩家详情与当前存档不符。' }
        $view.json | ConvertTo-Json -Compress -Depth 32
        return
    }
    $trace = if ($TraceId -cmatch '\A[0-9a-f]{16}\z') {
        @{version=1;id=$TraceId;httpWallUs=$null;desktopJsonUs=$null;projectionUs=$null;partitions=@{}}
    }
    $readStarted = if ($null -ne $trace) { [Diagnostics.Stopwatch]::GetTimestamp() }
    try {
        $row = Invoke-DesktopManageRequest $session 'players/1/partitions/status' -SaveTiming $trace
        if ($row.uid -cne '1' -or $row.key -cne 'status' -or $null -eq $row.json) {
            throw '玩家状态未返回或与当前存档不符，请刷新核对。'
        }
        $status = $row.json
    }
    catch {
        if ($_.Exception.Message -cne '管理查询失败：HTTP 404') { throw }
        $missing = @{found=$false;source='live'}
        if ($null -ne $trace) {
            $trace.httpWallUs = Get-DesktopReadMicros $readStarted
            $missing['readTrace'] = $trace
        }
        $missing | ConvertTo-Json -Compress
        return
    }
    $parts = Invoke-DesktopManageReads $session @('troop','inventory','buildingOverview','rlv2Overview','shop','replayIndex','gachaHistory','strongholdOverview') -SaveTiming $trace
    # Keep the eight-request parallel ceiling. Old servers may not have this optional view.
    $journeyData = (Invoke-DesktopManageReads $session @('journeyOverview') -SaveTiming $trace)['journeyOverview']
    $projectionStarted = if ($null -ne $trace) {
        $trace.httpWallUs = Get-DesktopReadMicros $readStarted
        [Diagnostics.Stopwatch]::GetTimestamp()
    }
    $stronghold = $parts['strongholdOverview']
    $troop = $parts['troop']
    $chars = $troop.chars
    $inventory = $parts['inventory']
    $items = if ($null -ne $inventory) {
        ,@(
            $inventory.PSObject.Properties | Where-Object { $_.Value -is [ValueType] -and [long]$_.Value -gt 0 } |
                Select-Object -First 4096 | ForEach-Object { [ordered]@{id=$_.Name;count=$_.Value} }
        )
    }
    $squads = if ($null -ne $troop) {
        ,@(
            $troop.squads.PSObject.Properties | Select-Object -First 32 | ForEach-Object {
                $slot = $_
                $members = [Collections.Generic.List[object]]::new()
                $memberInstances = [Collections.Generic.List[object]]::new()
                $editableSquad = $slot.Value.slots -is [array] -and $slot.Value.slots.Count -le 12
                for ($i=0; $i -lt [Math]::Min(12, @($slot.Value.slots).Count); $i++) {
                    $member = $slot.Value.slots[$i]
                    $id = if ($member -and $member.charInstId -gt 0 -and $chars) {
                        $record = $chars.PSObject.Properties[[string]$member.charInstId]
                        if ($record) { $record.Value.charId }
                    }
                    $members.Add($id)
                    $instance = $null
                    [ulong]$number = 0
                    if ($null -ne $member) {
                        if (($member.charInstId -is [long] -or $member.charInstId -is [int]) -and
                            [ulong]::TryParse([string]$member.charInstId, [ref]$number) -and $number -gt 0 -and $number -le [int]::MaxValue) {
                            $instance = $number
                        } else {
                            $editableSquad = $false
                        }
                    }
                    $memberInstances.Add($instance)
                }
                [ordered]@{id=$slot.Name;name=$slot.Value.name;members=$members.ToArray();
                    memberInstances=if ($editableSquad) { ,$memberInstances.ToArray() } else { $null }}
            }
        )
    }
    $operators = @(
        if ($chars) {
            foreach ($row in ($chars.PSObject.Properties | Select-Object -First 600)) {
                if ($row.Value.charId) {
                    [ulong]$instance = 0
                    $instanceId = if ([ulong]::TryParse($row.Name, [ref]$instance) -and $instance -gt 0) { $instance } else { $row.Value.instId }
                    $profile = $row.Value
                    if ($row.Value.currentTmpl -and $row.Value.tmpl) {
                        $form = $row.Value.tmpl.PSObject.Properties[[string]$row.Value.currentTmpl]
                        if ($form) { $profile = $form.Value }
                    }
                    $equipId = $profile.currentEquip ?? $row.Value.currentEquip
                    $modules = $profile.equip ?? $row.Value.equip
                    $equipped = if ($equipId -and $modules) { $modules.PSObject.Properties[[string]$equipId].Value }
                    $skills = @(($profile.skills ?? $row.Value.skills) | Where-Object {$_.skillId} | ForEach-Object {
                        [ordered]@{id=$_.skillId; unlock=if ($null -ne $_.unlock) { [int]$_.unlock -eq 1 } else { $null }; specializeLevel=$_.specializeLevel}
                    })
                    [ordered]@{id=$row.Value.charId;level=$row.Value.level;phase=$row.Value.evolvePhase;
                        instanceId=$instanceId; gainTime=$row.Value.gainTime; favorPoint=$row.Value.favorPoint;
                        potential=$row.Value.potentialRank; skillLevel=$row.Value.mainSkillLvl;
                        defaultSkillIndex=($profile.defaultSkillIndex ?? $row.Value.defaultSkillIndex);
                        currentEquip=$equipId; equipLevel=$equipped.level;
                        equipLocked=if ($null -ne $equipped.locked) { [int]$equipped.locked -ne 0 } else { $null };
                        exp=$row.Value.exp; currentTmpl=$row.Value.currentTmpl; skills=$skills; skin=($profile.skin ?? $row.Value.skin)}
                }
            }
        }
    )
    $building = $parts['buildingOverview']
    $rogue = $parts['rlv2Overview']
    $shopStatus = $parts['shop']
    $savedReplays = if ($parts.ContainsKey('replayIndex')) { ,@($parts['replayIndex']) }
    $drawHistory = if ($parts.ContainsKey('gachaHistory')) { ,@($parts['gachaHistory']) }
    $overview = [ordered]@{
        found=$true; journey=$journeyData; source='live'; uid='1'; name=$status.nickName; level=$status.level;
        gold=$status.gold; orundum=$status.diamondShard; ap=$status.ap; stage=$status.mainStageProgress;
        operatorCount=if ($null -ne $chars) {@($chars.PSObject.Properties).Count} else {$null};
        exp=$status.exp; maxAp=$status.maxAp; socialPoint=$status.socialPoint; recruitLicense=$status.recruitLicense;
        operators=$operators; items=$items; squads=$squads; drawHistory=$drawHistory; replays=$savedReplays; shopStatus=$shopStatus; rogue=$rogue; building=$building; stronghold=$stronghold
    }
    if ($null -ne $trace) {
        $trace.projectionUs = Get-DesktopReadMicros $projectionStarted
        $overview['readTrace'] = $trace
    }
    $overview | ConvertTo-Json -Compress -Depth 40
} finally { $session.Client.Dispose() }
