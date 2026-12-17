#Requires -Version 7.0
# 仅供本机逐域审计复用连接和认证；不自动选择或运行任何业务操作。
Set-StrictMode -Version Latest
$script:ClientAuditSessions = @{}

function Get-AuditSession {
    param([string]$SessionId)
    if (-not $script:ClientAuditSessions.ContainsKey($SessionId)) {
        throw '审计会话不存在或已关闭。'
    }
    return $script:ClientAuditSessions[$SessionId]
}

function ConvertTo-AuditBaseUri {
    param([string]$Value)
    $uri = $null
    if (-not [uri]::TryCreate($Value, [UriKind]::Absolute, [ref]$uri) -or
        $uri.Scheme -notin @('http', 'https') -or
        $uri.DnsSafeHost -notin @('127.0.0.1', '::1') -or
        $uri.UserInfo -or $uri.Query -or $uri.Fragment -or $uri.AbsolutePath -ne '/') {
        throw 'launch 中的服务 URL 必须是 127.0.0.1 或 ::1 的 HTTP(S) 根地址。'
    }
    return $uri
}

function Resolve-AuditRequestUri {
    param([uri]$BaseUri, [string]$Path)
    # 只接受根相对路径；反斜线与网络路径会被 URI 解析器特殊处理。
    if (-not $Path.StartsWith('/') -or $Path.StartsWith('//') -or
        $Path.Contains('\') -or $Path.Contains('#') -or $Path -match '[\x00-\x20\x7f]') {
        throw 'Path 必须是以单个 / 开头、不含反斜线、片段或空白的本机路径。'
    }
    $uri = $null
    if (-not [uri]::TryCreate($BaseUri, $Path, [ref]$uri) -or
        $uri.Scheme -ne $BaseUri.Scheme -or $uri.Host -ne $BaseUri.Host -or
        $uri.Port -ne $BaseUri.Port -or $uri.UserInfo) {
        throw 'Path 不得改变本机服务的 authority。'
    }
    return $uri
}

function Send-AuditHttpRequest {
    param($Session, [uri]$Uri, [string]$Method, [string]$BodyText, [string]$Auth)
    $request = [System.Net.Http.HttpRequestMessage]::new([System.Net.Http.HttpMethod]::new($Method), $Uri)
    $response = $null
    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        if ($Method -eq 'POST') {
            $request.Content = [System.Net.Http.StringContent]::new($BodyText, [Text.Encoding]::UTF8, 'application/json')
        }
        if ($Auth -eq 'Game') {
            $request.Headers.Add('uid', $Session.Uid)
            $request.Headers.Add('secret', $Session.GameSecret)
        } elseif ($Auth -eq 'Admin') {
            $request.Headers.Authorization = [System.Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $Session.AdminToken)
        }
        $Session.RequestCount++
        $response = $Session.Client.SendAsync($request).GetAwaiter().GetResult()
        $responseText = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
        $json = $null
        try { $json = ConvertFrom-Json -InputObject $responseText -AsHashtable -ErrorAction Stop } catch { }
        # 不调用 EnsureSuccessStatusCode；4xx/5xx 和响应体是本轮审计事实。
        return [pscustomobject]@{ Status = [int]$response.StatusCode; Json = $json; Text = $responseText }
    } catch {
        # 不回显异常、请求头或正文；内部登录响应中可能含凭据。
        throw '本机审计 HTTP 请求失败（连接、超时或响应读取失败）。'
    } finally {
        $watch.Stop()
        $Session.ElapsedMs += $watch.Elapsed.TotalMilliseconds
        if ($null -ne $response) { $response.Dispose() }
        $request.Dispose()
    }
}

function Update-AuditGameLogin {
    param($Session)
    $Session.GameSecret = $null
    $Session.LoginCount++
    $uri = Resolve-AuditRequestUri $Session.GameUri '/account/login'
    $body = ConvertTo-Json -InputObject @{ uid = $Session.Uid; token = $Session.Uid } -Compress
    $result = Send-AuditHttpRequest $Session $uri 'POST' $body ''
    if ($result.Status -ne 200 -or $null -eq $result.Json -or
        $result.Json -isnot [System.Collections.IDictionary] -or
        $result.Json['result'] -ne 0 -or [string]$result.Json['uid'] -cne $Session.Uid -or
        [string]::IsNullOrWhiteSpace([string]$result.Json['secret']) -or
        [string]$result.Json['secret'] -match '[\x00-\x20\x7f]') {
        throw "本机 UID $($Session.Uid) 登录未返回对应会话（HTTP $($result.Status)）。"
    }
    $Session.GameSecret = [string]$result.Json['secret']
}

