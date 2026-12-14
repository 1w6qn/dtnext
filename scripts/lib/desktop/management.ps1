#requires -Version 7.0
. (Join-Path $PSScriptRoot 'runtime-checks.ps1')

function Open-DesktopManageSession([string]$ServiceWork, [int]$ManagePort, [int]$ServiceId) {
    $repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
    $profiles = Join-Path $repo 'run/native-gpui/service'
    $work = [IO.Path]::GetFullPath($ServiceWork)
    if ($ManagePort -notin 1024..65535 -or $ServiceId -le 0 -or
        -not $work.StartsWith($profiles + '\',[StringComparison]::OrdinalIgnoreCase) -or
        -not (Test-DesktopListener $ManagePort $ServiceId)) {
        throw '本窗口启动的服务尚未就绪，不会查询其他实例。'
    }
    $tokenPath = Join-Path $work 'state/admin-token'
    if ((Get-Item -LiteralPath $tokenPath).Length -gt 4KB) { throw '管理凭据格式不正确。' }
    $token = [IO.File]::ReadAllText($tokenPath).Trim()
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseProxy = $false
    $client = [Net.Http.HttpClient]::new($handler)
    try {
        $client.BaseAddress = [Uri]"http://127.0.0.1:$ManagePort/admin/v1/"
        $client.Timeout = [TimeSpan]::FromSeconds(3)
        $client.DefaultRequestHeaders.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $token)
        return [pscustomobject]@{ Client=$client; Port=$ManagePort; ProcessId=$ServiceId }
    } catch {
        $client.Dispose()
        throw
    }
}

function Invoke-DesktopManageRequest($Session, [string]$Route, [hashtable]$Payload, [byte[]]$SaveBytes, [switch]$StrictEnvelope) {
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '本窗口的服务已停止。' }
    $verb = if ($null -ne $Payload -or $null -ne $SaveBytes) { 'POST' } else { 'GET' }
    $request = [Net.Http.HttpRequestMessage]::new($verb, $Route)
    try {
        if ($null -ne $Payload) {
            $json = ConvertTo-Json -InputObject $Payload -Compress
            $request.Content = [Net.Http.StringContent]::new($json,[Text.Encoding]::UTF8,'application/json')
        } elseif ($null -ne $SaveBytes) {
            $request.Content = [Net.Http.ByteArrayContent]::new($SaveBytes)
            $request.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new('application/json')
        }
        $response = $Session.Client.Send($request)
        try {
            if (-not $response.IsSuccessStatusCode) { throw "管理查询失败：HTTP $([int]$response.StatusCode)" }
            if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '请求期间服务已停止。' }
            $raw = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
            if ($StrictEnvelope) {
                $body = ConvertFrom-Json -InputObject $raw -NoEnumerate
                if ($body -isnot [pscustomobject] -or $body.ok -isnot [bool] -or -not $body.ok -or
                    $null -eq $body.PSObject.Properties['data']) { throw '管理查询没有返回有效结果。' }
            } else {
                $body = $raw | ConvertFrom-Json
                if ($body.ok -ne $true) { throw '管理查询没有返回有效结果。' }
            }
            return ,$body.data
        } finally { $response.Dispose() }
    } finally { $request.Dispose() }
}

# Use only for independent small read-only projections from the bound local server.
function Invoke-DesktopManageReads($Session, [string[]]$Keys) {
    if ($Keys.Count -gt 8 -or ($Keys | Where-Object { $_ -notmatch '^[A-Za-z0-9]+$' })) {
        throw '无效的存档查询列表。'
    }
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '本窗口的服务已停止。' }
    $pending = [ordered]@{}
    $out = @{}
    foreach ($key in $Keys) {
        if (-not $pending.Contains($key)) {
            $path = if ($key -ceq 'strongholdOverview') { 'players/1/stronghold/save' } else { "players/1/partitions/$key" }
            $pending[$key] = $Session.Client.GetAsync($path)
        }
    }
    foreach ($key in $pending.Keys) {
        try {
            $reply = $pending[$key].GetAwaiter().GetResult()
            try {
                if ($reply.IsSuccessStatusCode) {
                    $body = $reply.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
                    if ($body.ok -eq $true -and $body.data.uid -ceq '1') {
                        if ($key -ceq 'strongholdOverview' -and $null -ne $body.data.seasons) {
                            $out[$key] = $body.data
                        } elseif ($body.data.key -ceq $key) {
                            $out[$key] = $body.data.json
                        }
                    }
                }
            } finally { $reply.Dispose() }
        } catch {
            [Console]::Error.WriteLine("存档分区未能读取：$key")
        }
    }
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '请求期间服务已停止。' }
    return ,$out
}
