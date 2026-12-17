#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('backup-preview','backup-create','backup-restore','backup-delete','import-preview','import-create','import-replace')][string]$Kind,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string]$Key,
    [string]$BackupId,
    [string]$Guard,
    [string]$SaveFile,
    [string]$SourceHash,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{64}\z')][string]$PackageHash,
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')

$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    Assert-DesktopSavePackage $session $PackageHash
    if ($Kind.StartsWith('import-')) {
        . (Join-Path $PSScriptRoot '../lib/desktop/volume.ps1')
        if (-not (Test-DesktopLocalVolume $SaveFile)) { throw '请选择本机磁盘上的存档 JSON。' }
        $file = Get-Item -LiteralPath $SaveFile
        if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.Length -lt 1 -or $file.Length -gt 8MB) {
            throw '请选择本机不超过 8 MiB 的存档 JSON。'
        }
        $saveBytes = [IO.File]::ReadAllBytes($file.FullName)
        if ($saveBytes.Length -lt 1 -or $saveBytes.Length -gt 8MB) { throw '存档已改动，请重新选择。' }
        $saveSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($saveBytes)).ToLowerInvariant()
        if ($Kind -ne 'import-preview') {
            if ($SourceHash -cnotmatch '^[0-9a-f]{64}$' -or $SourceHash -cne $saveSha) { throw '源存档已改变，请重新预览。' }
            if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先退出游戏再导入。' }
        }
        if ($Kind -eq 'import-replace') {
            $backupId = [guid]::NewGuid().ToString('N')
            try {
                $backup = Invoke-DesktopManageRequest $session "players/$Key/backups" -StrictEnvelope -Payload @{
                    action='create'; id=$backupId; label='桌面覆盖前备份'
                }
                if ($backup.backup.id -cne $backupId -or $backup.alreadyCreated -isnot [bool] -or $backup.alreadyCreated) {
                    throw '未确认生成新的备份。'
                }
            } catch { throw "未覆盖。请刷新核对覆盖前备份 $backupId：$($_.Exception.Message)" }
            if (-not (Test-DesktopListener $ManagePort $ServiceId) -or (Get-Process Arknights -ErrorAction SilentlyContinue)) {
                throw "已创建备份 $backupId，但客户端或服务状态已变化，未覆盖。"
            }
        }
        $route = "players/$Key/import-save?mode=$($Kind.Substring(7))"
        try {
            $data = Invoke-DesktopManageRequest $session $route -SaveBytes $saveBytes -StrictEnvelope
        } catch {
            if ($Kind -eq 'import-replace') { throw "已创建覆盖前备份 $backupId，未收到导入成功回执。$($_.Exception.Message)" }
            throw
        }
        if ($data.uid -cne $Key -or $data.applied -isnot [bool] -or $data.applied -ne ($Kind -ne 'import-preview') -or
            $data.existed -isnot [bool] -or ($Kind -ne 'import-preview' -and $data.existed -ne ($Kind -eq 'import-replace'))) {
            if ($Kind -eq 'import-replace') { throw "已创建覆盖前备份 $backupId，导入回执不符，请刷新核对。" }
            throw '导入回执与目标不符，请刷新核对。'
        }
        if ($Kind -eq 'import-preview') { $data | Add-Member -NotePropertyName sourceHash -NotePropertyValue $saveSha }
        if ($Kind -eq 'import-replace') { $data | Add-Member -NotePropertyName rescueId -NotePropertyValue $backupId }
    } else {
        if ($BackupId -cnotmatch '^[0-9a-f]{32}$') { throw '备份 ID 无效。' }
        if ($Kind -eq 'backup-restore' -and (Get-Process Arknights -ErrorAction SilentlyContinue)) {
            throw '请先退出游戏再恢复存档。'
        }
        $payload = @{action=$Kind.Substring(7);id=$BackupId}
        if ($Kind -eq 'backup-create') { $payload.label='桌面手动备份' }
        if ($Kind -eq 'backup-restore') {
            if ($Guard -cnotmatch '^[0-9a-f]{64}$') { throw '缺少有效的恢复预览。' }
            $payload.guard=$Guard
        }
        $data = Invoke-DesktopManageRequest $session "players/$Key/backups" -Payload $payload -StrictEnvelope
        if ($Kind -ne 'backup-preview') {
            if ($data.PSObject.Properties['uid']) {
                if ($data.uid -cne $Key) { throw '备份回执与目标不符，请刷新核对。' }
            } else {
                $data | Add-Member -NotePropertyName uid -NotePropertyValue $Key
            }
        }
    }
    if ($Kind -notlike '*-preview') {
        $data | Add-Member -NotePropertyName checkedPackage -NotePropertyValue $PackageHash
        $data | Add-Member -NotePropertyName saveAction -NotePropertyValue $Kind
        try {
            $list = Invoke-DesktopManageRequest $session "players/$Key/backups"
            $data | Add-Member -NotePropertyName backupList -NotePropertyValue $list
        } catch {
            [Console]::Error.WriteLine('存档操作已完成，暂时无法刷新备份列表。')
        }
    }
    ConvertTo-Json -InputObject $data -Depth 40
} finally { $session.Client.Dispose() }
