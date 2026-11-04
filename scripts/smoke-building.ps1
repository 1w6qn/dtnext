# M2 smoke: POST /building/sync (gzip + identity + cache + isolation + passive accrual).
#
# Starts a dev-auth server (frozen_time AFTER the seed save timestamps), then:
#   1) gzip request: HTTP 200, Content-Encoding: gzip, body magic 1f 8b; gunzip via
#      .NET GZipStream; JSON has ts, playerDataDelta.modified.building with
#      status/chars/roomSlots/rooms/furniture; building.chars non-empty; rooms has
#      MANUFACTURE/TRADING/MEETING/HIRE; identity size in [100000, 300000] bytes.
#   2) every numeric completeWorkTime under building.rooms is -1 or >= ts; and
#      playerDataDelta.modified.event.building is a number > ts.
#   2b) passive accrual: labor.lastUpdateTime == ts, working char ap clamps to 0,
#      dorm char ap stays at 8640000, favor baseline (lastFavorAddTime) == ts but
#      first sync has no troop delta; syncData user confirms the same values.
#   3) cache: repeat the identical gzip request; gunzipped bytes are byte-identical.
#   4) non-gzip request: HTTP 200, no Content-Encoding, JSON equivalent to (1).
#   5) isolation: bob building sync works; alice useItem 30011 goes 728 -> 725,
#      bob stays 728 (same check as smoke-multi, kept small).
#   6) wrong secret on /building/sync -> 401; empty login token -> result 3.
#   7) settleManufacture: alice (after the far-future sync) settles slot_25 with
#      supplement=0 -> supplement field 1, room stopped (state 0, formulaId ""),
#      inventory 3003 +99 (seed 26 unsold + 73 accrued); carol (fresh uid) settles
#      with supplement=1 -> free-recipe refill remainSolutionCnt 99, outputSolutionCnt
#      0, processPoint 0, inventory 3003 +99; bad secret and no auth -> 401; settle
#      stays identity JSON (no gzip/ts), {} settles 0 rooms, invalid JSON -> 400 and
#      supplement counts the requested slot list length (unknown slotId skipped).
#
# Pure ASCII (Windows PowerShell 5.1 reads BOM-less files as ANSI).
# The server always gets Stop-Process in finally.

param(
    [int]$Port = 19140,
    [long]$FrozenTime = 1760000000,
    [string]$SeedSave = 'D:/develop/DoctorateTs/data/user/databases/1.json',
    [string]$Package = 'data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793',
    [string]$Exe = 'target/debug/dtnext.exe',
    [switch]$KeepLogs
)
$ErrorActionPreference = 'Stop'

try { Add-Type -AssemblyName System.IO.Compression | Out-Null } catch { }

$proj = Split-Path -Parent $PSScriptRoot
if ([System.IO.Path]::IsPathRooted($Exe)) { $bin = $Exe } else { $bin = Join-Path $proj $Exe }
if (-not (Test-Path $bin)) { throw "missing server exe: $bin (script does not build; run scripts/build.ps1 first)" }
if ([System.IO.Path]::IsPathRooted($Package)) { $pkgPath = $Package } else { $pkgPath = Join-Path $proj $Package }
if ([System.IO.Path]::IsPathRooted($SeedSave)) { $seedPath = $SeedSave } else { $seedPath = Join-Path $proj $SeedSave }

$logDir = Join-Path $proj 'tmp\logs-smoke-building'
$cfgPath = Join-Path $proj 'tmp\smoke-building.toml'
$outLog = Join-Path $proj 'tmp\smoke-building-server.out'
$errLog = Join-Path $proj 'tmp\smoke-building-server.err'

function Write-Step([string]$Text) { Write-Output ("> " + $Text) }

function Assert-True($Cond, [string]$Message) {
    if (-not $Cond) { throw ("ASSERT FAILED: " + $Message) }
}

function Assert-Num($Value, [double]$Expected, [string]$Message) {
    if (-not (Test-Number $Value)) { throw ("ASSERT FAILED: " + $Message + ": not numeric (" + $Value + ")") }
    if ([math]::Abs([double]$Value - $Expected) -gt 0.000001) {
        throw ("ASSERT FAILED: " + $Message + " = " + $Value + " (expected " + $Expected + ")")
    }
}

function Read-SharedText([string]$Path) {
    if (-not (Test-Path $Path)) { return '' }
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try { $sr = New-Object System.IO.StreamReader($fs); return $sr.ReadToEnd() } finally { $fs.Dispose() }
}

function Write-LogTail([string]$Path) {
    $text = Read-SharedText $Path
    if (-not $text) { Write-Output '(empty)'; return }
    Write-Output (($text -split "\r?\n") | Select-Object -Last 10)
}

function Body-Snippet([byte[]]$Bytes) {
    $text = [System.Text.Encoding]::UTF8.GetString($Bytes)
    if ($text.Length -gt 160) { $text = $text.Substring(0, 160) + '...' }
    return ($text -replace "\s+", ' ')
}

