#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir, [switch]$ConnectionOnly)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $root
. (Join-Path $root 'lib/desktop/client.ps1')
. (Join-Path $root 'lib/desktop/bridge-cli.ps1')
. (Join-Path $root 'lib/desktop/runtime-checks.ps1')
Import-Module (Join-Path $root 'lib/ClientRuntimeAudit.psm1')
$install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
$game = if ($GameDir) { Get-DesktopArknightsDirectory $GameDir } else { (Find-DesktopArknights $install).Path }
$gameData = Join-Path $env:USERPROFILE 'AppData/LocalLow/Hypergryph/Arknights'
$all = @(Get-Process -Name Arknights -ErrorAction SilentlyContinue)
$matchesGame = @($all | Where-Object { $game -and $_.Path -ieq (Join-Path $game 'Arknights.exe') })
$client = if ($matchesGame.Count -eq 1) { $matchesGame[0] }
$runtime = [ordered]@{ state='unavailable'; reason='游戏未运行'; scene=$null; connection=$null; battle=$null }
$networkRows = @()
$unityEvents = @()
$networkState = '桥不可用'
$eventState = '桥不可用'

function Clean-Line([string]$Text) {
    if (-not $Text) { return '' }
    # Never persist whole credential-bearing lines or URL query parameters.
    if ($Text -match '(?i)\b(?:authorization|bearer|set-cookie|cookie|token|secret|password|passwd|captcha|smscode|sessionid|accesskey|credential|sdk[_-]?cred|sign(?:ature)?|phone(?:number)?|email|deviceid|open[_-]?id)\b|(?i)\b[a-z_-]*(?:token|secret|password|signature)\s*["'']?\s*[:=]') {
        return '[含敏感字段，已隐藏]'
    }
    $Text = $Text -replace '\x1b\[[0-?]*[ -/]*[@-~]', ''
    $Text = $Text -replace '(?i)\b(https?://[^\s''"?#]+)[?#][^\s''"]*', '$1?[隐藏]'
    $Text = $Text -replace '[\p{Cc}\p{Cf}]', ' '
    if ($Text.Length -gt 640) { $Text = $Text.Substring(0,640) + '…' }
    $Text
}
function Read-Log([string]$Id,[string]$Label,[string[]]$Candidates) {
    $file = $Candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } |
        ForEach-Object { Get-Item -LiteralPath $_ -ErrorAction SilentlyContinue } |
        Where-Object { -not $_.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) } |
        Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    $row = [ordered]@{id=$Id;label=$Label;available=$false;info='没有生成该日志';updated=$null;lines=@()}
    if (-not $file) { return $row }
    try {
        $input = [IO.File]::Open($file.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
        try {
            $offset = [Math]::Max(0L,$input.Length-65536L)
            $input.Position = $offset
            $bytes = [byte[]]::new([int][Math]::Min(65536L,$input.Length-$offset))
            $read = 0
            while ($read -lt $bytes.Length) {
                $n = $input.Read($bytes,$read,$bytes.Length-$read)
                if ($n -eq 0) { break }
                $read += $n
            }
            $content = [Text.Encoding]::UTF8.GetString($bytes,0,$read)
            $lines = @($content -split '\r?\n')
            if ($offset -gt 0 -and $lines.Count -gt 0) { $lines = @($lines | Select-Object -Skip 1) }
            $row.lines = @(foreach ($line in @($lines | Select-Object -Last 100)) {
                if (-not [string]::IsNullOrWhiteSpace($line)) { Clean-Line $line }
            })
            $row.available = $true
            $row.info = '最近 100 行以内，已脱敏'
            $row.updated = $file.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')
        } finally { $input.Dispose() }
    } catch { $row.info = '文件暂不可读取，刷新重试' }
    return $row
}
if ($all.Count -gt 1) { $runtime.reason = '检测到多个客户端，为避免读取错误进程，未查询桥' }
elseif ($all.Count -eq 1 -and -not $client) { $runtime.reason = '运行中的客户端与已校验的安装目录不一致' }
elseif ($client) {
    $runtime.reason = '客户端在运行，但未连接到已登记的桥'
    $cli = $null
    try { $cli = (Resolve-DesktopBridgeCli -Repo $repo -GameDir $game -InstallStatePath $install).Path }
    catch { $runtime.reason = $_.Exception.Message }
    if ($cli -and (Get-DesktopBridgeStatus $game $install) -eq 'registered') {
        try {
            $reply = Invoke-ClientAuditAutomation -BridgeExe $cli -Command game_state -TimeoutSeconds 2
            if ($reply['state'] -ne 'completed') { throw 'game_state unavailable' }
            $state = $reply['result']
            $r = $state['localService']
            $runtime.state = 'ready'; $runtime.reason = $null
            $runtime.scene = Clean-Line $state['scene']['name']
            # Scene load / TCP readiness alone does not prove that game input is available.
            $runtime.interactive = $state['scene'] -is [Collections.IDictionary] -and $state['overlay'] -is [Collections.IDictionary] -and
                $state['overlay']['hud'] -is [Collections.IDictionary] -and $state['scene']['isLoaded'] -is [bool] -and $state['scene']['isLoaded'] -and
                $state['overlay']['hud']['inputReady'] -is [bool] -and $state['overlay']['hud']['inputReady']
            if ($r -is [Collections.IDictionary]) {
                $ep = [string]$r['endpoint']
                $runtime.connection = [ordered]@{enabled=$r['enabled'];remote=$r['remote'];ready=$r['ready'];synced=$r['synced'];phase=(Clean-Line $r['phase']);error=(Clean-Line $r['error']);endpoint=$(if ($ep -match '^http://127\.0\.0\.1:[0-9]{1,5}$') { $ep })}
            }
            if ($state['battle']['inBattle'] -eq $true) {
                $runtime.battle = [ordered]@{frame=$state['battle']['frame'];seconds=$state['battle']['time'];paused=$state['battle']['paused'];finished=$state['battle']['finished']}
            }
        } catch { $runtime.reason = '实时状态接口未返回；仍可查看文件日志' }
        if ($runtime.state -eq 'ready' -and -not $ConnectionOnly) {
            try {
                $unity = Invoke-ClientBridge -BridgeExe $cli -TimeoutSeconds 2 -Request @{op='events';name='unity-log';limit=80}
                $unityEvents = @(foreach ($e in $unity['events']) {
                    if ($e['text']) { ('[{0}] {1}' -f (Clean-Line $e['kind']), (Clean-Line $e['text'])) }
                })
                $eventState = if ($unityEvents.Count) { '实时事件环最近记录' } else { '尚无事件，可能未启用 Unity 日志插件' }
            } catch { $eventState = '事件环不可用' }
            try {
                $net = Invoke-ClientBridge -BridgeExe $cli -TimeoutSeconds 2 -Request @{op='network';name='list';args=@(@{limit=80})}
                $networkRows = @(foreach ($e in $net['entries']) {
                    $uri = $null
                    if ($e['kind'] -ne 'http' -or -not [Uri]::TryCreate([string]$e['url'],[UriKind]::Absolute,[ref]$uri) -or -not $uri.IsLoopback -or $uri.UserInfo -or
                        $uri.AbsolutePath -cnotmatch '^/[A-Za-z0-9_./-]{0,200}$') { continue }
                    ('{0} {1} · {2} {3}' -f (Clean-Line $e['method']),(Clean-Line $uri.AbsolutePath),(Clean-Line $e['status']),(Clean-Line $e['state']))
                })
                $networkState = if ($networkRows.Count) { '仅本机 HTTP 方法、路径与响应状态，不显示请求正文' } else { '无本机 HTTP 记录，可能未启用网络监视插件' }
            } catch { $networkState = '网络监视查询不可用' }
        }
    }
}
$temps = @((Join-Path $repo 'tmp/temp'),(Join-Path $repo 'tmp/gpui-build'),(Join-Path $env:LOCALAPPDATA 'Temp'))
$logs = @(if (-not $ConnectionOnly) {
    (Read-Log 'unity' 'Unity 当前日志' @((Join-Path $gameData 'Player.log')))
    (Read-Log 'previous' 'Unity 上次运行' @((Join-Path $gameData 'Player-prev.log')))
    (Read-Log 'loader' '桥加载器' @($temps | ForEach-Object { Join-Path $_ 'dtnext-il2cpp-loader.log' }))
    $bridgeLogs = @()
    if ($game) {
        $bridgeDirectory = Join-Path $game 'dtnext-recordings/logs'
        if ($client) { $bridgeLogs = @(Join-Path $bridgeDirectory ("bridge-{0}.log" -f $client.Id)) }
        elseif (Test-Path -LiteralPath $bridgeDirectory -PathType Container) {
            $bridgeLogs = @(Get-ChildItem -LiteralPath $bridgeDirectory -Filter 'bridge-*.log' -File |
                Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1 -ExpandProperty FullName)
        }
    }
    (Read-Log 'bridge' '客户端桥' $bridgeLogs)
    (Read-Log 'download' 'SDK 下载日志' @((Join-Path $gameData 'sdklogs/HGDownloadLog.log')))
    [ordered]@{id='events';label='Unity 实时事件';available=$runtime.state -eq 'ready';updated=$null;info=$eventState;lines=$unityEvents}
    [ordered]@{id='network';label='本机网络摘要';available=$runtime.state -eq 'ready';updated=$null;info=$networkState;lines=$networkRows}
})
$sampledAt = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
$version = if ($game) { try { Get-DesktopClientVersion $game } catch {} }
[ordered]@{schema=1;sampledAt=$sampledAt;running=$null -ne $client;pid=$(if ($client) { $client.Id });version=$version;runtime=$runtime;logs=$logs} | ConvertTo-Json -Depth 8 -Compress
