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

function Get-DesktopReadMicros([long]$Started) {
    return [long][Math]::Floor(([Diagnostics.Stopwatch]::GetTimestamp() - $Started) *
        (1000000.0 / [Diagnostics.Stopwatch]::Frequency))
}

function Add-DesktopReadTiming([hashtable]$Timing, [string]$Key, $Data, [long]$DecodeUs) {
    $Timing.desktopJsonUs = ([long]$Timing.desktopJsonUs) + $DecodeUs
    $receipt = $Data.readTiming
    if ($null -eq $receipt -or $receipt.id -cne $Timing.id -or
        $Key -cnotin @('status','troop','inventory','buildingOverview','rlv2Overview','shop','replayIndex','gachaHistory','journeyOverview')) {
        return
    }
    # Keep only numerical facts. Do not copy arbitrary fields from a management response.
    $sample = @{id=$Timing.id}
    foreach ($field in @('queueUs','shardUs','responseJsonUs')) {
        $value = $receipt.$field
        if (($value -is [long] -or $value -is [int]) -and $value -ge 0) { $sample[$field] = $value }
    }
    foreach ($field in @('database','rules')) {
        $phase = $receipt.$field
        if ($phase.state -ceq 'measured' -and ($phase.micros -is [long] -or $phase.micros -is [int]) -and $phase.micros -ge 0) {
            $sample[$field] = @{state='measured';micros=$phase.micros}
        } elseif ($phase.state -ceq 'notRun') {
            $sample[$field] = @{state='notRun'}
        } else {
            $sample[$field] = @{state='unmeasured'}
        }
    }
    $Timing.partitions[$Key] = $sample
}

function Invoke-DesktopManageRequest($Session, [string]$Route, [hashtable]$Payload, [byte[]]$SaveBytes,
    [switch]$StrictEnvelope, [hashtable]$SaveTiming) {
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '本窗口的服务已停止。' }
    $verb = if ($null -ne $Payload -or $null -ne $SaveBytes) { 'POST' } else { 'GET' }
    $request = [Net.Http.HttpRequestMessage]::new($verb, $Route)
    try {
        if ($null -ne $Payload) {
            $json = ConvertTo-Json -InputObject $Payload -Depth 12 -WarningAction Stop -Compress
            $request.Content = [Net.Http.StringContent]::new($json,[Text.Encoding]::UTF8,'application/json')
        } elseif ($null -ne $SaveBytes) {
            $request.Content = [Net.Http.ByteArrayContent]::new($SaveBytes)
            $request.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new('application/json')
        }
        $timed = $null -ne $SaveTiming -and $verb -ceq 'GET' -and $Route -ceq 'players/1/partitions/status'
        if ($timed) { $request.Headers.Add('X-DTNext-Save-Trace', [string]$SaveTiming.id) }
        $response = $Session.Client.Send($request)
        try {
            if (-not $response.IsSuccessStatusCode) { throw "管理查询失败：HTTP $([int]$response.StatusCode)" }
            if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '请求期间服务已停止。' }
            $raw = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
            $parseStarted = if ($timed) { [Diagnostics.Stopwatch]::GetTimestamp() }
            if ($StrictEnvelope) {
                $body = ConvertFrom-Json -InputObject $raw -NoEnumerate
                if ($body -isnot [pscustomobject] -or $body.ok -isnot [bool] -or -not $body.ok -or
                    $null -eq $body.PSObject.Properties['data']) { throw '管理查询没有返回有效结果。' }
            } else {
                $body = $raw | ConvertFrom-Json
                if ($body.ok -ne $true) { throw '管理查询没有返回有效结果。' }
            }
            if ($timed) {
                Add-DesktopReadTiming $SaveTiming 'status' $body.data (Get-DesktopReadMicros $parseStarted)
            }
            return ,$body.data
        } finally { $response.Dispose() }
    } finally { $request.Dispose() }
}

# The catalog is bound to the service package at startup. Do not depend on a
# particular player existing yet: import-create may target an empty slot.
function Assert-DesktopSavePackage($Session, [string]$PackageHash) {
    if ($PackageHash -cnotmatch '\A[0-9a-f]{64}\z') { throw '内容包指纹无效，没有写入。' }
    try {
        $catalog = Invoke-DesktopManageRequest $Session 'catalog/items?limit=1' -StrictEnvelope
    } catch { throw '未能核对服务使用的资源版本，没有写入。请刷新本机服务。' }
    if ($catalog -isnot [pscustomobject] -or $catalog.contentHash -isnot [string] -or
        $catalog.contentHash -cne $PackageHash) {
        throw '服务与预览使用的资源版本不一致，没有写入。请切回原版本并刷新。'
    }
}

# Use only for independent small read-only projections from the bound local server.
function Invoke-DesktopManageReads($Session, [string[]]$Keys, [hashtable]$SaveTiming) {
    if ($Keys.Count -gt 8 -or ($Keys | Where-Object { $_ -notmatch '^[A-Za-z0-9]+$' })) {
        throw '无效的存档查询列表。'
    }
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '本窗口的服务已停止。' }
    $pending = [ordered]@{}
    $out = @{}
    try {
        foreach ($key in $Keys) {
            if ($pending.Contains($key)) { continue }
            $path = if ($key -ceq 'strongholdOverview') { 'players/1/stronghold/save' } else { "players/1/partitions/$key" }
            $request = $null
            if ($null -ne $SaveTiming -and $key -cne 'strongholdOverview') {
                $request = [Net.Http.HttpRequestMessage]::new('GET', $path)
                try {
                    $request.Headers.Add('X-DTNext-Save-Trace', [string]$SaveTiming.id)
                    $task = $Session.Client.SendAsync($request)
                } catch {
                    $request.Dispose()
                    throw
                }
            } else { $task = $Session.Client.GetAsync($path) }
            $pending[$key] = @{Task=$task;Request=$request}
        }
        foreach ($key in $pending.Keys) {
            try {
                $reply = $pending[$key].Task.GetAwaiter().GetResult()
                try {
                    if ($reply.IsSuccessStatusCode) {
                        $raw = $reply.Content.ReadAsStringAsync().GetAwaiter().GetResult()
                        $parseStarted = if ($null -ne $SaveTiming) { [Diagnostics.Stopwatch]::GetTimestamp() }
                        $body = $raw | ConvertFrom-Json
                        $decodeUs = if ($null -ne $SaveTiming) { Get-DesktopReadMicros $parseStarted }
                        if ($body.ok -eq $true -and $body.data.uid -ceq '1') {
                            if ($key -ceq 'strongholdOverview' -and $null -ne $body.data.seasons) {
                                $out[$key] = $body.data
                            } elseif ($body.data.key -ceq $key) {
                                $out[$key] = $body.data.json
                            }
                        }
                        if ($null -ne $SaveTiming) {
                            $matched = if ($body.ok -eq $true -and $body.data.uid -ceq '1' -and $body.data.key -ceq $key) { $body.data }
                            Add-DesktopReadTiming $SaveTiming $key $matched $decodeUs
                        }
                    }
                } finally { $reply.Dispose() }
            } catch {
                [Console]::Error.WriteLine("存档分区未能读取：$key")
            }
        }
    } finally {
        foreach ($sent in $pending.Values) {
            if ($null -ne $sent.Request) { $sent.Request.Dispose() }
        }
    }
    if (-not (Test-DesktopListener $Session.Port $Session.ProcessId)) { throw '请求期间服务已停止。' }
    return ,$out
}