function Assert-PortFree([int]$Port) {
    $c = New-Object System.Net.Sockets.TcpClient
    $inUse = $false
    try {
        $task = $c.ConnectAsync('127.0.0.1', $Port)
        if ($task.Wait(300) -and $c.Connected) { $inUse = $true }
    } catch {
        $inUse = $false
    } finally {
        $c.Dispose()
    }
    if ($inUse) { throw "port $Port already in use; stop the stale server first" }
}

function Test-Number($Value) {
    $ok = ($Value -is [int]) -or ($Value -is [long]) -or ($Value -is [double]) -or ($Value -is [single]) -or ($Value -is [decimal])
    return $ok
}

# POST a request and capture raw response bytes (no automatic gzip decoding).
function Send-Raw([string]$Path, [string]$Json, $Headers) {
    $req = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:$Port$Path")
    $req.Method = 'POST'
    $req.ContentType = 'application/json; charset=utf-8'
    $req.AutomaticDecompression = [System.Net.DecompressionMethods]::None
    $req.Timeout = 10000
    $req.ReadWriteTimeout = 10000
    if ($Headers) {
        foreach ($k in $Headers.Keys) { $req.Headers.Add([string]$k, [string]$Headers[$k]) }
    }
    $bodyBytes = [System.Text.Encoding]::UTF8.GetBytes($Json)
    $req.ContentLength = $bodyBytes.Length
    $rs = $req.GetRequestStream()
    try { $rs.Write($bodyBytes, 0, $bodyBytes.Length) } finally { $rs.Dispose() }

    $resp = $null
    try {
        $resp = $req.GetResponse()
    } catch [System.Net.WebException] {
        $resp = $_.Exception.Response
        if (-not $resp) { throw ("transport error on " + $Path + ": " + $_.Exception.Message) }
    }
    $status = [int]$resp.StatusCode
    $encoding = [string]$resp.Headers['Content-Encoding']
    $ms = New-Object System.IO.MemoryStream
    $stream = $resp.GetResponseStream()
    try { $stream.CopyTo($ms) } finally { $stream.Dispose(); $resp.Dispose() }
    return New-Object PSObject -Property @{ Status = $status; Bytes = $ms.ToArray(); ContentEncoding = $encoding }
}

# System.IO.Compression is loaded above; keep the helper independent of PS version.
function Expand-Gzip([byte[]]$Data) {
    $in = New-Object System.IO.MemoryStream
    $in.Write($Data, 0, $Data.Length)
    $in.Position = 0
    $gz = New-Object System.IO.Compression.GZipStream($in, [System.IO.Compression.CompressionMode]::Decompress)
    $out = New-Object System.IO.MemoryStream
    try { $gz.CopyTo($out) } finally { $gz.Dispose(); $in.Dispose() }
    return $out.ToArray()
}

function Get-JsonChild($Obj, [string]$Name, [string]$Ctx) {
    if ($null -eq $Obj) { throw ("missing " + $Ctx + "." + $Name + " (parent is null)") }
    $prop = $Obj.PSObject.Properties[$Name]
    if ($null -eq $prop) { throw ("missing " + $Ctx + "." + $Name) }
    return $prop.Value
}

function Parse-JsonBytes([byte[]]$Bytes, [string]$Ctx) {
    $text = [System.Text.Encoding]::UTF8.GetString($Bytes)
    try { return ($text | ConvertFrom-Json) } catch { throw ("invalid JSON in " + $Ctx + ": " + $_.Exception.Message) }
}

# Structural JSON equality (property order and number representation may differ).
function Compare-Json($A, $B, [string]$Path) {
    $aNull = $null -eq $A
    $bNull = $null -eq $B
    if ($aNull -and $bNull) { return }
    if ($aNull -or $bNull) { throw ("JSON mismatch at " + $Path + ": null vs non-null") }

    $aIsObj = $A -is [System.Management.Automation.PSCustomObject]
    $bIsObj = $B -is [System.Management.Automation.PSCustomObject]
    if ($aIsObj -or $bIsObj) {
        if (-not ($aIsObj -and $bIsObj)) { throw ("JSON type mismatch at " + $Path) }
        $ap = @($A.PSObject.Properties)
        $bp = @($B.PSObject.Properties)
        if ($ap.Count -ne $bp.Count) {
            throw ("JSON object key count mismatch at " + $Path + " (" + $ap.Count + " vs " + $bp.Count + ")")
        }
        foreach ($p in $ap) {
            $q = $B.PSObject.Properties[$p.Name]
            if ($null -eq $q) { throw ("JSON missing key at " + $Path + "." + $p.Name) }
            Compare-Json $p.Value $q.Value ($Path + "." + $p.Name)
        }
        return
    }

    $aIsArr = $A -is [System.Array]
    $bIsArr = $B -is [System.Array]
    if ($aIsArr -or $bIsArr) {
        if (-not ($aIsArr -and $bIsArr)) { throw ("JSON type mismatch at " + $Path) }
        if ($A.Count -ne $B.Count) {
            throw ("JSON array length mismatch at " + $Path + " (" + $A.Count + " vs " + $B.Count + ")")
        }
        for ($i = 0; $i -lt $A.Count; $i++) { Compare-Json $A[$i] $B[$i] ($Path + "[" + $i + "]") }
        return
    }

    if ((Test-Number $A) -and (Test-Number $B)) {
        if ([double]$A -ne [double]$B) { throw ("JSON number mismatch at " + $Path + ": " + $A + " vs " + $B) }
        return
    }
    if ($A -ne $B) { throw ("JSON value mismatch at " + $Path + ": " + $A + " vs " + $B) }
}

