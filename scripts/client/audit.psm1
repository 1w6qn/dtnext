#Requires -Version 7.0
# 手工客户端审计的运行原语；不选择用例、不判断业务结果，也不重发写请求。
Set-StrictMode -Version Latest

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

Export-ModuleMember -Function Get-ClientAuditBatch
