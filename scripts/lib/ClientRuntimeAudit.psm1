#Requires -Version 7.0
# 手工客户端审计的运行原语；不选择用例、不判断业务结果，也不重发写请求。
Set-StrictMode -Version Latest
$script:ClientAuditLuaBusy = $false

function Invoke-ClientBridge {
    <#
    .SYNOPSIS
    调用现有桥的 --quiet raw JSON，返回解析后的 data；不回显请求或原始错误。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][object]$Request,
        [ValidateRange(1, 300)][int]$TimeoutSeconds = 15
    )
    try {
        $path = (Resolve-Path -LiteralPath $BridgeExe -ErrorAction Stop).Path
        $value = if ($Request -is [string]) {
            ConvertFrom-Json -InputObject $Request -AsHashtable -ErrorAction Stop
        } else {
            $Request | ConvertTo-Json -Depth 100 -Compress -ErrorAction Stop |
                ConvertFrom-Json -AsHashtable -ErrorAction Stop
        }
        if ($value -isnot [System.Collections.IDictionary] -or
            [string]::IsNullOrWhiteSpace([string]$value['op'])) { throw 'invalid request' }
        $json = ConvertTo-Json -InputObject $value -Depth 100 -Compress -ErrorAction Stop
    } catch {
        throw '桥路径或请求无效；未发送请求。'
    }

    $start = [Diagnostics.ProcessStartInfo]::new($path)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    foreach ($argument in @('--quiet', 'raw', $json)) { $start.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    try {
        try { $started = $process.Start() } catch { throw '桥客户端无法启动；未重试。' }
        if (-not $started) { throw '桥客户端无法启动；未重试。' }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            throw ('桥客户端超时（PID {0}）；请求可能已送达，未重发，也未强制结束进程。' -f $process.Id)
        }
        $outputText = $stdout.GetAwaiter().GetResult()
        $null = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) {
            throw ('桥客户端失败（退出码 {0}）；请求可能已送达，未重试。' -f $process.ExitCode)
        }
        try {
            $parsed = ConvertFrom-Json -InputObject $outputText -AsHashtable -NoEnumerate -ErrorAction Stop
        } catch { throw '桥客户端返回了无效 JSON；请求可能已生效，未重试。' }
        return ,$parsed
    } finally {
        $process.Dispose()
    }
}

function Invoke-ClientAuditAutomation {
    <#
    .SYNOPSIS
    提交现有桥的结构化 UI 操作并按同一 clientToken 读回结果。
    .DESCRIPTION
    返回桥的终态及结果，包括操作拒绝和超时。若传输失败，可按异常中的
    clientToken 查询原任务。函数只提交一次，轮询期间只发送 status。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Command,
        [System.Collections.IDictionary]$Params = @{},
        [ValidateRange(1, 60)][int]$TimeoutSeconds = 10,
        [ValidatePattern('^[A-Za-z0-9._:-]{1,128}$')][string]$ClientToken
    )

    if (-not $ClientToken) { $ClientToken = 'audit-' + [guid]::NewGuid().ToString('N') }
    $submit = @{
        op = 'automation'
        name = 'submit'
        args = @(@{
            command = $Command
            params = $Params
            timeoutMs = $TimeoutSeconds * 1000
            clientToken = $ClientToken
        })
    }
    $status = @{ op = 'automation'; name = 'status'; args = @(@{ clientToken = $ClientToken }) }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $reply = Invoke-ClientBridge -BridgeExe $BridgeExe -Request $submit
        while ($reply -is [System.Collections.IDictionary] -and $reply['state'] -in @('pending', 'running')) {
            if ($watch.Elapsed.TotalSeconds -ge $TimeoutSeconds + 2) { throw '等待状态超时' }
            Start-Sleep -Milliseconds 100
            $reply = Invoke-ClientBridge -BridgeExe $BridgeExe -Request $status
        }
        if ($reply -isnot [System.Collections.IDictionary] -or
            $reply['state'] -notin @('completed', 'error', 'cancelled', 'timed_out')) {
            throw '桥未返回自动化终态'
        }
        return ,$reply
    } catch {
        throw ('自动化任务的终态未能确认。按 clientToken {0} 查询原任务。' -f $ClientToken)
    }
}

