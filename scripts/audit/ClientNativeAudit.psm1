#Requires -Version 7.0
# 原生客户端手工操作原语：不选择业务用例、不判断业务状态，也不重发请求。
Set-StrictMode -Version Latest
Import-Module (Join-Path $PSScriptRoot 'ClientRuntimeAudit.psm1') -ErrorAction Stop
$script:ClientNativeAuditSessions = @{}

function ConvertTo-ClientNativeAuditLuaString {
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Value)
    $equals = ''
    while ($Value.Contains((']' + $equals + ']'))) { $equals += '=' }
    # Lua 会忽略长字符串紧随开括号的首个换行；前置换行使 Value 原样保留。
    return ('[' + $equals + '[' + "`n" + $Value + ']' + $equals + ']')
}

function Get-ClientNativeAuditSession {
    param([Parameter(Mandatory)][string]$BridgeExe)
    $path = (Resolve-Path -LiteralPath $BridgeExe -ErrorAction Stop).Path
    if (-not $script:ClientNativeAuditSessions.ContainsKey($path)) {
        throw '请先在 home 且已同步后调用 New-ClientNativeAudit。'
    }
    return $script:ClientNativeAuditSessions[$path]
}

function New-ClientNativeAudit {
    <#
    .SYNOPSIS
    home 且本地服务已同步后安装原生 LuaSender 观察器，保留旧 callback。
    .DESCRIPTION
    观察器持续到显式 Close 或游戏退出；重复调用会复用当前观察器，不叠加绑定。
    登录会重新绑定原生 callback，因此不能在登录前安装本工具。
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$BridgeExe)
    $path = (Resolve-Path -LiteralPath $BridgeExe -ErrorAction Stop).Path
    # 安装 chunk 在同一主线程时序内检查 home+synced，避免额外查询及检查/绑定间隙。
    $owner = [guid]::NewGuid().ToString('N')
    $source = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'ClientNativeAuditObserver.lua') -Raw -Encoding utf8
    $literal = ConvertTo-ClientNativeAuditLuaString $owner
    $code = "local install=(function()`n" + $source + "`nend)(); return DTNEXT_BATTLE.json(install(" + $literal + '))'
    $result = Invoke-ClientAuditLua -BridgeExe $path -Code $code
    if ($result -isnot [System.Collections.IDictionary]) { throw '原生观察器安装结果未确认；未重试绑定。' }
    if ($result['installed'] -ne $true) {
        throw ('原生观察器未安装：{0}。' -f $result['status'])
    }
    if (-not $script:ClientNativeAuditSessions.ContainsKey($path) -or
        $script:ClientNativeAuditSessions[$path].Owner -ne [string]$result['owner']) {
        $script:ClientNativeAuditSessions[$path] = [pscustomobject]@{
            BridgeExe=$path; Owner=[string]$result['owner']
            Cases=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
        }
    }
    return ,$result
}

