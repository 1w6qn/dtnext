#requires -Version 7.0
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
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    Assert-DesktopSavePackage $session $PackageHash
    $path = 'players/1/stronghold/save'
    $payload = ConvertFrom-Json -InputObject $RequestJson -AsHashtable
    $saved = $false
    $view = $null
    try {
        $view = Invoke-DesktopManageRequest $session $path -Payload $payload -StrictEnvelope
        $saved = $view -is [pscustomobject] -and $view.saved -is [bool] -and $view.saved -and $view.uid -is [string] -and $view.uid -ceq '1'
        $notice = if ($saved) { '卫戍协议存档已保存。返回玩法首页重新读取。' } else { '未收到保存确认，请先刷新核对。' }
    } catch {
        $notice = switch ($_.Exception.Message) {
            '管理查询失败：HTTP 400' { '字段或数值无效，没有写入。' }
            '管理查询失败：HTTP 403' { '当前服务不允许写入存档。' }
            '管理查询失败：HTTP 409' { '赛季或原值已变化，或仍有未结束的对局。请刷新后再试。' }
            default { '未收到保存确认，请先刷新核对。' }
        }
        try { $view = Invoke-DesktopManageRequest $session $path } catch {}
    }
    [ordered]@{serviceId=$ServiceId;packageHash=$PackageHash;saved=$saved;notice=$notice;stronghold=$view} | ConvertTo-Json -Compress -Depth 10
} finally { $session.Client.Dispose() }