function Enter-ClientAuditHome {
    <#
    .SYNOPSIS
    等待本地 PC 客户端的「开始唤醒」，点一次并等待 home 场景同步。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][string]$Origin,
        [ValidateRange(5, 180)][int]$TimeoutSeconds = 45
    )

    $expectedOrigin = $Origin.TrimEnd('/')
    $selector = @{ root = 'UIRoot/panel_root'; path = 'UIRoot/panel_root/panel_finish'; limit = 2; max_nodes = 1400 }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $scene = ''
    $wakeToken = $null
    do {
        Start-Sleep -Milliseconds 250
        $probe = try {
            Invoke-ClientAuditAutomation -BridgeExe $BridgeExe -Command game_state -TimeoutSeconds 2
        } catch { $null }
        if (-not $probe -or $probe['state'] -ne 'completed' -or $probe['result'] -isnot [System.Collections.IDictionary]) { continue }
        $state = $probe['result']
        if ($state['scene'] -is [System.Collections.IDictionary]) { $scene = [string]$state['scene']['name'] }
        $service = $state['localService']
        if ($service -isnot [System.Collections.IDictionary] -or -not $service['endpoint']) { continue }
        if ([string]$service['endpoint'] -ne $expectedOrigin) {
            throw '客户端连接的服务地址与本轮启动地址不符。'
        }
        if ($scene -eq 'home' -and $service['synced'] -eq $true) {
            return [pscustomobject]@{ scene = $scene; synced = $true; wakeClicked = $null -ne $wakeToken; clientToken = $wakeToken }
        }
        if ($wakeToken -or $service['ready'] -ne $true -or $scene -notin @('hot_update', 'login')) { continue }

        $lookup = try {
            Invoke-ClientAuditAutomation -BridgeExe $BridgeExe -Command ui_find -Params $selector -TimeoutSeconds 3
        } catch { $null }
        if (-not $lookup -or $lookup['state'] -ne 'completed' -or $lookup['result']['count'] -ne 1) { continue }
        $button = $lookup['result']['matches'][0]
        if ($button['activeInHierarchy'] -ne $true -or $button['interactable'] -ne $true) { continue }

        $wakeToken = 'audit-wake-' + [guid]::NewGuid().ToString('N')
        $click = Invoke-ClientAuditAutomation -BridgeExe $BridgeExe -Command ui_click -Params $selector -ClientToken $wakeToken -TimeoutSeconds 5
        if ($click['state'] -ne 'completed' -or $click['result']['clicked'] -ne $true) {
            throw ('「开始唤醒」未确认，状态 {0}，clientToken {1}。' -f $click['state'], $wakeToken)
        }
    } while ($watch.Elapsed.TotalSeconds -lt $TimeoutSeconds)
    throw ('等待大厅同步超时，最近场景 {0}，唤醒任务 {1}。' -f $scene, $wakeToken)
}