function Invoke-ClientNativeAuditRequest {
    <#
    .SYNOPSIS
    通过原生 LuaSender 提交一次请求，轮询业务 callback 和 DTO 反序列化事实。
    .DESCRIPTION
    Body 必须为对象，ResponseType 是 Torappu 下的具体响应类名，也支持完整子命名空间。
    同一 CaseId 永不再次 SendRequest；重复调用只读回原请求，参数差异会标记 requestMismatch。
    超时或观察失败时返回不确定事实并禁止重发；公共 delta 已由原生应用。
    返回的业务响应会遮盖常见凭据字段；本工具不打印请求体、认证值或原始异常内容。
    FactsOnly 只返回回调与解码状态等事实，适合完整响应可能被桥的事件长度截断时使用。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$BridgeExe,
        [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$CaseId,
        [Parameter(Mandatory)][ValidatePattern('^/[A-Za-z0-9_-]+(?:/[A-Za-z0-9_-]+)*$')][string]$Path,
        [Parameter(Mandatory)][object]$Body,
        [Parameter(Mandatory)][ValidatePattern('^(?:Torappu\.)?(?:[A-Za-z_][A-Za-z0-9_]*\.)*[A-Za-z_][A-Za-z0-9_]*$')][string]$ResponseType,
        [ValidateRange(1,300)][int]$TimeoutSeconds=20,
        [switch]$FactsOnly
    )
    $session = Get-ClientNativeAuditSession -BridgeExe $BridgeExe
    $bodyJson = ConvertTo-Json -InputObject $Body -Compress -Depth 100 -ErrorAction Stop
    if (-not $bodyJson.StartsWith('{') -or -not $bodyJson.EndsWith('}')) { throw 'Body 必须是 JSON 对象；未发送请求。' }
    $bodyHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($bodyJson)))
    $caseLiteral = ConvertTo-ClientNativeAuditLuaString $CaseId
    $ownerLiteral = ConvertTo-ClientNativeAuditLuaString $session.Owner
    $guard = 'local a=rawget(_G,"DTNEXT_NATIVE_AUDIT"); if not a or a.owner~=' + $ownerLiteral +
        ' then return DTNEXT_BATTLE.json({caseId=' + $caseLiteral + ',status="observer_unavailable",terminal=true,resendAllowed=false}) end; '
    $encodeFacts = '; return DTNEXT_BATTLE.json(result)'
    if ($FactsOnly) { $encodeFacts = '; result.response=nil' + $encodeFacts }
    $pollCode = $guard + 'local result=a.poll(' + $caseLiteral + ')' + $encodeFacts
    $first = -not $session.Cases.ContainsKey($CaseId)
    if ($first) {
        # Mark before crossing the bridge: a failed observation never authorizes another send.
        $session.Cases.Add($CaseId, [pscustomobject]@{Path=$Path; ResponseType=$ResponseType; BodyHash=$bodyHash})
        $code = $guard + 'local result=a.submit(' + $caseLiteral + ',' +
            (ConvertTo-ClientNativeAuditLuaString $Path) + ',' + (ConvertTo-ClientNativeAuditLuaString $bodyJson) + ',' +
            (ConvertTo-ClientNativeAuditLuaString $ResponseType) + ',' + (ConvertTo-ClientNativeAuditLuaString $bodyHash) + ')' + $encodeFacts
    } else { $code = $pollCode }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $result = $null
    try {
        do {
            $remaining = [Math]::Max(1,[int][Math]::Ceiling($TimeoutSeconds-$watch.Elapsed.TotalSeconds))
            $result = Invoke-ClientAuditLua -BridgeExe $session.BridgeExe -Code $code -TimeoutSeconds $remaining
            if ($result -isnot [System.Collections.IDictionary]) { throw 'invalid observation' }
            $original = $session.Cases[$CaseId]
            $result['requestMismatch'] = $original.Path -ne $Path -or $original.ResponseType -ne $ResponseType -or $original.BodyHash -ne $bodyHash -or $result['requestMismatch'] -eq $true
            if ($result['terminal'] -eq $true) { return ,$result }
            $code = $pollCode
            if ($watch.Elapsed.TotalSeconds -lt $TimeoutSeconds) { Start-Sleep -Milliseconds 100 }
        } while ($watch.Elapsed.TotalSeconds -lt $TimeoutSeconds)
        $result['status'] = 'observation_timeout'
        $result['resendAllowed'] = $false
        return ,$result
    } catch {
        return ,@{
            caseId=$CaseId; path=$Path; responseType=$ResponseType; status='observation_error'
            parsed=$false; blocked=$false; resendAllowed=$false; mayHaveSent=$true
            error='原生请求可能已送达；观察失败，未重发。'
        }
    }
}

function Close-ClientNativeAudit {
    <# .SYNOPSIS
    恢复仍由本观察器持有的旧 callback 并清除 Lua 全局；不会覆盖后来重新绑定的 callback。
    #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$BridgeExe)
    $session = Get-ClientNativeAuditSession -BridgeExe $BridgeExe
    $ownerLiteral = ConvertTo-ClientNativeAuditLuaString $session.Owner
    $code = 'local a=rawget(_G,"DTNEXT_NATIVE_AUDIT"); if not a then return DTNEXT_BATTLE.json({closed=true,restored=false,status="already_closed"}) end; ' +
        'if a.owner~=' + $ownerLiteral + ' then return DTNEXT_BATTLE.json({closed=false,restored=false,status="observer_owner_changed"}) end; return DTNEXT_BATTLE.json(a.close())'
    $result = Invoke-ClientAuditLua -BridgeExe $session.BridgeExe -Code $code
    if ($result -is [System.Collections.IDictionary] -and $result['closed'] -eq $true) {
        $script:ClientNativeAuditSessions.Remove($session.BridgeExe)
    }
    return ,$result
}

Export-ModuleMember -Function New-ClientNativeAudit, Invoke-ClientNativeAuditRequest, Close-ClientNativeAudit
