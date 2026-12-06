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
                for ($i=0; $i -lt [Math]::Min(12, @($slot.Value.slots).Count); $i++) {
                    $member = $slot.Value.slots[$i]
                    $id = if ($member -and $member.charInstId -gt 0 -and $chars) {
                        $record = $chars.PSObject.Properties[[string]$member.charInstId]
                        if ($record) { $record.Value.charId }
                    }
                    $members.Add($id)
                }
                [ordered]@{id=$slot.Name;name=$slot.Value.name;members=$members.ToArray()}
            }
        )
    }
    $operators = @(
        if ($chars) {
            foreach ($row in ($chars.PSObject.Properties | Select-Object -First 600)) {
                if ($row.Value.charId) {
                    [ordered]@{id=$row.Value.charId;level=$row.Value.level;phase=$row.Value.evolvePhase}
                }
            }
        }
    )
    [ordered]@{
        found=$true; source='live'; uid='1'; name=$status.nickName; level=$status.level;
        gold=$status.gold; orundum=$status.diamondShard; ap=$status.ap; stage=$status.mainStageProgress;
        operatorCount=if ($null -ne $chars) {@($chars.PSObject.Properties).Count} else {$null};
        exp=$status.exp; maxAp=$status.maxAp; socialPoint=$status.socialPoint; recruitLicense=$status.recruitLicense;
        operators=$operators; items=$items; squads=$squads
    } | ConvertTo-Json -Compress -Depth 5
} finally { $session.Client.Dispose() }
