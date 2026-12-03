#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('client','overview','shards','config','activities','pools','items','capture','players','player','stronghold','stronghold-room','stronghold-player')][string]$Kind,
    [string]$GameDir,
    [string]$Key,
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
    players='players?limit=50'; player='players/'
    stronghold='stronghold/rooms?limit=20'
    'stronghold-room'='stronghold/rooms/'
    'stronghold-player'='stronghold/players/'
}[$Kind]
if ($Kind -in 'player','stronghold-room','stronghold-player') {
    $max = if ($Kind -eq 'player') { 64 } else { 80 }
    if ($Key -cnotmatch "^[A-Za-z0-9_-]{1,$max}$") { throw '请输入有效的房间号或 UID。' }
    $route += $Key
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
$request = [Net.Http.HttpRequestMessage]::new('GET',"http://127.0.0.1:$ManagePort/admin/v1/$route")
try {
    $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token)
    $response = $http.Send($request)
    try {
        if (-not $response.IsSuccessStatusCode) { throw "管理查询失败：HTTP $([int]$response.StatusCode)" }
        if (-not (Test-DesktopListener $ManagePort $ServiceId)) { throw '请求期间服务已停止。' }
        $body = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
        if ($body.ok -ne $true) { throw '管理查询没有返回有效结果。' }
        ConvertTo-Json -InputObject $body.data -Depth 40
    } finally { $response.Dispose() }
} finally {
    $request.Dispose()
    $http.Dispose()
}
