#requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidateSet('read','send','accept','reject','delete','alias')][string]$Kind,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string]$Uid,
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string]$Target,
    [AllowEmptyString()][ValidatePattern('^(?:[A-Fa-f0-9]{2}){0,128}$')][string]$AliasHex = ''
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $route = "players/$Uid/friends"
    $saved = $false
    if ($Kind -ne 'read') {
        if (!$Target -or $Uid -ceq $Target) { throw '好友 UID 无效。' }
        $payload = @{action=$Kind; target=$Target}
        if ($Kind -eq 'alias') { $payload.alias = [Text.UTF8Encoding]::new($false, $true).GetString([Convert]::FromHexString($AliasHex)) }
        $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Post, "$route/edit")
        try {
            if (!(Test-DesktopListener $session.Port $session.ProcessId)) { throw '本窗口的服务已停止。' }
            $request.Content = [Net.Http.StringContent]::new(($payload | ConvertTo-Json -Compress),[Text.Encoding]::UTF8,'application/json')
            $response = $session.Client.Send($request)
            try {
                $bodyText = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
                if ($bodyText.Length -gt 16KB) { throw '好友操作回执格式异常。' }
                $body = $bodyText | ConvertFrom-Json
                if (!$response.IsSuccessStatusCode -or $body.ok -ne $true -or $body.data.saved -ne $true) {
                    if ($body.error.msg -is [string] -and $body.error.msg.Length -lt 200) { throw $body.error.msg }
                    throw "好友操作失败：HTTP $([int]$response.StatusCode)。"
                }
                $saved = $true
            } finally { $response.Dispose() }
        } finally { $request.Dispose() }
    }
    $snapshot = $null
    try { $snapshot = Invoke-DesktopManageRequest $session $route }
    catch { if (!$saved) { throw } }
    @{serviceId=$ServiceId; saved=$saved; snapshot=$snapshot} | ConvertTo-Json -Compress -Depth 6
} finally { $session.Client.Dispose() }
