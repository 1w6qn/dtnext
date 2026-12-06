#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    try { $status = (Invoke-DesktopManageRequest $session 'players/1/partitions/status').json }
    catch {
        if ($_.Exception.Message -cne '管理查询失败：HTTP 404') { throw }
        @{found=$false;source='live'} | ConvertTo-Json -Compress
        return
    }
    $troop = $null
    try { $troop = (Invoke-DesktopManageRequest $session 'players/1/partitions/troop').json }
    catch { [Console]::Error.WriteLine('未能读取实时干员列表；可停服后查看快照。') }
    $chars = $troop.chars
    $inventory = $null
    try { $inventory = (Invoke-DesktopManageRequest $session 'players/1/partitions/inventory').json }
    catch { [Console]::Error.WriteLine('未能读取实时仓库；可停服后查看快照。') }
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
                for ($i=0; $i -lt [Math]::Min(12, @($slot.Value.slots).Count); $i++) {
                    $member = $slot.Value.slots[$i]
                    $id = if ($member -and $member.charInstId -gt 0 -and $chars) {
                        $record = $chars.PSObject.Properties[[string]$member.charInstId]
                        if ($record) { $record.Value.charId }
                    }
                    $members.Add($id)
                    $instance = $null
                    [ulong]$number = 0
                    if ($member -and [ulong]::TryParse([string]$member.charInstId, [ref]$number) -and $number -gt 0) { $instance = $number }
                    $memberInstances.Add($instance)
                }
                [ordered]@{id=$slot.Name;name=$slot.Value.name;members=$members.ToArray();memberInstances=$memberInstances.ToArray()}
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
                    $skills = @(($profile.skills ?? $row.Value.skills) | Where-Object {$_.skillId} | ForEach-Object {
                        [ordered]@{id=$_.skillId; unlock=if ($null -ne $_.unlock) { [int]$_.unlock -eq 1 } else { $null }; specializeLevel=$_.specializeLevel}
                    })
                    [ordered]@{id=$row.Value.charId;level=$row.Value.level;phase=$row.Value.evolvePhase;
                        instanceId=$instanceId; gainTime=$row.Value.gainTime; favorPoint=$row.Value.favorPoint;
                        potential=$row.Value.potentialRank; skillLevel=$row.Value.mainSkillLvl;
                        exp=$row.Value.exp; currentTmpl=$row.Value.currentTmpl; skills=$skills; currentEquip=($profile.currentEquip ?? $row.Value.currentEquip); skin=($profile.skin ?? $row.Value.skin)}
                }
            }
        }
    )
    $building = $null
    try { $building = (Invoke-DesktopManageRequest $session 'players/1/partitions/buildingOverview').json }
    catch { [Console]::Error.WriteLine('未能读取实时基建状态。') }
    $rogue = $null
    try { $rogue = (Invoke-DesktopManageRequest $session 'players/1/partitions/rlv2Overview').json }
    catch { [Console]::Error.WriteLine('未能读取实时集成战略状态。') }
    $shopStatus = $null
    try { $shopStatus = (Invoke-DesktopManageRequest $session 'players/1/partitions/shop').json }
    catch { [Console]::Error.WriteLine('未能读取实时商店状态。') }
    $savedReplays = $null
    try {
        $reply = Invoke-DesktopManageRequest $session 'players/1/partitions/replayIndex'
        $savedReplays = @($reply.json | Where-Object { $null -ne $_ })
    } catch { [Console]::Error.WriteLine('未能读取实时录像索引。') }
    $drawHistory = $null
    try {
        $historyReply = Invoke-DesktopManageRequest $session 'players/1/partitions/gachaHistory'
        $drawHistory = @($historyReply.json | Where-Object { $null -ne $_ })
    } catch { [Console]::Error.WriteLine('未能读取实时寻访记录。') }
    [ordered]@{
        found=$true; source='live'; uid='1'; name=$status.nickName; level=$status.level;
        gold=$status.gold; orundum=$status.diamondShard; ap=$status.ap; stage=$status.mainStageProgress;
        operatorCount=if ($null -ne $chars) {@($chars.PSObject.Properties).Count} else {$null};
        exp=$status.exp; maxAp=$status.maxAp; socialPoint=$status.socialPoint; recruitLicense=$status.recruitLicense;
        operators=$operators; items=$items; squads=$squads; drawHistory=$drawHistory; replays=$savedReplays; shopStatus=$shopStatus; rogue=$rogue; building=$building
    } | ConvertTo-Json -Compress -Depth 8
} finally { $session.Client.Dispose() }
