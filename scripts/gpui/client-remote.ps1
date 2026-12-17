#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Origin,
    [string]$GameDir,
    [switch]$CheckOnly
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $root
. (Join-Path $root 'lib/desktop/client.ps1')
. (Join-Path $root 'lib/desktop/runtime-checks.ps1')
Import-Module (Join-Path $root 'lib/ClientLaunch.psm1')
$install = Join-Path $repo 'tools/il2cpp/bridge/loader/install.state.json'

function Get-RemoteOrigin([string]$InputOrigin) {
    $value = $InputOrigin.Trim()
    $uri = $null
    if ($value -cnotmatch '^https://([A-Za-z0-9](?:[A-Za-z0-9.-]{0,251}[A-Za-z0-9])?)(:[1-9][0-9]{0,4})?/?$' -or
        -not [uri]::TryCreate($value, [UriKind]::Absolute, [ref]$uri) -or $uri.IsLoopback -or
        $uri.Port -notin 1..65535 -or $uri.HostNameType -ne [UriHostNameType]::Dns -or
        $uri.DnsSafeHost -notmatch '\.' -or $uri.DnsSafeHost -match '(?i)(^|\.)(hypergryph\.com|hycdn\.cn|localhost)$') {
        throw '请输入第三方服的 HTTPS 域名，例如 https://server.example.com:8443，不要带路径、账号或密钥。官服用独立入口。'
    }
    $uri.GetLeftPart([UriPartial]::Authority)
}

function Test-BridgeRemoteCapability([string]$Path) {
    $mark = 'DTNEXT_REMOTE_SERVER_ORIGIN_V1'
    $file = [IO.File]::OpenRead($Path)
    try {
        if ($file.Length -gt 512MB) { return $false }
        $buf = [byte[]]::new(131072)
        $previous = ''
        while (($n = $file.Read($buf,0,$buf.Length)) -gt 0) {
            $chunk = $previous + [Text.Encoding]::Latin1.GetString($buf,0,$n)
            if ($chunk.Contains($mark,[StringComparison]::Ordinal)) { return $true }
            $previous = $chunk.Substring([Math]::Max(0,$chunk.Length-$mark.Length+1))
        }
        return $false
    } finally { $file.Dispose() }
}
$endpoint = Get-RemoteOrigin $Origin
$path = if ($GameDir) { Get-DesktopArknightsDirectory $GameDir } else { (Find-DesktopArknights $install).Path }
if (-not $path -or (Get-DesktopBridgeStatus $path $install) -ne 'registered') {
    throw '找不到装有已登记桥的游戏客户端；未启动。'
}
$bridge = Get-Item -LiteralPath (Join-Path $path 'il2cpp_bridge.dll')
if (-not (Test-BridgeRemoteCapability $bridge.FullName)) {
    throw '当前安装的桥不支持第三方服，请先更新客户端桥；未启动游戏。'
}
Assert-ClientGameClosed '先正常退出游戏，再连接第三方服。未停止任何进程。'
Assert-ClientUpdateComplete (Split-Path -Parent $install)
$pc = Get-DesktopClientVersion $path
[Console]::Error.WriteLine('DTNEXT-PHASE 正在检查第三方服的 HTTPS 和 Windows 版本…')
$client = [Net.Http.HttpClientHandler]::new()
$client.AllowAutoRedirect = $false
$client.UseCookies = $false
$client.UseProxy = $false
$http = [Net.Http.HttpClient]::new($client)
$http.Timeout = [TimeSpan]::FromSeconds(8)
try {
    $resp = $http.GetAsync("$endpoint/config/prod/official/Windows/version", [Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
    try {
        if ([int]$resp.StatusCode -ne 200) { throw 'status' }
        $length = $resp.Content.Headers.ContentLength
        if ($length -and $length -gt 8192) { throw 'length' }
        $source = $resp.Content.ReadAsStream()
        try {
            $cts = [Threading.CancellationTokenSource]::new(4000)
            try {
                $buf = [byte[]]::new(8193)
                $n = 0
                while ($n -lt $buf.Length) {
                    $read = $source.ReadAsync($buf,$n,$buf.Length-$n,$cts.Token).GetAwaiter().GetResult()
                    if ($read -eq 0) { break }
                    $n += $read
                }
                if ($n -gt 8192) { throw 'length' }
                $v = [Text.Encoding]::UTF8.GetString($buf,0,$n) | ConvertFrom-Json -AsHashtable -Depth 10
            } finally { $cts.Dispose() }
        } finally { $source.Dispose() }
    } finally { $resp.Dispose() }
} catch {
    throw '第三方服未通过校验：需有效 HTTPS 证书、禁止重定向，并提供 Windows 版本接口。'
} finally { $http.Dispose() }
if ($v -isnot [Collections.IDictionary] -or $v['clientVersion'] -cne $pc -or $v['resVersion'] -cnotmatch '^[A-Za-z0-9_-]{1,80}$') {
    throw "第三方服未返回匹配 PC $pc 的版本；未启动游戏。"
}
if ($CheckOnly) {
    @{kind='third-party-preflight';endpoint=$endpoint;clientVersion=$pc;resourceVersion=$v['resVersion']} | ConvertTo-Json -Compress
    return
}
Assert-ClientGameClosed '校验期间有客户端启动，已取消。'
$work = Join-Path $repo 'run/native-gpui/remote-client'
[void][IO.Directory]::CreateDirectory($work)
$workspace = Get-Item -LiteralPath $work
for ($p = $workspace; $p; $p = $p.Parent) {
    if ($p.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw '第三方配置目录不能经过链接。' }
}
$config = Join-Path $work 'plugin-config.json'
# Reuse one isolated profile. The game can persist plugin state here without touching its normal config.
Write-ClientAtomicText $config '{"version":1,"plugins":{"local-service":{"enabled":true,"historyResources":false}}}'
$start = [Diagnostics.ProcessStartInfo]::new((Join-Path $path 'Arknights.exe'))
$start.WorkingDirectory = $path
$start.UseShellExecute = $false
$start.Environment['DTNEXT_PLUGIN_CONFIG'] = $config
$start.Environment['DTNEXT_REMOTE_SERVER_ORIGIN_V1'] = $endpoint
[Console]::Error.WriteLine('DTNEXT-PHASE 正在启动第三方服会话…')
$game = [Diagnostics.Process]::Start($start)
if (-not $game) { throw '游戏进程没有启动。' }
try {
    @{kind='third-party-launch';endpoint=$endpoint;clientVersion=$pc;resourceVersion=$v['resVersion'];pid=$game.Id} |
        ConvertTo-Json -Compress
} finally { $game.Dispose() }