function Get-ClientAuditBatch {
    <#
    .SYNOPSIS
    读取本机指定 Origin 的网络增量和 Unity 错误事件。
    .DESCRIPTION
    省略 Cursor 时读取基线。后续传入上次结果的 cursor，按桥的 updatedSeq
    同时纳入窗口内发起的请求和在窗口内结束的旧请求。两个观测流分别采样。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][uri]$Origin,
        [System.Collections.IDictionary]$Cursor
    )

    if (-not $Origin.IsAbsoluteUri -or -not $Origin.IsLoopback -or
        $Origin.Scheme -notin @('http', 'https') -or $Origin.UserInfo -or
        $Origin.Query -or $Origin.Fragment -or $Origin.AbsolutePath -ne '/') {
        throw 'Origin 必须为无用户信息、路径、查询或片段的本机 HTTP(S) 地址。'
    }
    $authority = $Origin.GetLeftPart([UriPartial]::Authority)
    $baseline = $null -eq $Cursor
    if (-not $baseline -and ($Cursor['origin'] -ne $authority -or
        @('networkSeq', 'networkDropped', 'networkTotal', 'unitySeq', 'unityDropped' |
            Where-Object { -not $Cursor.Contains($_) }).Count -gt 0)) {
        throw '批次游标无效或 Origin 已改变。'
    }

    $networkLimit = 500
    $eventLimit = 1000
    $networkRequest = @{ op = 'network'; name = 'status' }
    $eventRequest = @{ op = 'events'; name = 'unity-log'; kind = 'error'; limit = 1 }
    if (-not $baseline) {
        $networkRequest.name = 'list'
        $networkRequest.args = @(@{ since = $Cursor['networkSeq']; limit = $networkLimit })
        $eventRequest.since = $Cursor['unitySeq']
        $eventRequest.limit = $eventLimit
    }
    $network = Invoke-ClientBridge -BridgeExe $BridgeExe -Request $networkRequest
    $unity = Invoke-ClientBridge -BridgeExe $BridgeExe -Request $eventRequest
    if ($network -isnot [System.Collections.IDictionary] -or
        @('lastSeq', 'dropped', 'total', 'enabled' | Where-Object { -not $network.Contains($_) }).Count -gt 0 -or
        $unity -isnot [System.Collections.IDictionary] -or
        @('lastSeq', 'dropped', 'events' | Where-Object { -not $unity.Contains($_) }).Count -gt 0 -or
        (-not $baseline -and -not $network.Contains('entries'))) {
        throw '桥返回的网络或 Unity 事件响应无效。'
    }
    $next = [ordered]@{
        origin = $authority
        networkSeq = [uint64]$network['lastSeq']
        networkDropped = [uint64]$network['dropped']
        networkTotal = [uint64]$network['total']
        unitySeq = [uint64]$unity['lastSeq']
        unityDropped = [uint64]$unity['dropped']
    }
    if (-not $baseline -and ($next.networkSeq -lt $Cursor['networkSeq'] -or
        $next.networkDropped -lt $Cursor['networkDropped'] -or $next.networkTotal -lt $Cursor['networkTotal'] -or
        $next.unitySeq -lt $Cursor['unitySeq'] -or $next.unityDropped -lt $Cursor['unityDropped'])) {
        throw '桥观测流已清空或重置，请重新读取批次基线。'
    }

    $routes = @()
    $errors = @()
    $stackCount = 0
    $possibleTextTruncationCount = 0
    $networkDropped = 0
    $unityDropped = 0
    $networkCount = 0
    $eventCount = 0
    if (-not $baseline) {
        $networkCount = $network['entries'].Count
        $eventCount = $unity['events'].Count
        $networkDropped = $next.networkDropped - $Cursor['networkDropped']
        $unityDropped = $next.unityDropped - $Cursor['unityDropped']
        $routes = @(foreach ($entry in $network['entries']) {
            $url = $null
            if ($entry['kind'] -ne 'http' -or [uint64]$entry['updatedSeq'] -le $Cursor['networkSeq'] -or
                -not [uri]::TryCreate([string]$entry['url'], [UriKind]::Absolute, [ref]$url) -or
                $url.UserInfo -or $url.GetLeftPart([UriPartial]::Authority) -ne $authority) { continue }
            [pscustomobject]@{
                method = [string]$entry['method']
                path = $url.AbsolutePath
                status = $entry['status']
                state = [string]$entry['state']
                seq = [uint64]$entry['seq']
                updatedSeq = [uint64]$entry['updatedSeq']
                durationMs = $entry['durationMs']
                timing = switch ($entry['timing']) {
                    'native-entries' { 'native-entries' }
                    'observed-poll' { 'observed-poll' }
                    default { 'unknown' }
                }
                responseBytes = if ($entry['response'] -is [Collections.IDictionary] -and
                    $entry['response']['bodyBytesKnown'] -eq $true) { $entry['response']['bodyBytes'] } else { $null }
            }
        })
        $errors = @(foreach ($event in $unity['events']) {
            $message = [string]$event['text']
            # 事件环会为超长文本追加省略号，日志本身也可能以省略号结尾。
            if ($message.EndsWith('…')) { $possibleTextTruncationCount++ }
            if ($message.StartsWith('  ', [StringComparison]::Ordinal)) {
                $stackCount++
                continue
            }
            # Unity 消息可包含 URL、凭据和响应原文，仅以哈希关联重复错误。
            $digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($message))
            [pscustomobject]@{
                seq = [uint64]$event['seq']
                kind = 'error'
                fingerprint = [Convert]::ToHexString($digest)
            }
        })
    }
    [pscustomobject]@{
        cursor = $next
        network = [pscustomobject]@{
            enabled = [bool]$network['enabled']
            routes = $routes
            routeCount = $routes.Count
            observedCount = $networkCount
            dropped = $networkDropped
            possiblyTruncated = $networkDropped -gt 0 -or $networkCount -ge $networkLimit
        }
        unity = [pscustomobject]@{
            errors = $errors
            errorCount = $errors.Count
            stackCount = $stackCount
            eventCount = $eventCount
            dropped = $unityDropped
            possiblyTruncated = $unityDropped -gt 0 -or $eventCount -ge $eventLimit
            possibleTextTruncationCount = $possibleTextTruncationCount
        }
    }
}

