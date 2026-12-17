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

# 与存档页共用当前窗口绑定的只读会话，仅返回基建投影。
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $row = Invoke-DesktopManageRequest $session 'players/1/partitions/basePlanSnapshot' -StrictEnvelope
    if ($row.uid -cne '1' -or $row.key -cne 'basePlanSnapshot' -or $null -eq $row.json) {
        throw '返回的基建快照与当前存档不符。'
    }
    $row.json | ConvertTo-Json -Compress -Depth 3
} catch {
    if ($_.Exception.Message -ceq '管理查询失败：HTTP 404') { exit 3 }
    throw
} finally { $session.Client.Dispose() }
