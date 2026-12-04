#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('backup-preview','backup-create','backup-restore','backup-delete','import-preview','import-create','import-replace')][string]$Kind,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string]$Key,
    [string]$BackupId,
    [string]$Guard,
    [string]$SaveFile,
    [string]$SourceHash,
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')

$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    if ($Kind.StartsWith('import-')) {
        $file = Get-Item -LiteralPath $SaveFile
        if ($file.PSIsContainer -or $file.FullName -notmatch '^[D-Zd-z]:[\\/]' -or $file.Length -lt 1 -or $file.Length -gt 8MB) {
            throw '请选择非 C 盘不超过 8 MiB 的存档 JSON。'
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
                $null = Invoke-DesktopManageRequest $session "players/$Key/backups" -Payload @{
                    action='create'; id=$backupId; label='桌面覆盖前备份'
                }
            } catch { throw "覆盖前备份失败，没有覆盖：$($_.Exception.Message)" }
            if (-not (Test-DesktopListener $ManagePort $ServiceId) -or (Get-Process Arknights -ErrorAction SilentlyContinue)) {
                throw "已创建备份 $backupId，但客户端或服务状态已变化，未覆盖。"
            }
        }
        $route = "players/$Key/import-save?mode=$($Kind.Substring(7))"
        $data = Invoke-DesktopManageRequest $session $route -SaveBytes $saveBytes
        if ($Kind -eq 'import-preview') { $data | Add-Member -NotePropertyName sourceHash -NotePropertyValue $saveSha }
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
        $data = Invoke-DesktopManageRequest $session "players/$Key/backups" -Payload $payload
    }
    ConvertTo-Json -InputObject $data -Depth 40
} finally { $session.Client.Dispose() }