function Invoke-ClientAuditLua {
    <#
    .SYNOPSIS
    在游戏主线程排队一次 Lua，等待增量 lua 事件中的单个 JSON 返回值。
    .DESCRIPTION
    Code 应返回一个 JSON 字符串，例如 return DTNEXT_BATTLE.json(value)。
    同一桥的 Lua 调用必须串行；等待期间不要由其它调用方另行提交 Lua。
    超时、事件错误或无法解析时均不重发，因为已排队代码仍可能执行。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Code,
        [ValidateRange(1, 300)][int]$TimeoutSeconds = 20
    )
    if ($script:ClientAuditLuaBusy) { throw '本进程已有 Lua 审计调用等待结果；请串行调用。' }
    $script:ClientAuditLuaBusy = $true
    try {
        $before = Invoke-ClientBridge -BridgeExe $BridgeExe -Request @{ op = 'events'; name = 'lua'; limit = 1 }
        if ($before -isnot [System.Collections.IDictionary] -or -not $before.Contains('lastSeq')) {
            throw '桥未返回有效事件序号；未排队 Lua。'
        }
        $cursor = [uint64]$before['lastSeq']
        $queued = Invoke-ClientBridge -BridgeExe $BridgeExe -Request @{
            op = 'lua_eval'; code = $Code; chunk = ('dtnext-audit-' + [guid]::NewGuid().ToString('N')); now = $false
        }
        if ($queued -isnot [System.Collections.IDictionary] -or $queued['queued'] -ne $true) {
            throw '桥未确认 Lua 已排队；代码可能已送达，未重发。'
        }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        do {
            $remaining = [Math]::Max(1, [int][Math]::Ceiling($TimeoutSeconds - $watch.Elapsed.TotalSeconds))
            $batch = Invoke-ClientBridge -BridgeExe $BridgeExe -TimeoutSeconds $remaining -Request @{
                op = 'events'; name = 'lua'; since = $cursor; limit = 1000
            }
            if ($batch -isnot [System.Collections.IDictionary] -or
                -not $batch.Contains('events') -or -not $batch.Contains('lastSeq') -or
                [uint64]$batch['lastSeq'] -lt $cursor) {
                throw 'Lua 事件响应无效或桥事件序号已重置；未重发代码。'
            }
            $events = @($batch['events'] | Where-Object { [uint64]$_.seq -gt $cursor -and $_.plugin -eq 'lua' })
            $cursor = [uint64]$batch['lastSeq']
            $errors = @($events | Where-Object { $_.kind -eq 'error' })
            if ($errors.Count -gt 0) {
                throw ('Lua 出现新 error 事件（seq {0}）；未回显事件内容，也未重发代码。' -f $errors[0].seq)
            }
            $completed = @($events | Where-Object { $_.text -match '^Lua 执行成功，返回 ' })
            if ($completed.Count -gt 1) { throw '同一等待窗口出现多个 Lua 结果，无法确定归属；未重发代码。' }
            if ($completed.Count -eq 1) {
                $match = [regex]::Match([string]$completed[0].text, '^Lua 执行成功，返回 1 条：([\s\S]*)$')
                if (-not $match.Success) { throw 'Lua 未返回恰好一个 JSON 字符串；未重发代码。' }
                try {
                    $result = ConvertFrom-Json -InputObject $match.Groups[1].Value -AsHashtable -NoEnumerate -ErrorAction Stop
                } catch { throw 'Lua 返回值不是完整的 JSON（也可能被事件长度限制截断）；未重发代码。' }
                return ,$result
            }
            $pause = [Math]::Min(200, [Math]::Max(0, [int](($TimeoutSeconds - $watch.Elapsed.TotalSeconds) * 1000)))
            if ($pause -gt 0) { Start-Sleep -Milliseconds $pause }
        } while ($watch.Elapsed.TotalSeconds -lt $TimeoutSeconds)
        throw ('等待 Lua 结果超时（最后事件 seq {0}）；代码仍可能执行，未重发。' -f $cursor)
    } finally {
        $script:ClientAuditLuaBusy = $false
    }
}

