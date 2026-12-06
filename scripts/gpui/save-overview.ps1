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
    $chars = $null
    try { $chars = (Invoke-DesktopManageRequest $session 'players/1/partitions/troop').json.chars }
    catch { [Console]::Error.WriteLine('未能读取实时干员列表；可停服后查看快照。') }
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
        operators=$operators
    } | ConvertTo-Json -Compress -Depth 5
} finally { $session.Client.Dispose() }