# Every numeric completeWorkTime under building.rooms must be -1 or >= ts.
function Check-CompleteWorkTimes($Node, [string]$Path, [long]$Ts) {
    $count = 0
    if ($null -eq $Node) { return 0 }
    if ($Node -is [System.Management.Automation.PSCustomObject]) {
        foreach ($p in $Node.PSObject.Properties) {
            $v = $p.Value
            if ($p.Name -eq 'completeWorkTime' -and (Test-Number $v)) {
                $count = $count + 1
                $n = [long]$v
                if ($n -ne -1 -and $n -lt $Ts) {
                    throw ("past completeWorkTime at " + $Path + "." + $p.Name + " = " + $n + " (< ts " + $Ts + ")")
                }
            } elseif ($v -is [System.Management.Automation.PSCustomObject]) {
                $count = $count + (Check-CompleteWorkTimes $v ($Path + "." + $p.Name) $Ts)
            } elseif ($v -is [System.Array]) {
                for ($i = 0; $i -lt $v.Count; $i++) {
                    $count = $count + (Check-CompleteWorkTimes $v[$i] ($Path + "." + $p.Name + "[" + $i + "]") $Ts)
                }
            }
        }
    } elseif ($Node -is [System.Array]) {
        for ($i = 0; $i -lt $Node.Count; $i++) {
            $count = $count + (Check-CompleteWorkTimes $Node[$i] ($Path + "[" + $i + "]") $Ts)
        }
    }
    return $count
}

function Login([string]$Token) {
    $r = Send-Raw '/account/login' ('{"token":' + (ConvertTo-Json $Token -Compress) + '}') $null
    if ($r.Status -ne 200) { throw "login $Token status $($r.Status)" }
    return (Parse-JsonBytes $r.Bytes 'login')
}

function Start-Server {
    Remove-Item -Force $outLog, $errLog -ErrorAction SilentlyContinue
    return Start-Process -FilePath $bin -ArgumentList @('--config', $cfgPath) -WorkingDirectory $proj -PassThru -WindowStyle Hidden -RedirectStandardOutput $outLog -RedirectStandardError $errLog
}

function Wait-Ready($Proc, [int]$TimeoutSec) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    do {
        if ($Proc.HasExited) { throw "server exited early: code $($Proc.ExitCode)" }
        Start-Sleep -Milliseconds 100
        $r = $null
        try { $r = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/general/v1/server_time" -UseBasicParsing -TimeoutSec 1 } catch { $r = $null }
    } while (-not $r -and (Get-Date) -lt $deadline)
    if (-not $r) { throw "server not ready within $($TimeoutSec)s" }
}

$fail = $null
$summary = ''
$server = $null
$startupMs = 0
$gzipMs = 0
$identityMs = 0