function Get-ClientAuditOwnedServer {
    param([Parameter(Mandatory)][object]$Launch)
    try {
        $serverId = [int]$Launch.serverPid
        $expectedPath = [IO.Path]::GetFullPath([string]$Launch.serverExe)
        $expectedTicks = [long]$Launch.serverStartUtcTicks
        if ($serverId -le 0 -or $expectedTicks -le 0 -or
            -not [IO.Path]::IsPathFullyQualified([string]$Launch.serverExe)) { throw 'invalid identity' }
        $ports = @(foreach ($value in @($Launch.gameUrl, $Launch.manageUrl)) {
            $uri = $null
            if (-not [uri]::TryCreate([string]$value, [UriKind]::Absolute, [ref]$uri) -or
                $uri.Scheme -notin @('http', 'https') -or $uri.DnsSafeHost -notin @('127.0.0.1', '::1') -or
                $uri.UserInfo -or $uri.Query -or $uri.Fragment -or $uri.AbsolutePath -ne '/') { throw 'invalid url' }
            $uri.Port
        })
        if ($ports.Count -ne 2 -or $ports[0] -eq $ports[1]) { throw 'invalid ports' }
    } catch { throw 'Launch 缺少有效的服务 PID、绝对路径、启动时间或两个不同的本机监听端口。' }

    $server = $null
    try {
        $server = Get-Process -Id $serverId -ErrorAction Stop
        $null = $server.Handle # 持有进程句柄，校验及发信号期间不依赖可重用的裸 PID。
        if (-not [string]::Equals($server.Path, $expectedPath, [StringComparison]::OrdinalIgnoreCase) -or
            $server.StartTime.ToUniversalTime().Ticks -ne $expectedTicks) { throw 'identity mismatch' }
        $listeners = @(Get-NetTCPConnection -State Listen -LocalPort $ports -ErrorAction Stop)
        foreach ($port in $ports) {
            $onPort = @($listeners | Where-Object LocalPort -EQ $port)
            if ($onPort.Count -eq 0 -or @($onPort | Where-Object { $_.OwningProcess -ne $serverId }).Count -gt 0) {
                throw 'listener mismatch'
            }
        }
        $server.Refresh()
        if ($server.HasExited -or $server.StartTime.ToUniversalTime().Ticks -ne $expectedTicks) { throw 'process changed' }
        return [pscustomobject]@{ Process = $server; Path = $expectedPath; StartUtcTicks = $expectedTicks; Ports = $ports }
    } catch {
        if ($null -ne $server) { $server.Dispose() }
        throw '服务 PID、路径、启动时间或游戏／管理端口归属校验失败；未发送停止信号。'
    }
}