function New-ClientAuditSession {
    <#
    .SYNOPSIS
    从现有 launch.state.json 建立本机审计会话，仅返回不含凭据的随机 ID。
    .DESCRIPTION
    创建时不请求服务；Game/Admin 首次需要认证时才读取或获取对应凭据。
    Uid 默认为 1，联调 dev 服务时可按测试账号建立各自的会话。
    一个 PowerShell 进程内复用；结束一轮后务必调用 Close-ClientAuditSession。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$LaunchPath,
        [ValidatePattern('\A[A-Za-z0-9][A-Za-z0-9_.-]{0,63}\z')][string]$Uid = '1'
    )
    try {
        $fullPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($LaunchPath)
        $launch = [IO.File]::ReadAllText($fullPath) | ConvertFrom-Json -AsHashtable -ErrorAction Stop
        $gameUri = ConvertTo-AuditBaseUri ([string]$launch['gameUrl'])
        $adminUri = ConvertTo-AuditBaseUri ([string]$launch['manageUrl'])
        if ([string]::IsNullOrWhiteSpace([string]$launch['workDir'])) { throw 'workDir missing' }
        $workDir = [IO.Path]::GetFullPath([string]$launch['workDir'], [IO.Path]::GetDirectoryName($fullPath))
    } catch {
        throw '无法读取本机 launch 状态；需有效 workDir 及仅指向 127.0.0.1/::1 的 gameUrl/manageUrl 根地址。'
    }
    $handler = [System.Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseProxy = $false
    $handler.UseCookies = $false
    $client = [System.Net.Http.HttpClient]::new($handler, $true)
    $client.Timeout = [TimeSpan]::FromSeconds(10)
    $id = [guid]::NewGuid().ToString('N')
    $script:ClientAuditSessions[$id] = @{
        Client = $client; GameUri = $gameUri; AdminUri = $adminUri; Uid = $Uid
        AdminTokenPath = [IO.Path]::Combine($workDir, 'state', 'admin-token')
        GameSecret = $null; AdminToken = $null
        RequestCount = 0; LoginCount = 0; ElapsedMs = 0.0
    }
    return $id
}

function Invoke-ClientAuditRequest {
    <#
    .SYNOPSIS
    显式执行一条本机 Game/Admin GET 或 POST，返回 Status/Json/Text。
    .DESCRIPTION
    Body 可为待序列化对象或原始 JSON 字符串；POST 默认发送 {}，GET 不接收 Body。
    默认按需认证；Game 仅在 HTTP 401 后刷新登录并重试一次，Admin 不重试。
    不自动重定向；不根据 HTTP 200 推断业务成功。响应体由调用方按需裁剪输出。
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string]$SessionId,
        [Parameter(Mandatory)][ValidateSet('Game', 'Admin')][string]$Plane,
        [Parameter(Mandatory)][string]$Path,
        [ValidateSet('GET', 'POST')][string]$Method = 'POST',
        [AllowNull()][object]$Body,
        [switch]$NoAuth
    )
    $session = Get-AuditSession $SessionId
    $baseUri = if ($Plane -eq 'Game') { $session.GameUri } else { $session.AdminUri }
    $uri = Resolve-AuditRequestUri $baseUri $Path
    $bodyText = '{}'
    if ($PSBoundParameters.ContainsKey('Body')) {
        if ($Method -eq 'GET') { throw 'GET 不接收 Body；请把查询参数放在 Path 中。' }
        try {
            $bodyText = if ($Body -is [string]) { $Body } else { ConvertTo-Json -InputObject $Body -Depth 100 -Compress -ErrorAction Stop }
        } catch { throw '请求正文无法编码为 JSON。' }
    }
    $auth = ''
    if (-not $NoAuth) {
        $auth = $Plane
        if ($Plane -eq 'Game' -and $null -eq $session.GameSecret) {
            Update-AuditGameLogin $session
        } elseif ($Plane -eq 'Admin' -and $null -eq $session.AdminToken) {
            try {
                $token = [IO.File]::ReadAllText($session.AdminTokenPath).Trim()
                if ([string]::IsNullOrWhiteSpace($token) -or $token -match '[\x00-\x20\x7f]') { throw 'invalid token' }
                $session.AdminToken = $token
            } catch { throw '无法读取有效的本机管理凭据；未回显文件内容。' }
        }
    }
    $result = Send-AuditHttpRequest $session $uri $Method $bodyText $auth
    if (-not $NoAuth -and $Plane -eq 'Game' -and $result.Status -eq 401) {
        try { Update-AuditGameLogin $session } catch {
            # 刷新失败仍保留实际业务请求的 401 与响应体，不用内部认证错误覆盖它。
            return $result
        }
        $result = Send-AuditHttpRequest $session $uri $Method $bodyText $auth
    }
    return $result
}

function Get-ClientAuditSessionStats {
    <# .SYNOPSIS 返回实际 HTTP 尝试数（含登录和重试）、登录尝试数与累计请求毫秒；不含凭据。 #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$SessionId)
    $session = Get-AuditSession $SessionId
    return [pscustomobject]@{
        RequestCount = $session.RequestCount
        LoginCount = $session.LoginCount
        ElapsedMs = [Math]::Round($session.ElapsedMs, 3)
    }
}

function Close-ClientAuditSession {
    <# .SYNOPSIS 释放会话连接与模块内凭据引用；重复关闭安全且不输出对象。 #>
    [CmdletBinding()]
    param([Parameter(Mandatory)][string]$SessionId)
    if ($script:ClientAuditSessions.ContainsKey($SessionId)) {
        $session = $script:ClientAuditSessions[$SessionId]
        $session.Client.Dispose()
        $session.GameSecret = $null
        $session.AdminToken = $null
        $script:ClientAuditSessions.Remove($SessionId)
    }
}

$ExecutionContext.SessionState.Module.OnRemove = {
    foreach ($session in $script:ClientAuditSessions.Values) {
        $session.Client.Dispose()
        $session.GameSecret = $null
        $session.AdminToken = $null
    }
    $script:ClientAuditSessions.Clear()
}

Export-ModuleMember -Function New-ClientAuditSession, Invoke-ClientAuditRequest, Get-ClientAuditSessionStats, Close-ClientAuditSession
