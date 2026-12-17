#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{64}\z')][string]$PackageHash,
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [Parameter(Mandatory)][string]$RequestJson
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$request = ConvertFrom-Json -AsHashtable -InputObject $RequestJson
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    Assert-DesktopSavePackage $session $PackageHash
    $saved = $false; $view = $null; $notice = $null
    try {
        $reply = Invoke-DesktopManageRequest $session 'players/1/building/rooms' -Payload $request -StrictEnvelope
        $saved = $reply -is [pscustomobject] -and $reply.id -is [string] -and $reply.id -ceq $request.slot
    } catch {
        $notice = switch ($_.Exception.Message) {
            '管理查询失败：HTTP 400' { '当前房间不支持此操作。' }
            '管理查询失败：HTTP 403' { '本机服务不允许写入当前存档。' }
            '管理查询失败：HTTP 409' { '操作未生效。请核对房间状态、前置条件、建材、电力、进驻及待收取产物。' }
            default { '没有收到写入确认，请先刷新核对再重试。' }
        }
    }
    try {
        $row = Invoke-DesktopManageRequest $session 'players/1/partitions/buildingOverview'
        if ($row.uid -ceq '1' -and $row.key -ceq 'buildingOverview') { $view = $row.json }
    } catch {}
    [ordered]@{serviceId=$ServiceId;packageHash=$PackageHash;saved=$saved;building=$view;notice=$notice} | ConvertTo-Json -Depth 12 -Compress
} finally { $session.Client.Dispose() }
