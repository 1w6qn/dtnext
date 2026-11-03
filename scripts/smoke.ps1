# M0 smoke: start server, verify protocol bytes and (optionally) the useItem module.
param(
    [int]$Port = 19100,
    [int]$FrozenTime = 1700000000,
    [string]$SeedSave = '',
    [string]$Package = ''
)
. (Join-Path $PSScriptRoot 'env.ps1')
$proj = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $proj 'target\release\dtnext.exe'
if (-not (Test-Path $bin)) { $bin = Join-Path $proj 'target\debug\dtnext.exe' }
if (-not (Test-Path $bin)) { throw "missing dtnext.exe; run scripts/build.ps1 first" }

function New-ServerArgs {
    $a = @('--listen', "127.0.0.1:$Port", '--frozen-time', "$FrozenTime")
    if ($SeedSave) { $a += @('--seed-save', $SeedSave) }
    if ($Package) { $a += @('--package', $Package) }
    return $a
}

# POST JSON and return @{ Status = <int>; Body = <string> } (4xx does not throw).
function Send-Json([string]$Path, [string]$Json, $Headers) {
    $p = @{
        Uri = "http://127.0.0.1:$Port$Path"
        Method = 'Post'
        Body = [System.Text.Encoding]::UTF8.GetBytes($Json)
        ContentType = 'application/json; charset=utf-8'
        UseBasicParsing = $true
    }
    if ($Headers) { $p.Headers = $Headers }
    try {
        $resp = Invoke-WebRequest @p
        return New-Object PSObject -Property @{ Status = [int]$resp.StatusCode; Body = $resp.Content }
    } catch [System.Net.WebException] {
        $detail = $_.ErrorDetails.Message
        if (-not $detail) {
            $reader = New-Object System.IO.StreamReader($_.Exception.Response.GetResponseStream())
            $detail = $reader.ReadToEnd()
        }
        return New-Object PSObject -Property @{ Status = [int]$_.Exception.Response.StatusCode; Body = $detail }
    }
}

$p = Start-Process -FilePath $bin -ArgumentList (New-ServerArgs) -PassThru -WindowStyle Hidden
try {
    $deadline = (Get-Date).AddSeconds(15)
    $r = $null
    do {
        if ($p.HasExited) { throw "server exited early: code $($p.ExitCode); port may be in use" }
        Start-Sleep -Milliseconds 100
        try { $r = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/general/v1/server_time" -UseBasicParsing -TimeoutSec 1 } catch { $r = $null }
    } while (-not $r -and (Get-Date) -lt $deadline)
    if (-not $r) { throw "server did not become ready" }

    $expect = '{"status":0,"msg":"OK","data":{"serverTime":' + $FrozenTime + ',"isHoliday":false}}'
    if ($r.Content -ne $expect) { throw "body mismatch: $($r.Content)" }

    $auth = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/auth/general/v1/server_time" -UseBasicParsing
    $expectAuth = '{"status":0,"type":"A","msg":"OK","data":{"serverTime":' + $FrozenTime + ',"isHoliday":false}}'
    if ($auth.Content -ne $expectAuth) { throw "auth body mismatch: $($auth.Content)" }

    # login (single mode: any non-empty token maps to fixed uid/secret)
    $loginBody = '{"token":"dev-token","clientVersion":"2.7.91"}'
    $login = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/account/login" -ContentType 'application/json' -Body ([System.Text.Encoding]::UTF8.GetBytes([string]$loginBody))
    if ($login.result -ne 0) { throw "login failed: $($login | ConvertTo-Json -Compress)" }
    if (-not $login.uid -or -not $login.secret) { throw "login missing uid/secret" }
    if ($login.majorVersion -ne "446") { throw "login majorVersion mismatch: $($login.majorVersion)" }

    # full sync
    $headers = @{ uid = [string]$login.uid; secret = [string]$login.secret; seqnum = "1" }
    $sync = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/account/syncData" -ContentType 'application/json' -Headers $headers -Body ([System.Text.Encoding]::UTF8.GetBytes('{"platform":2}'))
    if ($sync.result -ne 0) { throw "syncData result: $($sync.result)" }
    if ($sync.ts -ne $FrozenTime) { throw "syncData ts: $($sync.ts)" }
    if ($null -eq $sync.user.status.nickName) { throw "syncData user.status.nickName missing" }
    if ($sync.user.pushFlags.status -ne $sync.ts) { throw "pushFlags.status != ts" }
    if ($null -eq $sync.playerDataDelta.modified) { throw "playerDataDelta.modified missing" }

    # status sync (empty delta + ts)
    $statusSync = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/account/syncStatus" -ContentType 'application/json' -Headers $headers -Body ([System.Text.Encoding]::UTF8.GetBytes('{}'))
    if ($statusSync.ts -ne $FrozenTime) { throw "syncStatus ts: $($statusSync.ts)" }
    if ($null -eq $statusSync.playerDataDelta.modified) { throw "syncStatus modified missing" }

    # push message sync (now/next window)
    $push = Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/account/syncPushMessage" -ContentType 'application/json' -Headers $headers -Body ([System.Text.Encoding]::UTF8.GetBytes('{}'))
    if ($push.now -ne $FrozenTime) { throw "syncPushMessage now: $($push.now)" }
    if ($push.next -ne ($FrozenTime + 60)) { throw "syncPushMessage next: $($push.next)" }

    $moduleNote = ''
    if ($SeedSave -and $Package) {
        # module #1: useItem (real table lookup + state mutation + delta + cache invalidation)
        $before = [int]$sync.user.inventory.'30011'
        if ($before -lt 3) { throw "seed save has too few 30011: $before" }
        $used = Send-Json '/user/useItem' '{"itemId":"30011","count":3}' $headers
        if ($used.Status -ne 200) { throw "useItem status: $($used.Status) body=$($used.Body)" }
        $usedBody = $used.Body | ConvertFrom-Json
        if ($usedBody.playerDataDelta.modified.inventory.'30011' -ne ($before - 3)) {
            throw "useItem delta: $($used.Body)"
        }
        $after = Send-Json '/account/syncData' '{"platform":2}' $headers
        $afterBody = $after.Body | ConvertFrom-Json
        if ($afterBody.user.inventory.'30011' -ne ($before - 3)) {
            throw "useItem full sync mismatch: $($afterBody.user.inventory.'30011')"
        }
        $poor = Send-Json '/user/useItem' '{"itemId":"30011","count":999999}' $headers
        if ($poor.Status -ne 400) { throw "insufficient status: $($poor.Status)" }
        $poorBody = $poor.Body | ConvertFrom-Json
        if ($poorBody.code -ne 'BAD_REQUEST' -or $poorBody.status -ne 1) { throw "insufficient body: $($poor.Body)" }
        $unknown = Send-Json '/user/useItem' '{"itemId":"no_such_item","count":1}' $headers
        if ($unknown.Status -ne 400) { throw "unknown item status: $($unknown.Status)" }
        $noAuth = Send-Json '/user/useItem' '{"itemId":"30011","count":1}' $null
        if ($noAuth.Status -ne 401) { throw "no auth status: $($noAuth.Status)" }
        $moduleNote = "; useItem ok ($before -> $($before - 3))"
    }

    Write-Output "SMOKE OK: server_time byte-identical; login result=0 uid=$($login.uid); syncData/syncStatus/syncPushMessage ok$moduleNote"
}
finally {
    if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
