#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('client','overview','shards','config','activities','pools','items','capture','players','player','stronghold','stronghold-room','stronghold-player','backups','backup-preview','backup-create','backup-restore','backup-delete','player-status','import-preview','import-create','import-replace')][string]$Kind,
    [string]$GameDir,
    [string]$Key,
    [string]$BackupId,
    [string]$Guard,
    [string]$SaveFile,
    [string]$SourceHash,
    [int]$ServiceId,
    [int]$ManagePort,
    [string]$ServiceWork
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/DesktopGui.ps1')
if ($Kind -eq 'client') {
    . (Join-Path $PSScriptRoot 'lib/DesktopClient.ps1')
    $install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
    if ($GameDir) {
        $path = Get-DesktopArknightsDirectory $GameDir
        if (-not $path) { throw '路径不完整、位于 C 盘或没有通过签名检查。' }
        $source = '手动选择'
    } else {
        $found = Find-DesktopArknights $install
        $path = $found.Path
        $source = $found.Source
        if (-not $path) {
            [ordered]@{ found=$false; candidates=$found.Candidates; message='未唯一识别游戏；请选择目录。' } | ConvertTo-Json
            return
        }
    }
    $version = Get-DesktopClientVersion $path
    $bridge = @(Get-DesktopBridgeInventory $path $install $repo)
    $plugins = $null
    $pluginMessage = $null
    try {
        $p = Get-DesktopPluginConfig $path
        $plugins = @($p.Doc.plugins.GetEnumerator() | Sort-Object Key | ForEach-Object {
            $enabled = if ($_.Value -is [bool]) { $_.Value }
                elseif ($_.Value -is [System.Collections.IDictionary]) { $_.Value.enabled }
            [ordered]@{ id=$_.Key; enabled=$enabled }
        })
    } catch { $pluginMessage = $_.Exception.Message }
    [ordered]@{ found=$true; path=$path; version=$version; source=$source; bridge=$bridge;
        configuredPlugins=$plugins; pluginMessage=$pluginMessage } | ConvertTo-Json -Depth 8
    return
}

if ($ManagePort -notin 1024..65535 -or $ServiceId -le 0 -or
    -not $ServiceWork.StartsWith((Join-Path $repo 'run/native-gpui/service') + '\',[StringComparison]::OrdinalIgnoreCase) -or
    -not (Test-DesktopListener $ManagePort $ServiceId)) {
    throw '本窗口启动的服务尚未就绪，不会查询其他实例。'
}
$route = @{
    overview='overview'; shards='shards'; config='config'
    activities='catalog/activities?limit=40'; pools='catalog/pools?limit=40'
    items='catalog/items?limit=40'; capture='capture?limit=30'
    players='players?limit=50'; player='players/'; 'player-status'='players/'
    stronghold='stronghold/rooms?limit=20'
    'stronghold-room'='stronghold/rooms/'
    'stronghold-player'='stronghold/players/'
}[$Kind]
$payload = $null
$saveBytes = $null
$saveSha = $null
if ($Kind.StartsWith('import-')) {
    if ($Key -cnotmatch '^[A-Za-z0-9_-]{1,64}$') { throw '请输入有效的目标 UID。' }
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
    $route = "players/$Key/import-save?mode=$($Kind.Substring(7))"
} elseif ($Kind -eq 'backups' -or $Kind.StartsWith('backup-')) {
    if ($Key -cnotmatch '^[A-Za-z0-9_-]{1,64}$') { throw '请输入有效的目标 UID。' }
    $route = "players/$Key/backups"
    if ($Kind -ne 'backups') {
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
    }
} elseif ($Kind -in 'player','player-status','stronghold-room','stronghold-player') {
    $max = if ($Kind -in 'player','player-status') { 64 } else { 80 }
    if ($Key -cnotmatch "^[A-Za-z0-9_-]{1,$max}$") { throw '请输入有效的房间号或 UID。' }
    $route += $Key
    if ($Kind -eq 'player-status') { $route += '/partitions/status' }
} elseif ($Kind -eq 'stronghold' -and $Key) {
    if ($Key -cnotmatch '^[A-Za-z0-9_-]{1,80}$') { throw '分页游标无效。' }
    $route += '&after=' + $Key
} elseif ($Key) {
    throw '当前查询不使用标识参数。'
}
$tokenPath = Join-Path $ServiceWork 'state/admin-token'
if ((Get-Item -LiteralPath $tokenPath).Length -gt 4KB) { throw '管理凭据格式不正确。' }
$token = [IO.File]::ReadAllText($tokenPath).Trim()
$handler = [Net.Http.HttpClientHandler]::new()
$handler.AllowAutoRedirect = $false
$handler.UseProxy = $false
$http = [Net.Http.HttpClient]::new($handler)
$http.Timeout = [TimeSpan]::FromSeconds(3)
$verb = if ($null -eq $payload -and $null -eq $saveBytes) { 'GET' } else { 'POST' }
$request = [Net.Http.HttpRequestMessage]::new($verb,"http://127.0.0.1:$ManagePort/admin/v1/$route")
if ($null -ne $payload) {
    $request.Content = [Net.Http.StringContent]::new(($payload | ConvertTo-Json -Compress),[Text.Encoding]::UTF8,'application/json')
} elseif ($null -ne $saveBytes) {
    $request.Content = [Net.Http.ByteArrayContent]::new($saveBytes)
    $request.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new('application/json')
}
try {
    $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token)
    if ($Kind -eq 'import-replace') {
        $backupId = [guid]::NewGuid().ToString('N')
        $backup = [Net.Http.HttpRequestMessage]::new('POST',"http://127.0.0.1:$ManagePort/admin/v1/players/$Key/backups")
        try {
            $backup.Headers.Authorization = $request.Headers.Authorization
            $backup.Content = [Net.Http.StringContent]::new((@{action='create';id=$backupId;label='桌面覆盖前备份'} | ConvertTo-Json -Compress),[Text.Encoding]::UTF8,'application/json')
            $result = $http.Send($backup)
            try {
                if (-not $result.IsSuccessStatusCode) { throw "覆盖前备份失败：HTTP $([int]$result.StatusCode)，没有覆盖。" }
            } finally { $result.Dispose() }
        } finally { $backup.Dispose() }
        if (-not (Test-DesktopListener $ManagePort $ServiceId) -or (Get-Process Arknights -ErrorAction SilentlyContinue)) {
            throw "已创建备份 $backupId，但客户端或服务状态已变化，未覆盖。"
        }
    }
    $response = $http.Send($request)
    try {
        if (-not $response.IsSuccessStatusCode) { throw "管理查询失败：HTTP $([int]$response.StatusCode)" }
        if (-not (Test-DesktopListener $ManagePort $ServiceId)) { throw '请求期间服务已停止。' }
        $body = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
        if ($body.ok -ne $true) { throw '管理查询没有返回有效结果。' }
        if ($Kind -eq 'import-preview') {
            $body.data | Add-Member -NotePropertyName sourceHash -NotePropertyValue $saveSha
        }
        if ($Kind -eq 'backups') {
            $body.data | Add-Member -NotePropertyName nextId -NotePropertyValue ([guid]::NewGuid().ToString('N'))
        }
        ConvertTo-Json -InputObject $body.data -Depth 40
    } finally { $response.Dispose() }
} finally {
    $request.Dispose()
    $http.Dispose()
}
