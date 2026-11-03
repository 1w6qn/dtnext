$ErrorActionPreference = 'Stop'
$base = 'http://127.0.0.1:19101'
for ($i = 0; $i -lt 60; $i++) {
    try { Invoke-WebRequest -Uri ($base + '/general/v1/server_time') -UseBasicParsing -TimeoutSec 1 | Out-Null; break }
    catch { Start-Sleep -Milliseconds 200 }
}
function PostJson([string]$path, [string]$json, $headers) {
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    $p = @{ Uri = ($base + $path); Method = 'Post'; Body = $bytes; ContentType = 'application/json; charset=utf-8'; UseBasicParsing = $true }
    if ($headers) { $p.Headers = $headers }
    try {
        $resp = Invoke-WebRequest @p
        return New-Object PSObject -Property @{ Status = [int]$resp.StatusCode; Body = $resp.Content }
    } catch [System.Net.WebException] {
        $response = $_.Exception.Response
        $status = [int]$response.StatusCode
        $content = $_.ErrorDetails.Message
        if (-not $content) {
            $reader = New-Object System.IO.StreamReader($response.GetResponseStream())
            $content = $reader.ReadToEnd()
        }
        return New-Object PSObject -Property @{ Status = $status; Body = $content }
    }
}

$login = PostJson '/account/login' '{"token":"smoke"}' $null
$loginJson = $login.Body | ConvertFrom-Json
Write-Output ("login: status=" + $login.Status + " result=" + $loginJson.result + " uid=" + $loginJson.uid + " secret=" + $loginJson.secret)
$h = @{ uid = [string]$loginJson.uid; secret = [string]$loginJson.secret }

$before = (PostJson '/account/syncData' '{}' $h).Body | ConvertFrom-Json
Write-Output ("before: inventory 30011 = " + $before.user.inventory.'30011')

$r = PostJson '/user/useItem' '{"itemId":"30011","count":3}' $h
$use = $r.Body | ConvertFrom-Json
Write-Output ("useItem: status=" + $r.Status + " items=" + $use.items.Count + " delta inventory 30011 = " + $use.playerDataDelta.modified.inventory.'30011')

$after = (PostJson '/account/syncData' '{}' $h).Body | ConvertFrom-Json
Write-Output ("after: inventory 30011 = " + $after.user.inventory.'30011')

$bad = PostJson '/user/useItem' '{"itemId":"30011","count":999999}' $h
Write-Output ("insufficient: status=" + $bad.Status + " body=" + $bad.Body)
$unknown = PostJson '/user/useItem' '{"itemId":"no_such_item","count":1}' $h
Write-Output ("unknown: status=" + $unknown.Status + " body=" + $unknown.Body)
$zero = PostJson '/user/useItem' '{"itemId":"30011","count":0}' $h
Write-Output ("zero: status=" + $zero.Status + " body=" + $zero.Body)
$noauth = PostJson '/user/useItem' '{"itemId":"30011","count":1}' $null
Write-Output ("noauth: status=" + $noauth.Status + " body=" + $noauth.Body)
$garbage = PostJson '/user/useItem' 'not json' $h
Write-Output ("garbage: status=" + $garbage.Status + " body=" + $garbage.Body)
