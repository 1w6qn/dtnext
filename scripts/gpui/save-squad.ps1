#requires -Version 7.0
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]{1,10}$')][string]$SquadId,
    [Parameter(Mandatory)][string]$RequestJson
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $payload = ConvertFrom-Json -InputObject $RequestJson -AsHashtable
    $receipt = Invoke-DesktopManageRequest $session ("players/1/squads/" + $SquadId) -Payload $payload
    $receipt | ConvertTo-Json -Compress -Depth 10
} catch {
    if ($_.Exception.Message -ceq '管理查询失败：HTTP 409') { throw '游戏里的编队已变化。请刷新存档，再重新选人。' }
    throw
} finally { $session.Client.Dispose() }