function Stop-ClientAuditServer {
    <#
    .SYNOPSIS
    核对 launch 所有权后，以独立短命 PowerShell 子进程发送 Ctrl+C，等待服务正常退出。
    .DESCRIPTION
    Launch 为 start-client-service.ps1 生成的对象。证据写入 EvidenceDir。
    不修改父 shell 的控制台／Ctrl+C 状态，不强杀服务，失败后须先核对当前状态。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][object]$Launch,
        [Parameter(Mandatory)][string]$EvidenceDir,
        [ValidateRange(1, 300)][int]$TimeoutSeconds = 30
    )
    if (-not $IsWindows) { throw '正常控制台停服原语仅支持 Windows。' }
    $owned = Get-ClientAuditOwnedServer -Launch $Launch
    try {
        $directory = [IO.Path]::GetFullPath($EvidenceDir)
        $null = [IO.Directory]::CreateDirectory($directory)
        $name = 'shutdown-{0}-{1}' -f $owned.Process.Id, [guid]::NewGuid().ToString('N')
        $signalPath = Join-Path $directory ($name + '.signal.json')
        $resultPath = Join-Path $directory ($name + '.json')
        $payload = @{
            serverPid = $owned.Process.Id; serverExe = $owned.Path; serverStartUtcTicks = $owned.StartUtcTicks
            gameUrl = [string]$Launch.gameUrl; manageUrl = [string]$Launch.manageUrl; resultPath = $signalPath
        } | ConvertTo-Json -Compress
        $payload64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($payload))
        # 将同一所有权校验带入独立进程；ignore Ctrl+C 从未在父 shell 设置，也不会由它启动其它子进程。
        $guard = (Get-Command Get-ClientAuditOwnedServer -CommandType Function -ErrorAction Stop).Definition
        $helper = "`$ErrorActionPreference = 'Stop'`n`$ProgressPreference = 'SilentlyContinue'`nSet-StrictMode -Version Latest`nfunction Get-ClientAuditOwnedServer {`n" + $guard + "`n}`n" +
            "`$launch = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('$payload64')) | ConvertFrom-Json`n" + @'
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ClientAuditConsole {
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool AttachConsole(uint processId);
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool SetConsoleCtrlHandler(IntPtr handler, bool add);
    [DllImport("kernel32.dll", SetLastError=true)]
    public static extern bool GenerateConsoleCtrlEvent(uint ctrlEvent, uint processGroupId);
}
"@
$result = [ordered]@{ serverPid = $launch.serverPid; helperPid = $PID; normalSignal = $false; stage = 'identity'; win32Error = 0 }
$owned = $null
$attached = $false
$exitCode = 1
try {
    $owned = Get-ClientAuditOwnedServer -Launch $launch
    $null = [ClientAuditConsole]::FreeConsole()
    $result.stage = 'attach'
    if (-not [ClientAuditConsole]::AttachConsole([uint32]$launch.serverPid)) { throw 'attach failed' }
    $attached = $true
    $result.stage = 'handler'
    if (-not [ClientAuditConsole]::SetConsoleCtrlHandler([IntPtr]::Zero, $true)) { throw 'handler failed' }
    $owned.Process.Refresh()
    if ($owned.Process.HasExited -or $owned.Process.StartTime.ToUniversalTime().Ticks -ne [long]$launch.serverStartUtcTicks) {
        $result.stage = 'identity'
        throw 'process changed'
    }
    $result.stage = 'signal'
    if (-not [ClientAuditConsole]::GenerateConsoleCtrlEvent(0, 0)) { throw 'signal failed' }
    $result.normalSignal = $true
    $result.stage = 'sent'
    $exitCode = 0
    Start-Sleep -Milliseconds 150
} catch {
    $result.win32Error = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
} finally {
    if ($attached) { $null = [ClientAuditConsole]::FreeConsole() }
    $null = [ClientAuditConsole]::SetConsoleCtrlHandler([IntPtr]::Zero, $false)
    if ($null -ne $owned) { $owned.Process.Dispose() }
}
[IO.File]::WriteAllText([string]$launch.resultPath, ($result | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
exit $exitCode
'@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($helper))
        $signalProcess = Start-Process -FilePath (Join-Path $PSHOME 'pwsh.exe') -WindowStyle Hidden -PassThru `
            -ArgumentList @('-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded) `
            -RedirectStandardOutput (Join-Path $directory ($name + '.stdout.log')) `
            -RedirectStandardError (Join-Path $directory ($name + '.stderr.log'))
        try {
            if (-not $signalProcess.WaitForExit(15000)) {
                throw '发送停止信号的独立子进程超时；未强杀任何进程，继续操作前须核对服务状态。'
            }
            if ($signalProcess.ExitCode -ne 0 -or -not [IO.File]::Exists($signalPath)) {
                throw ('独立子进程未确认已发送正常停止信号；请核对证据：' + $directory)
            }
        } finally { $signalProcess.Dispose() }

        $signal = [IO.File]::ReadAllText($signalPath) | ConvertFrom-Json -ErrorAction Stop
        if ($signal.normalSignal -ne $true) { throw ('未确认已发送正常停止信号；请核对：' + $signalPath) }
        $exited = $owned.Process.WaitForExit($TimeoutSeconds * 1000)
        $result = [ordered]@{
            serverPid = $owned.Process.Id; serverStartUtcTicks = $owned.StartUtcTicks
            ports = $owned.Ports; normalSignal = $true; exited = $exited
            exitCode = $(if ($exited) { $owned.Process.ExitCode } else { $null })
            signalEvidence = $signalPath
        }
        [IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
        if (-not $exited) { throw ('等待服务正常退出超时；未强杀服务，请先核对当前状态。证据：' + $resultPath) }
        if ($result.exitCode -ne 0) { throw ('服务已退出但退出码非零，请核对日志与证据：' + $resultPath) }
        return [pscustomobject]$result
    } finally {
        $owned.Process.Dispose()
    }
}

Export-ModuleMember -Function Invoke-ClientBridge, Invoke-ClientAuditAutomation, Enter-ClientAuditHome, Get-ClientAuditBatch, Invoke-ClientAuditLua, Stop-ClientAuditServer