try {
    Assert-PortFree $Port
    Write-Step "exe: $bin"
    Write-Step "clean $logDir and $cfgPath"
    Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
    Remove-Item -Force $cfgPath, $outLog, $errLog -ErrorAction SilentlyContinue

    $cfg = @"
listen = "127.0.0.1:$Port"
shards = 4
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
frozen_time = $FrozenTime
log_dir = "$($logDir.Replace('\', '/'))"
max_players_per_shard = 8
seed_save = "$($seedPath.Replace('\', '/'))"
package = "$($pkgPath.Replace('\', '/'))"
snapshot_interval_ms = 0
"@
    Set-Content -Path $cfgPath -Value $cfg -Encoding UTF8

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $server = Start-Server
    Wait-Ready $server 20
    $sw.Stop()
    $startupMs = $sw.ElapsedMilliseconds
    Write-Step "server ready in $startupMs ms"

    $alice = Login 'alice'
    $bob = Login 'bob'
    Assert-True ($alice.result -eq 0 -and $alice.uid -eq 'alice') "alice login: $($alice | ConvertTo-Json -Compress)"
    Assert-True ($bob.result -eq 0 -and $bob.uid -eq 'bob') "bob login: $($bob | ConvertTo-Json -Compress)"
    Assert-True ($alice.secret -eq '1') "dev secret mismatch: $($alice.secret)"

    $authAlice = @{ uid = 'alice'; secret = '1'; seqnum = '1' }
    $authBob = @{ uid = 'bob'; secret = '1'; seqnum = '1' }

    # ---- 1) gzip building sync + shape assertions ---------------------------
    Write-Step 'building/sync: gzip request'
    $gzipHeaders = @{ uid = 'alice'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $swG = [System.Diagnostics.Stopwatch]::StartNew()
    $gz1 = Send-Raw '/building/sync' '{}' $gzipHeaders
    $swG.Stop()
    $gzipMs = $swG.ElapsedMilliseconds
    Assert-True ($gz1.Status -eq 200) "gzip building/sync status $($gz1.Status) (body: $(Body-Snippet $gz1.Bytes))"
    Assert-True ($gz1.ContentEncoding -match 'gzip') "missing Content-Encoding: gzip (got '$($gz1.ContentEncoding)')"
    Assert-True ($gz1.Bytes.Length -ge 2 -and $gz1.Bytes[0] -eq 0x1f -and $gz1.Bytes[1] -eq 0x8b) 'gzip body magic is not 1f 8b'
    $identityBytes = Expand-Gzip $gz1.Bytes
    $identityLen = $identityBytes.Length
    Assert-True ($identityLen -ge 100000 -and $identityLen -le 300000) "identity size $identityLen outside [100000, 300000]"

    $body = Parse-JsonBytes $identityBytes 'building/sync gzip body'
    $ts = Get-JsonChild $body 'ts' 'body'
    Assert-True (Test-Number $ts) "ts is not numeric"
    $ts = [long]$ts
    Assert-True ($ts -gt 0) "ts not > 0: $ts"

    $delta = Get-JsonChild $body 'playerDataDelta' 'body'
    $modified = Get-JsonChild $delta 'modified' 'playerDataDelta'
    $building = Get-JsonChild $modified 'building' 'modified'
    foreach ($key in @('status', 'chars', 'roomSlots', 'rooms', 'furniture')) {
        $null = Get-JsonChild $building $key 'building'
    }
    $charCount = @($building.chars.PSObject.Properties).Count
    Assert-True ($charCount -gt 0) "building.chars is empty"
    foreach ($roomType in @('MANUFACTURE', 'TRADING', 'MEETING', 'HIRE')) {
        if ($null -eq $building.rooms.PSObject.Properties[$roomType]) {
            throw ("building.rooms missing room type " + $roomType)
        }
    }
    Write-Step "gzip ok: identity $identityLen B, wire $($gz1.Bytes.Length) B, $gzipMs ms, chars=$charCount"

    # ---- 2) no past completeWorkTime; event scheduler in the future ---------
    $cwCount = Check-CompleteWorkTimes $building.rooms 'building.rooms' $ts
    if ($cwCount -eq 0) { Write-Output 'WARN: no numeric completeWorkTime found under building.rooms' }
    $event = Get-JsonChild $modified 'event' 'modified'
    $eventBuilding = Get-JsonChild $event 'building' 'modified.event'
    Assert-True (Test-Number $eventBuilding) "modified.event.building is not numeric"
    Assert-True ([long]$eventBuilding -gt $ts) "modified.event.building $eventBuilding not > ts $ts"
    Write-Step "time rules ok: completeWorkTime values=$cwCount, event.building=$eventBuilding, ts=$ts"

    # ---- 2b) passive accrual: labor / AP / favor baselines advance ----------
    # Seed save timestamps are 1,737,728,926; frozen time is later, so the first
    # /building/sync consumes the elapsed time: labor timestamp moves to ts (value
    # is already capped), working chars clamp to ap=0, dorm chars stay at 8,640,000,
    # and favor only records the baseline (no troop delta on the first sync).
    Write-Step 'passive accrual: labor/AP/favor baselines after first sync'
    $labor = Get-JsonChild $building.status 'labor' 'building.status'
    $laborTs = Get-JsonChild $labor 'lastUpdateTime' 'building.status.labor'
    Assert-Num $laborTs ([double]$ts) 'labor.lastUpdateTime should advance to ts'
    $laborValue = [long](Get-JsonChild $labor 'value' 'building.status.labor')
    $laborMax = [long](Get-JsonChild $labor 'maxValue' 'building.status.labor')
    Assert-True ($laborValue -le $laborMax) "labor.value $laborValue exceeds maxValue $laborMax"
    $workAp = [double]$building.chars.'11'.ap
    Assert-Num $workAp 0 'working char 11 ap must clamp to 0'
    Assert-Num ([double]$building.chars.'19'.ap) 8640000 'dorm char 19 ap must stay at 8640000'
    Assert-Num ([double]$building.chars.'11'.lastApAddTime) ([double]$ts) 'char 11 lastApAddTime must advance to ts'
    Assert-Num ([double]$building.chars.'193'.lastFavorAddTime) ([double]$ts) 'char 193 lastFavorAddTime baseline must be ts'
    $troopDelta = $modified.PSObject.Properties['troop']
    Assert-True ($null -eq $troopDelta) 'first sync only establishes the favor baseline (no troop delta)'

    $syncPassive = Send-Raw '/account/syncData' '{"platform":2}' $authAlice
    Assert-True ($syncPassive.Status -eq 200) "passive syncData status $($syncPassive.Status)"
    $syncPassiveBody = Parse-JsonBytes $syncPassive.Bytes 'passive syncData'
    $userLabor = $syncPassiveBody.user.building.status.labor
    Assert-Num ([double]$userLabor.lastUpdateTime) ([double]$ts) 'syncData labor.lastUpdateTime must equal ts'
    Assert-Num ([double]$syncPassiveBody.user.troop.chars.'193'.favorPoint) 25570 'favor must stay unchanged on first sync'
    Write-Step "passive ok: labor=$laborValue/$laborMax, workAp=$workAp, dormAp=8640000, favorBaseline=$ts"

    # ---- 3) cache: identical request must replay identical bytes ------------
    Write-Step 'building/sync: repeat request (cache)'
    $gz2 = Send-Raw '/building/sync' '{}' $gzipHeaders
    Assert-True ($gz2.Status -eq 200) "cached building/sync status $($gz2.Status)"
    Assert-True ($gz2.ContentEncoding -match 'gzip') "cached response missing Content-Encoding: gzip"
    $identityBytes2 = Expand-Gzip $gz2.Bytes
    $cacheOk = ($identityBytes.Length -eq $identityBytes2.Length)
    if ($cacheOk) {
        for ($i = 0; $i -lt $identityBytes.Length; $i++) {
            if ($identityBytes[$i] -ne $identityBytes2[$i]) { $cacheOk = $false; break }
        }
    }
    Assert-True $cacheOk "cache: gunzipped bytes differ between identical /building/sync requests"
    Write-Step "cache ok: identical gunzipped bytes ($identityLen B)"

    # ---- 4) identity response is JSON-equivalent ----------------------------
    Write-Step 'building/sync: identity request (no Accept-Encoding)'
    $swI = [System.Diagnostics.Stopwatch]::StartNew()
    $idr = Send-Raw '/building/sync' '{}' $authAlice
    $swI.Stop()
    $identityMs = $swI.ElapsedMilliseconds
    Assert-True ($idr.Status -eq 200) "identity building/sync status $($idr.Status)"
    Assert-True ([string]::IsNullOrEmpty($idr.ContentEncoding)) "identity response has Content-Encoding '$($idr.ContentEncoding)'"
    Assert-True (-not ($idr.Bytes.Length -ge 2 -and $idr.Bytes[0] -eq 0x1f -and $idr.Bytes[1] -eq 0x8b)) 'identity response body has gzip magic'
    $identityLen2 = $idr.Bytes.Length
    Assert-True ($identityLen2 -ge 100000 -and $identityLen2 -le 300000) "identity response size $identityLen2 outside [100000, 300000]"
    $identityJson = Parse-JsonBytes $idr.Bytes 'building/sync identity body'
    Compare-Json $body $identityJson 'root'
    Assert-True ($identityJson.ts -eq $ts) "identity ts $($identityJson.ts) != gzip ts $ts"
    Write-Step "identity ok: $identityLen2 B, $identityMs ms, JSON equivalent to gzip body"

    # ---- 5) bob sync + alice/bob isolation (useItem 30011) ------------------
    Write-Step 'isolation: bob building/sync + alice useItem 30011'
    $bobGzipHeaders = @{ uid = 'bob'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $bobGz = Send-Raw '/building/sync' '{}' $bobGzipHeaders
    Assert-True ($bobGz.Status -eq 200) "bob building/sync status $($bobGz.Status)"
    $bobBody = Parse-JsonBytes (Expand-Gzip $bobGz.Bytes) 'bob building/sync'
    $bobTs = Get-JsonChild $bobBody 'ts' 'bob body'
    Assert-True (Test-Number $bobTs) 'bob building/sync ts is not numeric'
    Assert-True ($null -ne (Get-JsonChild (Get-JsonChild $bobBody 'playerDataDelta' 'bob body') 'modified' 'bob delta')) 'bob building/sync missing playerDataDelta.modified'

    $syncA0 = Send-Raw '/account/syncData' '{"platform":2}' $authAlice
    Assert-True ($syncA0.Status -eq 200) "alice syncData status $($syncA0.Status)"
    $syncA0Body = Parse-JsonBytes $syncA0.Bytes 'alice syncData'
    $aliceInv = [int]$syncA0Body.user.inventory.'30011'
    Assert-True ($aliceInv -eq 728) "alice inventory 30011 = $aliceInv (expected 728 from seed save)"

    $use = Send-Raw '/user/useItem' '{"itemId":"30011","instId":null,"count":3}' $authAlice
    Assert-True ($use.Status -eq 200) "alice useItem status $($use.Status): $(Body-Snippet $use.Bytes)"
    $useBody = Parse-JsonBytes $use.Bytes 'alice useItem'
    $aliceDelta = [int]$useBody.playerDataDelta.modified.inventory.'30011'
    Assert-True ($aliceDelta -eq 725) "useItem delta 30011 = $aliceDelta (expected 725)"

    $syncA1 = Send-Raw '/account/syncData' '{"platform":2}' $authAlice
    Assert-True ($syncA1.Status -eq 200) "alice syncData after useItem status $($syncA1.Status)"
    $syncA1Body = Parse-JsonBytes $syncA1.Bytes 'alice syncData after useItem'
    $aliceInvAfter = [int]$syncA1Body.user.inventory.'30011'
    Assert-True ($aliceInvAfter -eq 725) "alice inventory after useItem = $aliceInvAfter (expected 725)"

    $syncB = Send-Raw '/account/syncData' '{"platform":2}' $authBob
    Assert-True ($syncB.Status -eq 200) "bob syncData status $($syncB.Status)"
    $syncBBody = Parse-JsonBytes $syncB.Bytes 'bob syncData'
    $bobInv = [int]$syncBBody.user.inventory.'30011'
    Assert-True ($bobInv -eq 728) "bob inventory 30011 = $bobInv (expected 728)"

    # ---- 6) unauth cases ----------------------------------------------------
    Write-Step 'unauth: wrong secret + empty login token'
    $wrong = Send-Raw '/building/sync' '{}' @{ uid = 'alice'; secret = 'wrong'; seqnum = '1' }
    Assert-True ($wrong.Status -eq 401) "wrong secret building/sync status $($wrong.Status) (expected 401)"
    $emptyLogin = Send-Raw '/account/login' '{"token":""}' $null
    Assert-True ($emptyLogin.Status -eq 200) "empty-token login status $($emptyLogin.Status)"
    $emptyBody = Parse-JsonBytes $emptyLogin.Bytes 'empty-token login'
    Assert-True ([int]$emptyBody.result -eq 3) "empty-token login result $($emptyBody.result) (expected 3)"

    # ---- 7) settleManufacture: stop vs free-recipe refill -------------------
    # Seed save building.rooms.MANUFACTURE.slot_25: formulaId "4" (item 3003, count 1,
    # costPoint 4320, free), outputSolutionCnt=26 (unsold from the seed save),
    # remainSolutionCnt=73. The far-future building/sync above accrues
    # min(floor(pp/4320), 73) = 73 more, so the pending harvest is 26 + 73 = 99
    # (building_accrual.rs asserts outputSolutionCnt == 26 + 73). The settle.rs unit
    # tests use a synthetic save with output=73, hence their 73/73 numbers; with the
    # real seed the expected inventory delta and free-recipe refill are 99.
    $settleHarvest = 99

    Write-Step "settleManufacture: alice far-future sync, supplement=0 -> stop"
    $aliceRooms = Get-JsonChild $building 'rooms' 'building'
    $aliceManu = Get-JsonChild $aliceRooms 'MANUFACTURE' 'building.rooms'
    $aliceSlot25 = Get-JsonChild $aliceManu 'slot_25' 'building.rooms.MANUFACTURE'
    $accruedOutput = Get-JsonChild $aliceSlot25 'outputSolutionCnt' 'MANUFACTURE.slot_25'
    Assert-Num $accruedOutput $settleHarvest 'pre-settle alice slot_25.outputSolutionCnt (seed 26 + accrued 73)'
    $aliceInvBefore = [int]$syncA1Body.user.inventory.'3003'
    Assert-True ($aliceInvBefore -eq 2140) "alice inventory 3003 before settle = $aliceInvBefore (expected 2140 from seed)"

    $settleAlice = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25"],"supplement":0}' $authAlice
    Assert-True ($settleAlice.Status -eq 200) "alice settleManufacture status $($settleAlice.Status) (body: $(Body-Snippet $settleAlice.Bytes))"
    $settleAliceBody = Parse-JsonBytes $settleAlice.Bytes 'alice settleManufacture'
    Assert-Num (Get-JsonChild $settleAliceBody 'supplement' 'settle body') 1 'alice settle supplement (rooms settled)'
    $settleAliceDelta = Get-JsonChild $settleAliceBody 'playerDataDelta' 'settle body'
    $settleAliceModified = Get-JsonChild $settleAliceDelta 'modified' 'settle playerDataDelta'
    $settleAliceBuilding = Get-JsonChild $settleAliceModified 'building' 'settle modified'
    $settleAliceRooms = Get-JsonChild $settleAliceBuilding 'rooms' 'settle modified.building'
    $settleAliceManu = Get-JsonChild $settleAliceRooms 'MANUFACTURE' 'settle modified.building.rooms'
    $settleAliceSlot = Get-JsonChild $settleAliceManu 'slot_25' 'settle modified.building.rooms.MANUFACTURE'
    Assert-Num (Get-JsonChild $settleAliceSlot 'state' 'settle slot_25') 0 'alice slot_25.state after settle (stop)'
    $aliceFormula = Get-JsonChild $settleAliceSlot 'formulaId' 'settle slot_25'
    Assert-True ($aliceFormula -eq '') "alice slot_25.formulaId after settle = '$aliceFormula' (expected empty)"
    $settleAliceInv = Get-JsonChild (Get-JsonChild $settleAliceModified 'inventory' 'settle modified') '3003' 'settle modified.inventory'
    Assert-Num $settleAliceInv ($aliceInvBefore + $settleHarvest) 'alice inventory.3003 after settle (before + 99)'

    Write-Step 'settleManufacture: carol fresh uid, supplement=1 -> free-recipe refill'
    $carol = Login 'carol'
    Assert-True ($carol.result -eq 0 -and $carol.uid -eq 'carol') "carol login: $($carol | ConvertTo-Json -Compress)"
    $authCarol = @{ uid = 'carol'; secret = '1'; seqnum = '1' }
    $syncCarol0 = Send-Raw '/account/syncData' '{"platform":2}' $authCarol
    Assert-True ($syncCarol0.Status -eq 200) "carol syncData status $($syncCarol0.Status)"
    $syncCarol0Body = Parse-JsonBytes $syncCarol0.Bytes 'carol syncData'
    $carolInvBefore = [int]$syncCarol0Body.user.inventory.'3003'
    Assert-True ($carolInvBefore -eq 2140) "carol inventory 3003 before settle = $carolInvBefore (expected 2140 from seed)"

    $settleCarol = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25"],"supplement":1}' $authCarol
    Assert-True ($settleCarol.Status -eq 200) "carol settleManufacture status $($settleCarol.Status) (body: $(Body-Snippet $settleCarol.Bytes))"
    $settleCarolBody = Parse-JsonBytes $settleCarol.Bytes 'carol settleManufacture'
    Assert-Num (Get-JsonChild $settleCarolBody 'supplement' 'settle body') 1 'carol settle supplement (rooms settled)'
    $settleCarolDelta = Get-JsonChild $settleCarolBody 'playerDataDelta' 'settle body'
    $settleCarolModified = Get-JsonChild $settleCarolDelta 'modified' 'carol settle playerDataDelta'
    $settleCarolBuilding = Get-JsonChild $settleCarolModified 'building' 'carol settle modified'
    $settleCarolRooms = Get-JsonChild $settleCarolBuilding 'rooms' 'carol settle modified.building'
    $settleCarolManu = Get-JsonChild $settleCarolRooms 'MANUFACTURE' 'carol settle modified.building.rooms'
    $settleCarolSlot = Get-JsonChild $settleCarolManu 'slot_25' 'carol settle modified.building.rooms.MANUFACTURE'
    # playerDataDelta only carries dirty paths, so state/formulaId (untouched by the
    # refill branch) are absent here; they are checked on the persisted syncData below.
    Assert-Num (Get-JsonChild $settleCarolSlot 'remainSolutionCnt' 'carol settle slot_25') $settleHarvest 'carol slot_25.remainSolutionCnt after refill (min(99, harvested))'
    Assert-Num (Get-JsonChild $settleCarolSlot 'outputSolutionCnt' 'carol settle slot_25') 0 'carol slot_25.outputSolutionCnt after refill'
    Assert-Num (Get-JsonChild $settleCarolSlot 'processPoint' 'carol settle slot_25') 0 'carol slot_25.processPoint after refill'
    $settleCarolInv = Get-JsonChild (Get-JsonChild $settleCarolModified 'inventory' 'carol settle modified') '3003' 'carol settle modified.inventory'
    Assert-Num $settleCarolInv ($carolInvBefore + $settleHarvest) 'carol inventory.3003 after settle (before + 99)'

    # Persisted state: syncData returns the full user object, so the refilled room and
    # the new inventory must survive beyond the settle response delta.
    $syncCarol1 = Send-Raw '/account/syncData' '{"platform":2}' $authCarol
    Assert-True ($syncCarol1.Status -eq 200) "carol syncData after settle status $($syncCarol1.Status)"
    $syncCarol1Body = Parse-JsonBytes $syncCarol1.Bytes 'carol syncData after settle'
    $carolInvAfter = [int]$syncCarol1Body.user.inventory.'3003'
    Assert-True ($carolInvAfter -eq ($carolInvBefore + $settleHarvest)) "carol persisted inventory 3003 = $carolInvAfter (expected $($carolInvBefore + $settleHarvest))"
    $carolSlotAfter = $syncCarol1Body.user.building.rooms.MANUFACTURE.slot_25
    Assert-Num $carolSlotAfter.state 1 'carol persisted slot_25.state'
    Assert-True ($carolSlotAfter.formulaId -eq '4') "carol persisted slot_25.formulaId = $($carolSlotAfter.formulaId) (expected 4)"
    Assert-Num $carolSlotAfter.remainSolutionCnt $settleHarvest 'carol persisted slot_25.remainSolutionCnt'
    Assert-Num $carolSlotAfter.outputSolutionCnt 0 'carol persisted slot_25.outputSolutionCnt'
    Assert-Num $carolSlotAfter.processPoint 0 'carol persisted slot_25.processPoint'

    # Contract details confirmed by the Lead: settle is always identity JSON (never
    # gzip, no ts field); {} means zero rooms; invalid JSON -> 400; supplement is the
    # request roomSlotIdList length even when an unknown slotId is skipped.
    Write-Step 'settleManufacture: contract (identity, empty body, 400, supplement length)'
    $settleGzip = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25"],"supplement":1}' @{ uid = 'carol'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    Assert-True ($settleGzip.Status -eq 200) "gzip-header settle status $($settleGzip.Status)"
    Assert-True ([string]::IsNullOrEmpty($settleGzip.ContentEncoding)) "settle response must stay identity (Content-Encoding '$($settleGzip.ContentEncoding)')"
    Assert-True (-not ($settleGzip.Bytes.Length -ge 2 -and $settleGzip.Bytes[0] -eq 0x1f -and $settleGzip.Bytes[1] -eq 0x8b)) 'settle response body has gzip magic'
    $settleGzipBody = Parse-JsonBytes $settleGzip.Bytes 'settle gzip-header body'
    Assert-Num (Get-JsonChild $settleGzipBody 'supplement' 'settle body') 1 'gzip-header settle supplement'
    Assert-True ($null -eq $settleGzipBody.PSObject.Properties['ts']) 'settle response unexpectedly has a ts field'

    $settleEmpty = Send-Raw '/building/settleManufacture' '{}' $authCarol
    Assert-True ($settleEmpty.Status -eq 200) "empty settle status $($settleEmpty.Status)"
    $settleEmptyBody = Parse-JsonBytes $settleEmpty.Bytes 'empty settle body'
    Assert-Num (Get-JsonChild $settleEmptyBody 'supplement' 'empty settle body') 0 'empty settle supplement (no rooms)'

    $settleBadBody = Send-Raw '/building/settleManufacture' 'not-json' $authCarol
    Assert-True ($settleBadBody.Status -eq 400) "invalid settle body status $($settleBadBody.Status) (expected 400)"
    $badBody = Parse-JsonBytes $settleBadBody.Bytes 'invalid settle body'
    Assert-Num (Get-JsonChild $badBody 'status' 'invalid settle body') 1 'invalid settle body status field'

    $settleMixed = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25","bogus_slot"],"supplement":0}' $authCarol
    Assert-True ($settleMixed.Status -eq 200) "mixed-slot settle status $($settleMixed.Status)"
    $settleMixedBody = Parse-JsonBytes $settleMixed.Bytes 'mixed-slot settle body'
    Assert-Num (Get-JsonChild $settleMixedBody 'supplement' 'mixed-slot settle body') 2 'mixed-slot settle supplement (request length, unknown slot skipped)'
    Write-Step 'settleManufacture: 401 bad secret / unauthenticated'
    $settleBad = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25"],"supplement":1}' @{ uid = 'carol'; secret = 'wrong'; seqnum = '1' }
    Assert-True ($settleBad.Status -eq 401) "bad secret settleManufacture status $($settleBad.Status) (expected 401)"
    $anonSync = Send-Raw '/building/sync' '{}' $null
    Assert-True ($anonSync.Status -eq 401) "unauthenticated building/sync status $($anonSync.Status) (expected 401)"
    $settleAnon = Send-Raw '/building/settleManufacture' '{"roomSlotIdList":["slot_25"],"supplement":1}' $null
    Assert-True ($settleAnon.Status -eq 401) "unauthenticated settleManufacture status $($settleAnon.Status) (expected 401)"
    $anonSyncBody = Parse-JsonBytes $anonSync.Bytes 'unauthenticated building/sync'
    $settleAnonBody = Parse-JsonBytes $settleAnon.Bytes 'unauthenticated settleManufacture'
    $anonKeys = (@($anonSyncBody.PSObject.Properties.Name) | Sort-Object) -join ','
    $settleAnonKeys = (@($settleAnonBody.PSObject.Properties.Name) | Sort-Object) -join ','
    Assert-True ($anonKeys -eq $settleAnonKeys) "unauthenticated envelope keys differ: settle [$settleAnonKeys] vs sync [$anonKeys]"
    Assert-Num $settleAnonBody.status 401 'unauthenticated settleManufacture body status'
    Write-Step "settle ok: alice stop state=0 formula-empty inv3003 $aliceInvBefore->$settleAliceInv; carol refill state=1 remain=$settleHarvest inv3003 $carolInvBefore->$($carolInvBefore + $settleHarvest)"
    $summary = "gzip identity $identityLen B -> wire $($gz1.Bytes.Length) B in $($gzipMs) ms; " +
        "identity response $identityLen2 B in $($identityMs) ms; cache byte-identical; " +
        "chars=$charCount; completeWorkTime=$cwCount; event.building=$eventBuilding; " +
        "passive: labor=$laborValue/$laborMax workAp=$workAp dormAp=8640000 favorBaseline=$ts (no troop delta); " +
        "alice 728->725 bob 728; 401/result3 ok; " +
        "settle alice: stop state 0 formula empty inv3003 +$settleHarvest; " +
        "settle carol: refill state 1 remain=$settleHarvest output 0 process 0 inv3003 +$settleHarvest; " +
        "settle contract: identity/no-ts, empty=0, invalid=400, mixed supplement=2; " +
        "settle 401 bad-secret/anon ok; startup=$($startupMs) ms"
}
catch {
    $fail = $_.Exception.Message
}
finally {
    if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
    if (-not $KeepLogs -and -not $fail) {
        Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
        Remove-Item -Force $cfgPath, $outLog, $errLog -ErrorAction SilentlyContinue
    }
}

if ($fail) {
    Write-Output ("SMOKE-BUILDING FAIL: " + $fail)
    Write-Output '--- server stdout (tail) ---'
    Write-LogTail $outLog
    Write-Output '--- server stderr (tail) ---'
    Write-LogTail $errLog
    exit 1
}
Write-Output ("SMOKE-BUILDING OK: " + $summary)
exit 0
