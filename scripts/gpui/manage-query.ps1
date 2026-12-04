#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('overview','shards','config','activities','pools','items','capture','players','player','player-status','stronghold','stronghold-room','stronghold-player','backups')][string]$Kind,
    [string]$Key,
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')

$route = @{
    overview='overview'; shards='shards'; config='config'
    activities='catalog/activities?limit=40'; pools='catalog/pools?limit=40'
    items='catalog/items?limit=40'; capture='capture?limit=30'
    players='players?limit=50'; backups='players/'; player='players/'; 'player-status'='players/'
    stronghold='stronghold/rooms?limit=20'
    'stronghold-room'='stronghold/rooms/'
    'stronghold-player'='stronghold/players/'
}[$Kind]
if ($Kind -in 'player','player-status','backups','stronghold-room','stronghold-player') {
    $max = if ($Kind -in 'player','player-status','backups') { 64 } else { 80 }
    if ($Key -cnotmatch "^[A-Za-z0-9_-]{1,$max}$") { throw '请输入有效的房间号或 UID。' }
    $route += $Key
    if ($Kind -eq 'backups') { $route += '/backups' }
    if ($Kind -eq 'player-status') { $route += '/partitions/status' }
} elseif ($Kind -eq 'stronghold' -and $Key) {
    if ($Key -cnotmatch '^[A-Za-z0-9_-]{1,80}$') { throw '分页游标无效。' }
    $route += '&after=' + $Key
} elseif ($Key) {
    throw '当前查询不使用标识参数。'
}

$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $data = Invoke-DesktopManageRequest $session $route
    if ($Kind -eq 'backups') {
        $data | Add-Member -NotePropertyName nextId -NotePropertyValue ([guid]::NewGuid().ToString('N'))
    }
    ConvertTo-Json -InputObject $data -Depth 40
} finally { $session.Client.Dispose() }
