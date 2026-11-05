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
#   8) assignChar: dave (fresh uid) assigns [11,-1,-1,-1,-1] to dorm slot_3 -> path
#      delta moves 11 out of manufacture slot_15 ([141,-1,22]); syncData persists it;
#      repeating the same body is an empty delta; over-capacity slot_25 (4 ids vs
#      MaxStationedNum 3) and unknown slot_99 stay empty deltas; training slot_13
#      [170,307] syncs the roster (clears them from CONTROL slot_34) and sets
#      trainer/trainee (state 3, targetSkill -1, speed 1); malformed bodies -> 400
#      code BAD_REQUEST; missing secret -> 401.
#   9) batchChangeWorkChar: erin (fresh uid) explicit rotation to dorm slot_3 moves 11
#      out of slot_15 ([141,-1,22]); empty body {} = global auto mode picks the
#      highest average-AP preset group in every queued room -> slot_15 [284,140,289],
#      slot_23 [79], slot_36 [213,160] (the [197,253] group holds the training
#      trainee), slot_34 reordered [170,190,128,278,307], while slot_3 and the
#      TRAINING crew slot_13 [129,253] stay put; a second {} leaves syncData
#      roomSlots identical; malformed bodies -> 400 code BAD_REQUEST; missing secret
#      -> 401; every response is 202 identity JSON (no gzip/ts).
#  10) changeManufactureSolution: frank (fresh uid) switches MANUFACTURE slot_25 from
#      the seed formula "4" (item 3003) to formula "1" (item 2001, 4800 points):
#      HTTP 200 identity {"change":false,...}; the response delta settles the 99
#      accumulated 3003 units into inventory (2140 -> 2239) and resets the room
#      (formulaId "1", remainSolutionCnt 40, outputSolutionCnt 0, completeWorkTime
#      -1); syncData confirms; unknown room slot_99 and unknown formula F_NO_SUCH
#      are no-ops with an empty modified (no switch, no second settle); malformed
#      bodies -> 400 code BAD_REQUEST; missing secret -> 401.
#  12) room lifecycle: grace (fresh uid) upgradeRoom slot_25 (already max) and slot_99
#      (unknown) -> 200 identity empty delta; completeUpgradeRoom {} -> HTTP 202 with
#      event.building = next local 04:00/16:00 boundary (from FrozenTime); degradeRoom
#      slot_34 (CONTROL, not degradable) and a DORMITORY slot (power balance 0 -> would
#      go negative) -> 200 empty delta with the persisted level unchanged; malformed
#      bodies -> 400 code BAD_REQUEST; missing secret -> 401.
#  11) buildRoom: frank (same dev uid, fresh player state from section 10) builds
#      MANUFACTURE on slot_25. The real seed save is a FULL 48/48 layout with
#      inventory.3131 (carbon) = 0, so the build cost check rejects: the server
#      answers 200 identity {"playerDataDelta":{"modified":{},"deleted":{}}} with
#      no ts and leaves the slot untouched; syncData then shows roomSlots.slot_25
#      state 2 / roomId MANUFACTURE and inventory.3131 still 0; malformed bodies
#      -> 400 code BAD_REQUEST; missing secret -> 401.
#  13) batchRestChar: heidi (fresh uid) rests char 11 with {"charInstIdList":[11]}:
#      the real save has MANUFACTURE slot_15 = [141,11,22], so the path delta is
#      roomSlots.slot_15.charInstIds = [141,-1,22]; HTTP 200 (NOT 202, unlike
#      batchChangeWorkChar), identity response, no ts; syncData persists the clear;
#      an empty body {} is a byte-exact no-op ({"playerDataDelta":{"modified":{},"deleted":{}}})
#      because the save holds no ap==0 unoccupied char to auto-fill into a bed;
#      malformed bodies -> 400 code BAD_REQUEST with status 1; missing secret -> 401.
#  14) useOnePresetQueue: ivy (fresh uid) applies CONTROL slot_34's single preset
#      group [170,190,128,278,307] (seed roster [170,307,190,128,278]) -> HTTP 202
#      (Accepted; NOT 200), identity response, path delta on roomSlots.slot_34;
#      syncData persists. MEETING slot_36 has preset groups [[213,160],[197,253]];
#      the second holds TRAINING trainee 253 so only the first (already the current
#      roster) is applicable -> 202 with modified {} exactly; a body without slotId
#      ({}) is also a 202 no-op; malformed bodies -> 400 code BAD_REQUEST with
#      status 1; missing secret -> 401.
#  15) preset-queue CRUD: judy (fresh uid) appends [11,22,-1,-1,-1] to CONTROL
#      slot_34's presetQueue (seed [[170,190,128,278,307]]). All three endpoints
#      (add/edit/delete) answer 200 -- NOT 202 -- with {playerDataDelta},
#      identity JSON and no ts; syncData sees the appended group, then the edited
#      index 1 group [5,6,-1,-1,-1], then exactly one group again after delete
#      (delete also accepts the roomSlotId alias); {} on all three, edit without
#      queue and a same-value edit are 200 empty deltas; malformed bodies -> 400
#      code BAD_REQUEST; missing secret -> 401.
#  16) building settings: kate (fresh uid) switches BGM bgm_building_default ->
#      bgm_bg_default (200 + delta selected, identity/no ts), repeat is an empty
#      delta, unknown track -> 400 byte-exact BGM_UNKNOWN; setBuildingAssist moves
#      47 from assist[2] to slot 0 -> [47,302,-1,294,259] (duplicate cleared),
#      repeat empty, unknown inst -> 400 byte-exact CHAR_INST_NOT_FOUND, type 9
#      out of range -> 200 empty delta; syncData confirms music.selected and the
#      assist array; malformed bodies -> 400 code BAD_REQUEST; missing secret ->
#      401. NOTE: judy is already used by section 15, so this section uses kate.
#  17) workshopSynthesis: leo (fresh uid) starts with inventory.3112 = 1948,
#      inventory.3131 = 0, status.gold = 5729506; WORKSHOP slot_32 is empty. Formula
#      1 (2x3112 + 800 gold -> 1x3131) x3 -> 200 identity/no-ts, results
#      {type:3,id:"3131",count:3}, delta inventory.3112 1942 / 3131 3 / gold
#      5727106; syncData confirms; one more x1 -> 1940 / 4 / 5726306. Formula 12
#      (missing 30084/30094/30104) and formula 68 (missing stage main_17-10) are
#      200 no-ops: results null and empty modified. Malformed bodies -> 400 code
#      BAD_REQUEST; missing secret -> 401.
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

function Assert-BytesEqual([byte[]]$Actual, [byte[]]$Expected, [string]$Message) {
    if ($Actual.Length -ne $Expected.Length) {
        throw ("ASSERT FAILED: " + $Message + ": length " + $Actual.Length + " vs " + $Expected.Length + " (" + (Body-Snippet $Actual) + ")")
    }
    for ($i = 0; $i -lt $Actual.Length; $i++) {
        if ($Actual[$i] -ne $Expected[$i]) {
            throw ("ASSERT FAILED: " + $Message + ": byte " + $i + " differs (" + (Body-Snippet $Actual) + ")")
        }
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

# Walk a dotted property path (throws with context when a level is missing).
function Get-PathChild($Obj, [string]$Path, [string]$Ctx) {
    $cur = $Obj
    foreach ($seg in $Path.Split('.')) { $cur = Get-JsonChild $cur $seg $Ctx }
    return $cur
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

    # ---- 8) assignChar: roster delta, idempotency, capacity, training, errors --
    # Seed room slots used below:
    #   slot_3  DORMITORY   L5 [-1,-1,-1,-1,-1]
    #   slot_15 MANUFACTURE L3 [141,11,22]
    #   slot_25 MANUFACTURE L3 [249,198,295] (capacity 3; see building_data.Rooms)
    #   slot_13 TRAINING    L3 [129,253] (trainer 129, trainee 253 state 2)
    #   slot_34 CONTROL     L5 [170,307,190,128,278]
    Write-Step 'assignChar: dave slot_3 <- [11,-1,-1,-1,-1] (11 leaves slot_15)'
    $dave = Login 'dave'
    Assert-True ($dave.result -eq 0 -and $dave.uid -eq 'dave') "dave login: $($dave | ConvertTo-Json -Compress)"
    $authDave = @{ uid = 'dave'; secret = '1'; seqnum = '1' }

    $assign1 = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}' $authDave
    Assert-True ($assign1.Status -eq 200) "dave assignChar status $($assign1.Status) (body: $(Body-Snippet $assign1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($assign1.ContentEncoding)) "assignChar response must stay identity (Content-Encoding '$($assign1.ContentEncoding)')"
    Assert-True (-not ($assign1.Bytes.Length -ge 2 -and $assign1.Bytes[0] -eq 0x1f -and $assign1.Bytes[1] -eq 0x8b)) 'assignChar response body has gzip magic'
    $assign1Body = Parse-JsonBytes $assign1.Bytes 'dave assignChar'
    Assert-True ($null -eq $assign1Body.PSObject.Properties['ts']) 'assignChar response unexpectedly has a ts field'
    $assign1Slots = Get-PathChild $assign1Body 'playerDataDelta.modified.building.roomSlots' 'assignChar delta'
    $slot3Ids = @((Get-JsonChild $assign1Slots 'slot_3' 'assignChar roomSlots').charInstIds)
    Assert-True (($slot3Ids -join ',') -eq '11,-1,-1,-1,-1') "assignChar slot_3.charInstIds = [$($slot3Ids -join ',')] (expected 11,-1,-1,-1,-1)"
    $slot15Ids = @((Get-JsonChild $assign1Slots 'slot_15' 'assignChar roomSlots').charInstIds)
    Assert-True (($slot15Ids -join ',') -eq '141,-1,22') "assignChar slot_15.charInstIds = [$($slot15Ids -join ',')] (expected 141,-1,22; 11 moved out)"

    # Next full sync must show the same roster (the interaction delta is a path patch).
    $syncD0 = Send-Raw '/account/syncData' '{"platform":2}' $authDave
    Assert-True ($syncD0.Status -eq 200) "dave syncData status $($syncD0.Status)"
    $syncD0Body = Parse-JsonBytes $syncD0.Bytes 'dave syncData'
    $daveSlot3 = @((Get-PathChild $syncD0Body 'user.building.roomSlots.slot_3' 'dave syncData').charInstIds)
    $daveSlot15 = @((Get-PathChild $syncD0Body 'user.building.roomSlots.slot_15' 'dave syncData').charInstIds)
    Assert-True (($daveSlot3 -join ',') -eq '11,-1,-1,-1,-1') "dave syncData slot_3 = [$($daveSlot3 -join ',')] (expected 11,-1,-1,-1,-1)"
    Assert-True (($daveSlot15 -join ',') -eq '141,-1,22') "dave syncData slot_15 = [$($daveSlot15 -join ',')] (expected 141,-1,22)"

    # Repeating the identical assignment is a no-op -> empty modified with no version bump.
    $assign2 = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}' $authDave
    Assert-True ($assign2.Status -eq 200) "repeated assignChar status $($assign2.Status)"
    $assign2Body = Parse-JsonBytes $assign2.Bytes 'dave repeated assignChar'
    $assign2Modified = Get-PathChild $assign2Body 'playerDataDelta.modified' 'repeated assignChar'
    Assert-True (@($assign2Modified.PSObject.Properties).Count -eq 0) "repeated assignChar modified should be empty, got $($assign2Body | ConvertTo-Json -Compress -Depth 8)"

    # Over capacity: slot_25 is a L3 manufacture room -> MaxStationedNum 3, so 4 ids reject.
    $assign3 = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_25","charInstIdList":[11,22,33,44]}' $authDave
    Assert-True ($assign3.Status -eq 200) "over-capacity assignChar status $($assign3.Status) (business rejects stay 200)"
    $assign3Body = Parse-JsonBytes $assign3.Bytes 'dave over-capacity assignChar'
    $assign3Modified = Get-PathChild $assign3Body 'playerDataDelta.modified' 'over-capacity assignChar'
    Assert-True (@($assign3Modified.PSObject.Properties).Count -eq 0) "over-capacity assignChar modified should be empty, got $($assign3Body | ConvertTo-Json -Compress -Depth 8)"

    $syncD1 = Send-Raw '/account/syncData' '{"platform":2}' $authDave
    Assert-True ($syncD1.Status -eq 200) "dave syncData after over-capacity status $($syncD1.Status)"
    $syncD1Body = Parse-JsonBytes $syncD1.Bytes 'dave syncData after over-capacity'
    $slot25Ids = @((Get-PathChild $syncD1Body 'user.building.roomSlots.slot_25' 'dave syncData').charInstIds)
    Assert-True (($slot25Ids -join ',') -eq '249,198,295') "dave syncData slot_25 = [$($slot25Ids -join ',')] (expected unchanged 249,198,295)"

    # Unknown slot id: silent no-op with an empty delta.
    $assign4 = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_99","charInstIdList":[11,-1,-1,-1,-1]}' $authDave
    Assert-True ($assign4.Status -eq 200) "unknown-slot assignChar status $($assign4.Status)"
    $assign4Body = Parse-JsonBytes $assign4.Bytes 'dave unknown-slot assignChar'
    $assign4Modified = Get-PathChild $assign4Body 'playerDataDelta.modified' 'unknown-slot assignChar'
    Assert-True (@($assign4Modified.PSObject.Properties).Count -eq 0) "unknown-slot assignChar modified should be empty, got $($assign4Body | ConvertTo-Json -Compress -Depth 8)"

    # Training room: [trainer, trainee] = [170, 307]; both leave CONTROL slot_34.
    Write-Step 'assignChar: dave training slot_13 <- [170,307] (roster + trainer/trainee)'
    $assign5 = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_13","charInstIdList":[170,307]}' $authDave
    Assert-True ($assign5.Status -eq 200) "training assignChar status $($assign5.Status) (body: $(Body-Snippet $assign5.Bytes))"
    $assign5Body = Parse-JsonBytes $assign5.Bytes 'dave training assignChar'
    $assign5Slots = Get-PathChild $assign5Body 'playerDataDelta.modified.building.roomSlots' 'training assignChar delta'
    $trSlot13 = @((Get-JsonChild $assign5Slots 'slot_13' 'training roomSlots').charInstIds)
    Assert-True (($trSlot13 -join ',') -eq '170,307') "training slot_13.charInstIds = [$($trSlot13 -join ',')] (expected 170,307)"
    $ctrlSlot34 = @((Get-JsonChild $assign5Slots 'slot_34' 'training roomSlots').charInstIds)
    Assert-True (($ctrlSlot34 -join ',') -eq '-1,-1,190,128,278') "training assign cleared 170/307 from slot_34: [$($ctrlSlot34 -join ',')] (expected -1,-1,190,128,278)"

    $syncD2 = Send-Raw '/account/syncData' '{"platform":2}' $authDave
    Assert-True ($syncD2.Status -eq 200) "dave syncData after training assign status $($syncD2.Status)"
    $syncD2Body = Parse-JsonBytes $syncD2.Bytes 'dave syncData after training assign'
    $trSlot13Persisted = @((Get-PathChild $syncD2Body 'user.building.roomSlots.slot_13' 'dave syncData').charInstIds)
    Assert-True (($trSlot13Persisted -join ',') -eq '170,307') "persisted training slot_13 = [$($trSlot13Persisted -join ',')] (expected 170,307)"
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainer.charInstId' 'dave syncData TRAINING') 170 'persisted TRAINING trainer.charInstId'
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainer.state' 'dave syncData TRAINING') 3 'persisted TRAINING trainer.state'
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainee.charInstId' 'dave syncData TRAINING') 307 'persisted TRAINING trainee.charInstId'
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainee.state' 'dave syncData TRAINING') 3 'persisted TRAINING trainee.state'
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainee.targetSkill' 'dave syncData TRAINING') -1 'persisted TRAINING trainee.targetSkill'
    Assert-Num (Get-PathChild $syncD2Body 'user.building.rooms.TRAINING.slot_13.trainee.speed' 'dave syncData TRAINING') 1 'persisted TRAINING trainee.speed'

    # Malformed bodies -> 400 with code BAD_REQUEST (auth is checked first).
    Write-Step 'assignChar: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badAssignBody in @(
        '{"roomSlotId":"slot_3"}',
        '{"roomSlotId":"slot_3","charInstIdList":"not-an-array"}'
    )) {
        $badAssign = Send-Raw '/building/assignChar' $badAssignBody $authDave
        Assert-True ($badAssign.Status -eq 400) "malformed assignChar body '$badAssignBody' status $($badAssign.Status) (expected 400)"
        $badAssignJson = Parse-JsonBytes $badAssign.Bytes 'malformed assignChar body'
        Assert-Num (Get-JsonChild $badAssignJson 'status' 'malformed assignChar body') 1 'malformed assignChar body status field'
        $badAssignCode = Get-JsonChild $badAssignJson 'code' 'malformed assignChar body'
        Assert-True ($badAssignCode -eq 'BAD_REQUEST') "malformed assignChar body code = '$badAssignCode' (expected BAD_REQUEST)"
    }
    $assignAnon = Send-Raw '/building/assignChar' '{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}' @{ uid = 'dave'; seqnum = '1' }
    Assert-True ($assignAnon.Status -eq 401) "unauthenticated assignChar status $($assignAnon.Status) (expected 401)"
    Write-Step 'assign ok: slot_3 [11,-1,-1,-1,-1] slot_15 [141,-1,22]; idempotent/capacity/slot_99 empty delta; training trainer=170 trainee=307 state=3; 400/401 ok'

    # ---- 9) batchChangeWorkChar: explicit rotation + global auto + 400/401 -----
    # 12 seed rooms carry a presetQueue. An explicit list is a path delta; an empty
    # body is the official "change shift" button: for every queued room pick the
    # group with the highest average charm ratio ap/8640000 (trainer/trainee and
    # dispersed ap<=0 groups excluded, stable on the real seed):
    #   slot_15 MANUFACTURE [[141,11,22],[284,140,289]] -> [284,140,289]
    #   slot_23 HIRE        [[79],[240]]                -> [79]
    #   slot_36 MEETING     [[213,160],[197,253]]       -> [213,160] (253 is trainee)
    #   slot_34 CONTROL     [[170,190,128,278,307]]     -> reordered to queue order
    # slot_3 (DORMITORY, no queue) and the TRAINING crew slot_13 [129,253] stay put.
    Write-Step 'batchChangeWorkChar: erin explicit slot_3 <- [11,-1,-1,-1,-1]'
    $erin = Login 'erin'
    Assert-True ($erin.result -eq 0 -and $erin.uid -eq 'erin') "erin login: $($erin | ConvertTo-Json -Compress)"
    $batchHeaders = @{ uid = 'erin'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }

    $batch1 = Send-Raw '/building/batchChangeWorkChar' '{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}' $batchHeaders
    Assert-True ($batch1.Status -eq 202) "explicit batchChangeWorkChar status $($batch1.Status) (expected 202, body: $(Body-Snippet $batch1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($batch1.ContentEncoding)) "batchChangeWorkChar must stay identity (Content-Encoding '$($batch1.ContentEncoding)')"
    Assert-True (-not ($batch1.Bytes.Length -ge 2 -and $batch1.Bytes[0] -eq 0x1f -and $batch1.Bytes[1] -eq 0x8b)) 'batchChangeWorkChar body has gzip magic'
    $batch1Body = Parse-JsonBytes $batch1.Bytes 'erin explicit batch'
    Assert-True ($null -eq $batch1Body.PSObject.Properties['ts']) 'batchChangeWorkChar response unexpectedly has a ts field'
    $batch1Slots = Get-PathChild $batch1Body 'playerDataDelta.modified.building.roomSlots' 'explicit batch delta'
    $b1Slot3 = @((Get-JsonChild $batch1Slots 'slot_3' 'explicit batch roomSlots').charInstIds)
    Assert-True (($b1Slot3 -join ',') -eq '11,-1,-1,-1,-1') "explicit batch slot_3 = [$($b1Slot3 -join ',')] (expected 11,-1,-1,-1,-1)"
    $b1Slot15 = @((Get-JsonChild $batch1Slots 'slot_15' 'explicit batch roomSlots').charInstIds)
    Assert-True (($b1Slot15 -join ',') -eq '141,-1,22') "explicit batch slot_15 = [$($b1Slot15 -join ',')] (expected 141,-1,22)"

    $syncE0 = Send-Raw '/account/syncData' '{"platform":2}' @{ uid = 'erin'; secret = '1'; seqnum = '1' }
    Assert-True ($syncE0.Status -eq 200) "erin syncData status $($syncE0.Status)"
    $syncE0Body = Parse-JsonBytes $syncE0.Bytes 'erin syncData after explicit batch'
    $e0Slot3 = @((Get-PathChild $syncE0Body 'user.building.roomSlots.slot_3' 'erin syncData').charInstIds)
    $e0Slot15 = @((Get-PathChild $syncE0Body 'user.building.roomSlots.slot_15' 'erin syncData').charInstIds)
    Assert-True (($e0Slot3 -join ',') -eq '11,-1,-1,-1,-1') "persisted explicit batch slot_3 = [$($e0Slot3 -join ',')] (expected 11,-1,-1,-1,-1)"
    Assert-True (($e0Slot15 -join ',') -eq '141,-1,22') "persisted explicit batch slot_15 = [$($e0Slot15 -join ',')] (expected 141,-1,22)"

    # Empty body {} = global auto mode (official client "change shift" button).
    Write-Step 'batchChangeWorkChar: erin {} global auto (highest-AP preset per room)'
    $batch2 = Send-Raw '/building/batchChangeWorkChar' '{}' $batchHeaders
    Assert-True ($batch2.Status -eq 202) "auto batchChangeWorkChar status $($batch2.Status) (expected 202, body: $(Body-Snippet $batch2.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($batch2.ContentEncoding)) "auto batchChangeWorkChar must stay identity (Content-Encoding '$($batch2.ContentEncoding)')"
    Assert-True (-not ($batch2.Bytes.Length -ge 2 -and $batch2.Bytes[0] -eq 0x1f -and $batch2.Bytes[1] -eq 0x8b)) 'auto batchChangeWorkChar body has gzip magic'
    $batch2Body = Parse-JsonBytes $batch2.Bytes 'erin auto batch'
    Assert-True ($null -eq $batch2Body.PSObject.Properties['ts']) 'auto batchChangeWorkChar response unexpectedly has a ts field'
    $batch2Modified = Get-PathChild $batch2Body 'playerDataDelta.modified' 'auto batch delta'
    Assert-True (@($batch2Modified.PSObject.Properties).Count -gt 0) "auto batch modified should not be empty: $($batch2Body | ConvertTo-Json -Compress -Depth 8)"
    $batch2Slots = Get-PathChild $batch2Modified 'building.roomSlots' 'auto batch delta'
    $b2Slot15 = @((Get-JsonChild $batch2Slots 'slot_15' 'auto batch roomSlots').charInstIds)
    Assert-True (($b2Slot15 -join ',') -eq '284,140,289') "auto batch delta slot_15 = [$($b2Slot15 -join ',')] (expected 284,140,289)"
    $b2Slot23 = @((Get-JsonChild $batch2Slots 'slot_23' 'auto batch roomSlots').charInstIds)
    Assert-True (($b2Slot23 -join ',') -eq '79') "auto batch delta slot_23 = [$($b2Slot23 -join ',')] (expected 79)"
    $b2Slot34 = @((Get-JsonChild $batch2Slots 'slot_34' 'auto batch roomSlots').charInstIds)
    Assert-True (($b2Slot34 -join ',') -eq '170,190,128,278,307') "auto batch delta slot_34 = [$($b2Slot34 -join ',')] (expected 170,190,128,278,307)"

    $syncE1 = Send-Raw '/account/syncData' '{"platform":2}' @{ uid = 'erin'; secret = '1'; seqnum = '1' }
    Assert-True ($syncE1.Status -eq 200) "erin syncData after auto status $($syncE1.Status)"
    $syncE1Body = Parse-JsonBytes $syncE1.Bytes 'erin syncData after auto'
    $autoSlots = Get-PathChild $syncE1Body 'user.building.roomSlots' 'erin syncData after auto'
    $autoExpected = @(
        @('slot_15', '284,140,289'),
        @('slot_23', '79'),
        @('slot_36', '213,160'),
        @('slot_34', '170,190,128,278,307'),
        @('slot_3', '11,-1,-1,-1,-1'),
        @('slot_13', '129,253')
    )
    foreach ($expect in $autoExpected) {
        $ids = @((Get-JsonChild $autoSlots $expect[0] 'erin syncData after auto').charInstIds)
        Assert-True (($ids -join ',') -eq $expect[1]) "erin syncData $($expect[0]) = [$($ids -join ',')] (expected $($expect[1]))"
    }

    # A second empty body must not change the roster (auto rotation is stable).
    Write-Step 'batchChangeWorkChar: erin second {} is stable'
    $batch3 = Send-Raw '/building/batchChangeWorkChar' '{}' $batchHeaders
    Assert-True ($batch3.Status -eq 202) "second auto batchChangeWorkChar status $($batch3.Status) (expected 202)"
    $syncE2 = Send-Raw '/account/syncData' '{"platform":2}' @{ uid = 'erin'; secret = '1'; seqnum = '1' }
    Assert-True ($syncE2.Status -eq 200) "erin syncData after second auto status $($syncE2.Status)"
    $syncE2Body = Parse-JsonBytes $syncE2.Bytes 'erin syncData after second auto'
    $autoSlots2 = Get-PathChild $syncE2Body 'user.building.roomSlots' 'erin syncData after second auto'
    Compare-Json $autoSlots $autoSlots2 'erin syncData roomSlots after second auto batch'

    # Malformed bodies -> 400 with code BAD_REQUEST; auth is checked first.
    Write-Step 'batchChangeWorkChar: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badBatchBody in @('[]', '{"roomSlotId":5}', '{"charInstIdList":"x"}')) {
        $badBatch = Send-Raw '/building/batchChangeWorkChar' $badBatchBody $batchHeaders
        Assert-True ($badBatch.Status -eq 400) "malformed batchChangeWorkChar body '$badBatchBody' status $($badBatch.Status) (expected 400)"
        $badBatchJson = Parse-JsonBytes $badBatch.Bytes 'malformed batchChangeWorkChar body'
        Assert-Num (Get-JsonChild $badBatchJson 'status' 'malformed batchChangeWorkChar body') 1 'malformed batchChangeWorkChar status field'
        $badBatchCode = Get-JsonChild $badBatchJson 'code' 'malformed batchChangeWorkChar body'
        Assert-True ($badBatchCode -eq 'BAD_REQUEST') "malformed batchChangeWorkChar code = '$badBatchCode' (expected BAD_REQUEST)"
    }
    $batchAnon = Send-Raw '/building/batchChangeWorkChar' '{}' @{ uid = 'erin'; seqnum = '1' }
    Assert-True ($batchAnon.Status -eq 401) "unauthenticated batchChangeWorkChar status $($batchAnon.Status) (expected 401)"
    Write-Step 'batch ok: explicit slot_3 [11,-1,-1,-1,-1] slot_15 [141,-1,22]; auto slot_15 [284,140,289] slot_23 [79] slot_36 [213,160] slot_34 [170,190,128,278,307]; slot_3/slot_13 kept; second auto roomSlots identical; 400 BAD_REQUEST; 401 anon'

    # ---- 10) changeManufactureSolution: settle old formula + switch + 400/401 ----
    # Seed slot_25 MANUFACTURE runs formula "4" (item 3003): 26 unsold + 73 accrued
    # at the frozen far-future time = 99 settled into inventory (3003: 2140 -> 2239).
    # Switching to formula "1" (item 2001, 4800 points) starts a fresh cycle:
    # state 1, remainSolutionCnt = requested (clamped to 99), output 0, process 0.
    Write-Step 'changeManufactureSolution: frank slot_25 formula 4 -> 1 (settles 99x3003)'
    $frank = Login 'frank'
    Assert-True ($frank.result -eq 0 -and $frank.uid -eq 'frank') "frank login: $($frank | ConvertTo-Json -Compress)"
    $frankHeaders = @{ uid = 'frank'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $frankPlain = @{ uid = 'frank'; secret = '1'; seqnum = '1' }

    $swChg = [System.Diagnostics.Stopwatch]::StartNew()
    $chg1 = Send-Raw '/building/changeManufactureSolution' '{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":40}' $frankHeaders
    $swChg.Stop()
    $chgMs = $swChg.ElapsedMilliseconds
    Assert-True ($chg1.Status -eq 200) "changeManufactureSolution status $($chg1.Status) (expected 200, body: $(Body-Snippet $chg1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($chg1.ContentEncoding)) "changeManufactureSolution must stay identity (Content-Encoding '$($chg1.ContentEncoding)')"
    Assert-True (-not ($chg1.Bytes.Length -ge 2 -and $chg1.Bytes[0] -eq 0x1f -and $chg1.Bytes[1] -eq 0x8b)) 'changeManufactureSolution body has gzip magic'
    $chg1Body = Parse-JsonBytes $chg1.Bytes 'frank changeManufactureSolution'
    $chg1Change = Get-JsonChild $chg1Body 'change' 'changeManufactureSolution body'
    Assert-True ($chg1Change -is [bool]) "change is not a boolean: $($chg1Change | ConvertTo-Json -Compress)"
    Assert-True (-not $chg1Change) "change should be false (reference sends false), got $chg1Change"
    $chg1Slot = Get-PathChild $chg1Body 'playerDataDelta.modified.building.rooms.MANUFACTURE.slot_25' 'changeManufactureSolution delta'
    $chg1Formula = Get-JsonChild $chg1Slot 'formulaId' 'changeManufactureSolution slot_25'
    Assert-True ($chg1Formula -eq '1') "response slot_25.formulaId = '$chg1Formula' (expected 1)"
    Assert-Num (Get-JsonChild $chg1Slot 'remainSolutionCnt' 'changeManufactureSolution slot_25') 40 'response slot_25.remainSolutionCnt'
    Assert-Num (Get-JsonChild $chg1Slot 'outputSolutionCnt' 'changeManufactureSolution slot_25') 0 'response slot_25.outputSolutionCnt'
    Assert-Num (Get-JsonChild $chg1Slot 'completeWorkTime' 'changeManufactureSolution slot_25') -1 'response slot_25.completeWorkTime'
    $chg1Inv = Get-PathChild $chg1Body 'playerDataDelta.modified.inventory' 'changeManufactureSolution delta'
    Assert-Num (Get-JsonChild $chg1Inv '3003' 'changeManufactureSolution inventory') 2239 'response inventory.3003 (2140 seed + 99 settled)'

    $swF0 = [System.Diagnostics.Stopwatch]::StartNew()
    $syncF0 = Send-Raw '/account/syncData' '{"platform":2}' $frankPlain
    $swF0.Stop()
    $chgSyncMs = $swF0.ElapsedMilliseconds
    Assert-True ($syncF0.Status -eq 200) "frank syncData status $($syncF0.Status)"
    $syncF0Body = Parse-JsonBytes $syncF0.Bytes 'frank syncData after change'
    Assert-Num (Get-PathChild $syncF0Body 'user.inventory.3003' 'frank syncData') 2239 'persisted inventory.3003 (2140 + 99)'
    $f0Slot25 = Get-PathChild $syncF0Body 'user.building.rooms.MANUFACTURE.slot_25' 'frank syncData'
    $f0Formula = Get-JsonChild $f0Slot25 'formulaId' 'frank syncData slot_25'
    Assert-True ($f0Formula -eq '1') "persisted slot_25.formulaId = '$f0Formula' (expected 1)"
    Assert-Num (Get-JsonChild $f0Slot25 'remainSolutionCnt' 'frank syncData slot_25') 40 'persisted slot_25.remainSolutionCnt'
    Assert-Num (Get-JsonChild $f0Slot25 'outputSolutionCnt' 'frank syncData slot_25') 0 'persisted slot_25.outputSolutionCnt'

    # Unknown room slot: silent no-op (no settle, no switch).
    $swNoop = [System.Diagnostics.Stopwatch]::StartNew()
    $chg2 = Send-Raw '/building/changeManufactureSolution' '{"roomSlotId":"slot_99","targetFormulaId":"1","solutionCount":10}' $frankHeaders
    $swNoop.Stop()
    $chgNoopMs = $swNoop.ElapsedMilliseconds
    Assert-True ($chg2.Status -eq 200) "unknown-room changeManufactureSolution status $($chg2.Status) (expected 200)"
    $chg2Body = Parse-JsonBytes $chg2.Bytes 'frank unknown-room change'
    $chg2Change = Get-JsonChild $chg2Body 'change' 'unknown-room change body'
    Assert-True ($chg2Change -is [bool]) "unknown-room change is not a boolean: $($chg2Change | ConvertTo-Json -Compress)"
    Assert-True (-not $chg2Change) "unknown-room change should be false, got $chg2Change"
    $chg2Modified = Get-PathChild $chg2Body 'playerDataDelta.modified' 'unknown-room change body'
    Assert-True (@($chg2Modified.PSObject.Properties).Count -eq 0) "unknown-room change modified must be empty, got $($chg2Body | ConvertTo-Json -Compress -Depth 8)"

    # Unknown formula: no switch and (crucially) no settle of pending output.
    $chg3 = Send-Raw '/building/changeManufactureSolution' '{"roomSlotId":"slot_25","targetFormulaId":"F_NO_SUCH","solutionCount":10}' $frankHeaders
    Assert-True ($chg3.Status -eq 200) "unknown-formula changeManufactureSolution status $($chg3.Status) (expected 200)"
    $chg3Body = Parse-JsonBytes $chg3.Bytes 'frank unknown-formula change'
    $chg3Change = Get-JsonChild $chg3Body 'change' 'unknown-formula change body'
    Assert-True ($chg3Change -is [bool]) "unknown-formula change is not a boolean: $($chg3Change | ConvertTo-Json -Compress)"
    Assert-True (-not $chg3Change) "unknown-formula change should be false, got $chg3Change"
    $chg3Modified = Get-PathChild $chg3Body 'playerDataDelta.modified' 'unknown-formula change body'
    Assert-True (@($chg3Modified.PSObject.Properties).Count -eq 0) "unknown-formula change modified must be empty, got $($chg3Body | ConvertTo-Json -Compress -Depth 8)"
    $syncF1 = Send-Raw '/account/syncData' '{"platform":2}' $frankPlain
    Assert-True ($syncF1.Status -eq 200) "frank syncData after no-ops status $($syncF1.Status)"
    $syncF1Body = Parse-JsonBytes $syncF1.Bytes 'frank syncData after no-ops'
    $f1Slot25 = Get-PathChild $syncF1Body 'user.building.rooms.MANUFACTURE.slot_25' 'frank syncData after no-ops'
    $f1Formula = Get-JsonChild $f1Slot25 'formulaId' 'frank syncData after no-ops slot_25'
    Assert-True ($f1Formula -eq '1') "unknown-formula request must not switch: formulaId '$f1Formula' (expected 1)"
    Assert-Num (Get-JsonChild $f1Slot25 'remainSolutionCnt' 'frank syncData after no-ops slot_25') 40 'unknown-formula request must not reset remainSolutionCnt'
    Assert-Num (Get-PathChild $syncF1Body 'user.inventory.3003' 'frank syncData after no-ops') 2239 'unknown-formula request must not settle again (inventory.3003)'

    # Malformed bodies -> 400 with code BAD_REQUEST (auth is checked first).
    Write-Step 'changeManufactureSolution: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badChgBody in @('{}', '{"roomSlotId":"slot_25","targetFormulaId":"1"}', 'not json')) {
        $badChg = Send-Raw '/building/changeManufactureSolution' $badChgBody $frankHeaders
        Assert-True ($badChg.Status -eq 400) "malformed changeManufactureSolution body '$badChgBody' status $($badChg.Status) (expected 400)"
        $badChgJson = Parse-JsonBytes $badChg.Bytes 'malformed changeManufactureSolution body'
        Assert-Num (Get-JsonChild $badChgJson 'status' 'malformed changeManufactureSolution body') 1 'malformed changeManufactureSolution status field'
        $badChgCode = Get-JsonChild $badChgJson 'code' 'malformed changeManufactureSolution body'
        Assert-True ($badChgCode -eq 'BAD_REQUEST') "malformed changeManufactureSolution code = '$badChgCode' (expected BAD_REQUEST)"
    }
    $chgAnon = Send-Raw '/building/changeManufactureSolution' '{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":10}' @{ uid = 'frank'; seqnum = '1' }
    Assert-True ($chgAnon.Status -eq 401) "unauthenticated changeManufactureSolution status $($chgAnon.Status) (expected 401)"
    Write-Step "changeSolution ok: slot_25 formula 4->1, settled 99x3003 (inv 2140->2239), remain 40 output 0 completeWorkTime -1; unknown room/formula empty delta; 400/401 ok; change=$chgMs ms sync=$chgSyncMs ms noop=$chgNoopMs ms"

    # ---- 11) buildRoom: full template save -> cost reject -> empty delta + 400/401 ----
    # The real save builds all 48 slots and holds no carbon (inventory.3131 = 0),
    # so building MANUFACTURE on slot_25 is rejected by the build cost check after
    # the unlock check passes: HTTP 200 with an empty delta and no state change.
    Write-Step 'buildRoom: frank slot_25 MANUFACTURE (full 48/48 save, no carbon -> cost reject)'
    $frank = Login 'frank'
    Assert-True ($frank.result -eq 0 -and $frank.uid -eq 'frank') "frank login: $($frank | ConvertTo-Json -Compress)"

    $swBuild = [System.Diagnostics.Stopwatch]::StartNew()
    $build1 = Send-Raw '/building/buildRoom' '{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}' $frankHeaders
    $swBuild.Stop()
    $buildMs = $swBuild.ElapsedMilliseconds
    Assert-True ($build1.Status -eq 200) "buildRoom status $($build1.Status) (expected 200, body: $(Body-Snippet $build1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($build1.ContentEncoding)) "buildRoom must stay identity (Content-Encoding '$($build1.ContentEncoding)')"
    Assert-True (-not ($build1.Bytes.Length -ge 2 -and $build1.Bytes[0] -eq 0x1f -and $build1.Bytes[1] -eq 0x8b)) 'buildRoom body has gzip magic'
    $build1Body = Parse-JsonBytes $build1.Bytes 'frank buildRoom'
    Assert-True ($null -eq $build1Body.PSObject.Properties['ts']) "buildRoom response must not carry ts: $($build1Body | ConvertTo-Json -Compress -Depth 8)"
    $buildMod = Get-PathChild $build1Body 'playerDataDelta.modified' 'buildRoom body'
    Assert-True (@($buildMod.PSObject.Properties).Count -eq 0) "rejected buildRoom modified must be empty, got $($build1Body | ConvertTo-Json -Compress -Depth 8)"
    $buildDel = Get-PathChild $build1Body 'playerDataDelta.deleted' 'buildRoom body'
    Assert-True (@($buildDel.PSObject.Properties).Count -eq 0) "buildRoom deleted must be empty, got $($build1Body | ConvertTo-Json -Compress -Depth 8)"

    # syncData: the rejected build changed nothing (slot still built, carbon still 0).
    $swBuildSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncB = Send-Raw '/account/syncData' '{"platform":2}' $frankPlain
    $swBuildSync.Stop()
    $bldSyncMs = $swBuildSync.ElapsedMilliseconds
    Assert-True ($syncB.Status -eq 200) "frank syncData after buildRoom status $($syncB.Status)"
    $syncBBody = Parse-JsonBytes $syncB.Bytes 'frank syncData after buildRoom'
    Assert-Num (Get-PathChild $syncBBody 'user.inventory.3131' 'frank syncData after buildRoom') 0 'persisted inventory.3131 (carbon, must stay 0)'
    $bSlot25 = Get-PathChild $syncBBody 'user.building.roomSlots.slot_25' 'frank syncData after buildRoom'
    Assert-Num (Get-JsonChild $bSlot25 'state' 'frank syncData roomSlots.slot_25') 2 'persisted roomSlots.slot_25.state (still built)'
    $bRoomId = Get-JsonChild $bSlot25 'roomId' 'frank syncData roomSlots.slot_25'
    Assert-True ($bRoomId -eq 'MANUFACTURE') "persisted roomSlots.slot_25.roomId = '$bRoomId' (expected MANUFACTURE)"

    # Malformed bodies -> 400 with code BAD_REQUEST (auth is checked first).
    Write-Step 'buildRoom: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badBuildBody in @('{}', '{"roomSlotId":"slot_25"}', '{"roomSlotId":"slot_25","roomId":7}', 'not json')) {
        $badBuild = Send-Raw '/building/buildRoom' $badBuildBody $frankHeaders
        Assert-True ($badBuild.Status -eq 400) "malformed buildRoom body '$badBuildBody' status $($badBuild.Status) (expected 400)"
        $badBuildJson = Parse-JsonBytes $badBuild.Bytes 'malformed buildRoom body'
        Assert-Num (Get-JsonChild $badBuildJson 'status' 'malformed buildRoom body') 1 'malformed buildRoom status field'
        $badBuildCode = Get-JsonChild $badBuildJson 'code' 'malformed buildRoom body'
        Assert-True ($badBuildCode -eq 'BAD_REQUEST') "malformed buildRoom code = '$badBuildCode' (expected BAD_REQUEST)"
    }
    $buildAnon = Send-Raw '/building/buildRoom' '{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}' @{ uid = 'frank'; seqnum = '1' }
    Assert-True ($buildAnon.Status -eq 401) "unauthenticated buildRoom status $($buildAnon.Status) (expected 401)"
    Write-Step "buildRoom ok: slot_25 MANUFACTURE rejected by cost (no carbon) -> empty delta, no ts; syncData state 2 roomId MANUFACTURE inv3131 0; 400 BAD_REQUEST 4/4, 401 anon; build=$buildMs ms sync=$bldSyncMs ms"

    # ---- 12) room lifecycle: upgradeRoom / completeUpgradeRoom (202) / degradeRoom ----
    # The seed save is a FULL 48/48 layout with a power balance of exactly 0, so:
    #   - slot_25 MANUFACTURE is already level 3 (max) -> upgrade is a no-op;
    #   - every slot state is 2 (nothing under construction) -> complete room only
    #     refreshes event.building unconditionally;
    #   - CONTROL cannot be degraded and a DORMITORY/POWER downgrade would make the
    #     power balance negative -> all rejected with an empty delta.
    Write-Step 'room lifecycle: grace upgradeRoom slot_25 (already max) -> 200 empty delta'
    $grace = Login 'grace'
    Assert-True ($grace.result -eq 0 -and $grace.uid -eq 'grace') "grace login: $($grace | ConvertTo-Json -Compress)"
    $lifeHeaders = @{ uid = 'grace'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $lifePlain = @{ uid = 'grace'; secret = '1'; seqnum = '1' }

    $swUp = [System.Diagnostics.Stopwatch]::StartNew()
    $up1 = Send-Raw '/building/upgradeRoom' '{"roomSlotId":"slot_25","targetLevel":3}' $lifeHeaders
    $swUp.Stop()
    $upMs = $swUp.ElapsedMilliseconds
    Assert-True ($up1.Status -eq 200) "upgradeRoom status $($up1.Status) (expected 200, body: $(Body-Snippet $up1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($up1.ContentEncoding)) "upgradeRoom must stay identity (Content-Encoding '$($up1.ContentEncoding)')"
    Assert-True (-not ($up1.Bytes.Length -ge 2 -and $up1.Bytes[0] -eq 0x1f -and $up1.Bytes[1] -eq 0x8b)) 'upgradeRoom body has gzip magic'
    $up1Body = Parse-JsonBytes $up1.Bytes 'grace upgradeRoom'
    Assert-True ($null -eq $up1Body.PSObject.Properties['ts']) "upgradeRoom response must not carry ts: $($up1Body | ConvertTo-Json -Compress -Depth 8)"
    $upMod = Get-PathChild $up1Body 'playerDataDelta.modified' 'upgradeRoom body'
    Assert-True (@($upMod.PSObject.Properties).Count -eq 0) "max-level upgradeRoom modified must be empty, got $($up1Body | ConvertTo-Json -Compress -Depth 8)"
    $upAnon = Send-Raw '/building/upgradeRoom' '{"roomSlotId":"slot_25","targetLevel":3}' @{ uid = 'grace'; seqnum = '1' }
    Assert-True ($upAnon.Status -eq 401) "unauthenticated upgradeRoom status $($upAnon.Status) (expected 401)"

    Write-Step 'room lifecycle: grace upgradeRoom slot_99 (unknown slot) -> 200 empty delta'
    $up2 = Send-Raw '/building/upgradeRoom' '{"roomSlotId":"slot_99","targetLevel":2}' $lifeHeaders
    Assert-True ($up2.Status -eq 200) "unknown-slot upgradeRoom status $($up2.Status) (expected 200)"
    $up2Body = Parse-JsonBytes $up2.Bytes 'grace upgradeRoom slot_99'
    $up2Mod = Get-PathChild $up2Body 'playerDataDelta.modified' 'upgradeRoom slot_99 body'
    Assert-True (@($up2Mod.PSObject.Properties).Count -eq 0) "unknown-slot upgradeRoom modified must be empty, got $($up2Body | ConvertTo-Json -Compress -Depth 8)"

    # event.building <- next local 04:00/16:00 boundary (UTC+8) derived from FrozenTime.
    $lifeDayStart = [long]([math]::Floor(($FrozenTime + 28800) / 86400) * 86400)
    $lifeRem = [long](($FrozenTime + 28800) - $lifeDayStart)
    if ($lifeRem -le 14400) {
        $lifeBoundary = $lifeDayStart + 14400 - 28800
    } elseif ($lifeRem -le 57600) {
        $lifeBoundary = $lifeDayStart + 57600 - 28800
    } else {
        $lifeBoundary = $lifeDayStart + 86400 + 14400 - 28800
    }

    Write-Step "room lifecycle: grace completeUpgradeRoom {} -> 202, event.building=$lifeBoundary"
    $swComp = [System.Diagnostics.Stopwatch]::StartNew()
    $comp1 = Send-Raw '/building/completeUpgradeRoom' '{}' $lifeHeaders
    $swComp.Stop()
    $compMs = $swComp.ElapsedMilliseconds
    Assert-True ($comp1.Status -eq 202) "completeUpgradeRoom status $($comp1.Status) (expected 202, body: $(Body-Snippet $comp1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($comp1.ContentEncoding)) "completeUpgradeRoom must stay identity (Content-Encoding '$($comp1.ContentEncoding)')"
    $comp1Body = Parse-JsonBytes $comp1.Bytes 'grace completeUpgradeRoom'
    Assert-True ($null -eq $comp1Body.PSObject.Properties['ts']) "completeUpgradeRoom response must not carry ts: $($comp1Body | ConvertTo-Json -Compress -Depth 8)"
    $compEvent = Get-PathChild $comp1Body 'playerDataDelta.modified.event.building' 'completeUpgradeRoom body'
    Assert-Num $compEvent $lifeBoundary "completeUpgradeRoom event.building (next 04:00/16:00 boundary from FrozenTime $FrozenTime)"
    $compEmpty = Send-Raw '/building/completeUpgradeRoom' '' $lifeHeaders
    Assert-True ($compEmpty.Status -eq 202) "completeUpgradeRoom with an empty body status $($compEmpty.Status) (expected 202, server ignores the body)"

    Write-Step 'room lifecycle: grace degradeRoom slot_34 CONTROL (not degradable) -> 200 empty delta'
    $deg1 = Send-Raw '/building/degradeRoom' '{"roomSlotId":"slot_34"}' $lifeHeaders
    Assert-True ($deg1.Status -eq 200) "degradeRoom CONTROL status $($deg1.Status) (expected 200, body: $(Body-Snippet $deg1.Bytes))"
    $deg1Body = Parse-JsonBytes $deg1.Bytes 'grace degradeRoom slot_34'
    $deg1Mod = Get-PathChild $deg1Body 'playerDataDelta.modified' 'degradeRoom slot_34 body'
    Assert-True (@($deg1Mod.PSObject.Properties).Count -eq 0) "CONTROL degradeRoom modified must be empty, got $($deg1Body | ConvertTo-Json -Compress -Depth 8)"

    Write-Step 'room lifecycle: syncData + DORMITORY degrade (frees power) + POWER degrade (reject)'
    $syncL = Send-Raw '/account/syncData' '{"platform":2}' $lifePlain
    Assert-True ($syncL.Status -eq 200) "grace syncData status $($syncL.Status)"
    $syncLBody = Parse-JsonBytes $syncL.Bytes 'grace syncData'
    Assert-Num (Get-PathChild $syncLBody 'user.building.roomSlots.slot_25.level' 'grace syncData') 3 'persisted slot_25.level (still max)'
    Assert-Num (Get-PathChild $syncLBody 'user.building.roomSlots.slot_25.state' 'grace syncData') 2 'persisted slot_25.state (still built)'
    Assert-Num (Get-PathChild $syncLBody 'user.building.roomSlots.slot_34.level' 'grace syncData') 5 'persisted slot_34.level (CONTROL untouched)'
    Assert-Num (Get-PathChild $syncLBody 'user.event.building' 'grace syncData') $lifeBoundary 'persisted event.building after completeUpgradeRoom'
    $lifeSlots = Get-PathChild $syncLBody 'user.building.roomSlots' 'grace syncData'
    $dormSlot = $null
    $dormLevel = $null
    $powerSlot = $null
    foreach ($prop in $lifeSlots.PSObject.Properties) {
        if ($null -eq $dormSlot -and $prop.Value.roomId -eq 'DORMITORY') {
            $dormSlot = $prop.Name
            $dormLevel = $prop.Value.level
        }
        if ($null -eq $powerSlot -and $prop.Value.roomId -eq 'POWER') {
            $powerSlot = $prop.Name
        }
    }
    Assert-True ($null -ne $dormSlot) 'grace syncData must contain a DORMITORY room slot'
    Assert-True ($null -ne $powerSlot) 'grace syncData must contain a POWER room slot'

    # DORMITORY 5 -> 4 uses LESS power (-65 -> -45), so the power check passes and the
    # downgrade goes through (state stays 2, no material payback).
    $deg2 = Send-Raw '/building/degradeRoom' ('{"roomSlotId":"' + $dormSlot + '"}') $lifeHeaders
    Assert-True ($deg2.Status -eq 200) "degradeRoom $dormSlot status $($deg2.Status) (expected 200, body: $(Body-Snippet $deg2.Bytes))"
    $deg2Body = Parse-JsonBytes $deg2.Bytes 'grace degradeRoom dorm'
    $deg2Level = Get-PathChild $deg2Body ('playerDataDelta.modified.building.roomSlots.' + $dormSlot + '.level') 'degradeRoom dorm body'
    Assert-Num $deg2Level ($dormLevel - 1) "degradeRoom $dormSlot new level"
    Assert-True ($null -eq $deg2Body.PSObject.Properties['payback']) "degradeRoom must not return payback: $($deg2Body | ConvertTo-Json -Compress -Depth 8)"

    # POWER 3 -> 2 removes 140 supply; the balance is now only +20 after the dormitory
    # downgrade, so the power check rejects with an empty delta.
    $deg3 = Send-Raw '/building/degradeRoom' ('{"roomSlotId":"' + $powerSlot + '"}') $lifeHeaders
    Assert-True ($deg3.Status -eq 200) "degradeRoom $powerSlot status $($deg3.Status) (expected 200, body: $(Body-Snippet $deg3.Bytes))"
    $deg3Body = Parse-JsonBytes $deg3.Bytes 'grace degradeRoom power'
    $deg3Mod = Get-PathChild $deg3Body 'playerDataDelta.modified' 'degradeRoom power body'
    Assert-True (@($deg3Mod.PSObject.Properties).Count -eq 0) "power-short degradeRoom modified must be empty, got $($deg3Body | ConvertTo-Json -Compress -Depth 8)"

    $syncL2 = Send-Raw '/account/syncData' '{"platform":2}' $lifePlain
    $syncL2Body = Parse-JsonBytes $syncL2.Bytes 'grace syncData after degrade'
    $dormAfter = Get-PathChild $syncL2Body ('user.building.roomSlots.' + $dormSlot + '.level') 'grace syncData after degrade'
    Assert-Num $dormAfter ($dormLevel - 1) "persisted $dormSlot.level (successful downgrade)"
    $powerAfter = Get-PathChild $syncL2Body ('user.building.roomSlots.' + $powerSlot + '.level') 'grace syncData after degrade'
    Assert-Num $powerAfter 3 "persisted $powerSlot.level (rejected downgrade must not change it)"

    Write-Step 'room lifecycle: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badLifeBody in @('{}', '{"roomSlotId":"slot_25"}', '{"roomSlotId":"slot_25","targetLevel":"x"}', 'not json')) {
        $badUp = Send-Raw '/building/upgradeRoom' $badLifeBody $lifeHeaders
        Assert-True ($badUp.Status -eq 400) "malformed upgradeRoom body '$badLifeBody' status $($badUp.Status) (expected 400)"
        $badUpJson = Parse-JsonBytes $badUp.Bytes 'malformed upgradeRoom body'
        $badUpCode = Get-JsonChild $badUpJson 'code' 'malformed upgradeRoom body'
        Assert-True ($badUpCode -eq 'BAD_REQUEST') "malformed upgradeRoom code = '$badUpCode' (expected BAD_REQUEST)"
    }
    foreach ($badDegBody in @('{}', '{"targetLevel":1}', '{"roomSlotId":7}')) {
        $badDeg = Send-Raw '/building/degradeRoom' $badDegBody $lifeHeaders
        Assert-True ($badDeg.Status -eq 400) "malformed degradeRoom body '$badDegBody' status $($badDeg.Status) (expected 400)"
        $badDegJson = Parse-JsonBytes $badDeg.Bytes 'malformed degradeRoom body'
        $badDegCode = Get-JsonChild $badDegJson 'code' 'malformed degradeRoom body'
        Assert-True ($badDegCode -eq 'BAD_REQUEST') "malformed degradeRoom code = '$badDegCode' (expected BAD_REQUEST)"
    }
    $compAnon = Send-Raw '/building/completeUpgradeRoom' '{}' @{ uid = 'grace'; seqnum = '1' }
    Assert-True ($compAnon.Status -eq 401) "unauthenticated completeUpgradeRoom status $($compAnon.Status) (expected 401)"
    $degAnon = Send-Raw '/building/degradeRoom' '{"roomSlotId":"slot_34"}' @{ uid = 'grace'; seqnum = '1' }
    Assert-True ($degAnon.Status -eq 401) "unauthenticated degradeRoom status $($degAnon.Status) (expected 401)"
    Write-Step "room lifecycle ok: upgrade max/unknown -> empty delta (up=$upMs ms); complete 202 event=$lifeBoundary (comp=$compMs ms); CONTROL degrade rejected, $dormSlot $dormLevel->$($dormLevel - 1) ok, $powerSlot rejected (power); syncData persists; 400 BAD_REQUEST 7/7, 401 anon"

    # ---- 13) batchRestChar: explicit rest + auto-dorm no-op + 400/401 ----
    # The seed save has MANUFACTURE slot_15 = [141,11,22]; resting char 11 clears it
    # to [141,-1,22]. The remainder of the save holds no unoccupied char with ap == 0,
    # so the dorm auto-fill finds no candidate and {} is a pure no-op. Unlike
    # batchChangeWorkChar (202) the reference answers this endpoint with 200.
    Write-Step 'batchRestChar: heidi slot_15 [141,11,22] rest char 11 -> [141,-1,22]'
    $heidi = Login 'heidi'
    Assert-True ($heidi.result -eq 0 -and $heidi.uid -eq 'heidi') "heidi login: $($heidi | ConvertTo-Json -Compress)"
    $restHeaders = @{ uid = 'heidi'; secret = '1'; seqnum = '1' }
    $restPlain = @{ uid = 'heidi'; secret = '1'; seqnum = '1' }

    $swRest = [System.Diagnostics.Stopwatch]::StartNew()
    $rest1 = Send-Raw '/building/batchRestChar' '{"charInstIdList":[11]}' $restHeaders
    $swRest.Stop()
    $restMs = $swRest.ElapsedMilliseconds
    Assert-True ($rest1.Status -eq 200) "batchRestChar status $($rest1.Status) (expected 200, NOT 202; body: $(Body-Snippet $rest1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($rest1.ContentEncoding)) "batchRestChar must stay identity (Content-Encoding '$($rest1.ContentEncoding)')"
    Assert-True (-not ($rest1.Bytes.Length -ge 2 -and $rest1.Bytes[0] -eq 0x1f -and $rest1.Bytes[1] -eq 0x8b)) 'batchRestChar body has gzip magic'
    $rest1Body = Parse-JsonBytes $rest1.Bytes 'heidi batchRestChar'
    Assert-True ($null -eq $rest1Body.PSObject.Properties['ts']) "batchRestChar must not carry ts: $($rest1Body | ConvertTo-Json -Compress -Depth 8)"
    $restIds = @(Get-PathChild $rest1Body 'playerDataDelta.modified.building.roomSlots.slot_15.charInstIds' 'batchRestChar delta')
    Compare-Json $restIds @(141, -1, 22) 'batchRestChar delta slot_15.charInstIds'

    $swRestSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncR = Send-Raw '/account/syncData' '{"platform":2}' $restPlain
    $swRestSync.Stop()
    $restSyncMs = $swRestSync.ElapsedMilliseconds
    Assert-True ($syncR.Status -eq 200) "heidi syncData after batchRestChar status $($syncR.Status)"
    $syncRBody = Parse-JsonBytes $syncR.Bytes 'heidi syncData after batchRestChar'
    $syncRIds = @(Get-PathChild $syncRBody 'user.building.roomSlots.slot_15.charInstIds' 'heidi syncData slot_15')
    Compare-Json $syncRIds @(141, -1, 22) 'heidi syncData slot_15.charInstIds'

    # No ap==0 unoccupied char in the save -> empty body is a byte-exact no-op.
    $emptyRest = Send-Raw '/building/batchRestChar' '{}' $restHeaders
    Assert-True ($emptyRest.Status -eq 200) "empty-body batchRestChar status $($emptyRest.Status) (expected 200)"
    Assert-True ([string]::IsNullOrEmpty($emptyRest.ContentEncoding)) "empty-body batchRestChar must stay identity (Content-Encoding '$($emptyRest.ContentEncoding)')"
    $emptyRestText = [System.Text.Encoding]::UTF8.GetString($emptyRest.Bytes)
    Assert-True ($emptyRestText -eq '{"playerDataDelta":{"modified":{},"deleted":{}}}') "empty-body batchRestChar body is not the exact no-op: $emptyRestText"

    Write-Step 'batchRestChar: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badRestBody in @('[]', '1', '{"charInstIdList":"x"}', '{"charInstIdList":[1,"x"]}', 'not json')) {
        $badRest = Send-Raw '/building/batchRestChar' $badRestBody $restHeaders
        Assert-True ($badRest.Status -eq 400) "malformed batchRestChar body '$badRestBody' status $($badRest.Status) (expected 400)"
        $badRestJson = Parse-JsonBytes $badRest.Bytes 'malformed batchRestChar body'
        Assert-Num (Get-JsonChild $badRestJson 'status' 'malformed batchRestChar body') 1 'malformed batchRestChar status field'
        $badRestCode = Get-JsonChild $badRestJson 'code' 'malformed batchRestChar body'
        Assert-True ($badRestCode -eq 'BAD_REQUEST') "malformed batchRestChar code = '$badRestCode' (expected BAD_REQUEST)"
    }
    $restAnon = Send-Raw '/building/batchRestChar' '{}' @{ uid = 'heidi'; seqnum = '1' }
    Assert-True ($restAnon.Status -eq 401) "unauthenticated batchRestChar status $($restAnon.Status) (expected 401)"
    Write-Step "batchRestChar ok: slot_15 [141,11,22] -> [141,-1,22] in $restMs ms (sync $restSyncMs ms); empty body byte-exact no-op; 400 BAD_REQUEST 5/5, 401 anon"

    # ---- 14) useOnePresetQueue: 202 preset pick + no-op groups + 400/401 ----
    # CONTROL slot_34 seed roster = [170,307,190,128,278] and its single preset
    # group is [170,190,128,278,307] -> applied and persisted. MEETING slot_36
    # preset groups are [[213,160],[197,253]]; the second one holds TRAINING trainee
    # 253, so only the first (already the current roster) is applicable -> no-op
    # delta. Like batchChangeWorkChar the reference answers 202 (not 200).
    Write-Step 'useOnePresetQueue: ivy slot_34 preset [170,190,128,278,307] -> 202 applied'
    $ivy = Login 'ivy'
    Assert-True ($ivy.result -eq 0 -and $ivy.uid -eq 'ivy') "ivy login: $($ivy | ConvertTo-Json -Compress)"
    $presetHeaders = @{ uid = 'ivy'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $presetPlain = @{ uid = 'ivy'; secret = '1'; seqnum = '1' }

    $swPreset = [System.Diagnostics.Stopwatch]::StartNew()
    $preset1 = Send-Raw '/building/useOnePresetQueue' '{"slotId":"slot_34"}' $presetHeaders
    $swPreset.Stop()
    $presetMs = $swPreset.ElapsedMilliseconds
    Assert-True ($preset1.Status -eq 202) "useOnePresetQueue slot_34 status $($preset1.Status) (expected 202, body: $(Body-Snippet $preset1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($preset1.ContentEncoding)) "useOnePresetQueue must stay identity (Content-Encoding '$($preset1.ContentEncoding)')"
    Assert-True (-not ($preset1.Bytes.Length -ge 2 -and $preset1.Bytes[0] -eq 0x1f -and $preset1.Bytes[1] -eq 0x8b)) 'useOnePresetQueue body has gzip magic'
    $preset1Body = Parse-JsonBytes $preset1.Bytes 'ivy useOnePresetQueue slot_34'
    Assert-True ($null -eq $preset1Body.PSObject.Properties['ts']) "useOnePresetQueue must not carry ts: $($preset1Body | ConvertTo-Json -Compress -Depth 8)"
    $presetIds = @(Get-PathChild $preset1Body 'playerDataDelta.modified.building.roomSlots.slot_34.charInstIds' 'useOnePresetQueue delta')
    Compare-Json $presetIds @(170, 190, 128, 278, 307) 'useOnePresetQueue delta slot_34.charInstIds'

    $swPresetSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncP = Send-Raw '/account/syncData' '{"platform":2}' $presetPlain
    $swPresetSync.Stop()
    $presetSyncMs = $swPresetSync.ElapsedMilliseconds
    Assert-True ($syncP.Status -eq 200) "ivy syncData after useOnePresetQueue status $($syncP.Status)"
    $syncPBody = Parse-JsonBytes $syncP.Bytes 'ivy syncData after useOnePresetQueue'
    $persistIds = @(Get-PathChild $syncPBody 'user.building.roomSlots.slot_34.charInstIds' 'ivy syncData slot_34')
    Compare-Json $persistIds @(170, 190, 128, 278, 307) 'ivy syncData slot_34.charInstIds'

    # slot_36: the only applicable preset group already equals the current roster.
    $swPresetNoop = [System.Diagnostics.Stopwatch]::StartNew()
    $preset2 = Send-Raw '/building/useOnePresetQueue' '{"slotId":"slot_36"}' $presetHeaders
    $swPresetNoop.Stop()
    $presetNoopMs = $swPresetNoop.ElapsedMilliseconds
    Assert-True ($preset2.Status -eq 202) "useOnePresetQueue slot_36 status $($preset2.Status) (expected 202, body: $(Body-Snippet $preset2.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($preset2.ContentEncoding)) "slot_36 no-op must stay identity (Content-Encoding '$($preset2.ContentEncoding)')"
    $preset2Body = Parse-JsonBytes $preset2.Bytes 'ivy useOnePresetQueue slot_36'
    $preset2Mod = Get-PathChild $preset2Body 'playerDataDelta.modified' 'useOnePresetQueue slot_36 body'
    Assert-True (@($preset2Mod.PSObject.Properties).Count -eq 0) "slot_36 modified must be empty, got $($preset2Body | ConvertTo-Json -Compress -Depth 8)"

    # No slotId at all -> no-op.
    $swPresetEmpty = [System.Diagnostics.Stopwatch]::StartNew()
    $preset3 = Send-Raw '/building/useOnePresetQueue' '{}' $presetHeaders
    $swPresetEmpty.Stop()
    $presetEmptyMs = $swPresetEmpty.ElapsedMilliseconds
    Assert-True ($preset3.Status -eq 202) "empty-body useOnePresetQueue status $($preset3.Status) (expected 202)"
    $preset3Body = Parse-JsonBytes $preset3.Bytes 'ivy empty useOnePresetQueue'
    $preset3Mod = Get-PathChild $preset3Body 'playerDataDelta.modified' 'useOnePresetQueue empty body'
    Assert-True (@($preset3Mod.PSObject.Properties).Count -eq 0) "empty-body modified must be empty, got $($preset3Body | ConvertTo-Json -Compress -Depth 8)"

    # Both no-op calls must have left the rosters alone.
    $syncP2 = Send-Raw '/account/syncData' '{"platform":2}' $presetPlain
    Assert-True ($syncP2.Status -eq 200) "ivy syncData after preset no-ops status $($syncP2.Status)"
    $syncP2Body = Parse-JsonBytes $syncP2.Bytes 'ivy syncData after preset no-ops'
    $p36Ids = @(Get-PathChild $syncP2Body 'user.building.roomSlots.slot_36.charInstIds' 'ivy syncData slot_36')
    Compare-Json $p36Ids @(213, 160) 'ivy syncData slot_36.charInstIds'
    $p34Ids = @(Get-PathChild $syncP2Body 'user.building.roomSlots.slot_34.charInstIds' 'ivy syncData slot_34 after no-ops')
    Compare-Json $p34Ids @(170, 190, 128, 278, 307) 'ivy syncData slot_34.charInstIds after no-ops'

    Write-Step 'useOnePresetQueue: malformed bodies -> 400 BAD_REQUEST'
    foreach ($badPresetBody in @('[]', '1', '{"slotId":5}', 'not json')) {
        $badPreset = Send-Raw '/building/useOnePresetQueue' $badPresetBody $presetHeaders
        Assert-True ($badPreset.Status -eq 400) "malformed useOnePresetQueue body '$badPresetBody' status $($badPreset.Status) (expected 400)"
        $badPresetJson = Parse-JsonBytes $badPreset.Bytes 'malformed useOnePresetQueue body'
        Assert-Num (Get-JsonChild $badPresetJson 'status' 'malformed useOnePresetQueue body') 1 'malformed useOnePresetQueue status field'
        $badPresetCode = Get-JsonChild $badPresetJson 'code' 'malformed useOnePresetQueue body'
        Assert-True ($badPresetCode -eq 'BAD_REQUEST') "malformed useOnePresetQueue code = '$badPresetCode' (expected BAD_REQUEST)"
    }
    $presetAnon = Send-Raw '/building/useOnePresetQueue' '{"slotId":"slot_34"}' @{ uid = 'ivy'; seqnum = '1' }
    Assert-True ($presetAnon.Status -eq 401) "unauthenticated useOnePresetQueue status $($presetAnon.Status) (expected 401)"
    Write-Step "useOnePresetQueue ok: slot_34 -> [170,190,128,278,307] in $presetMs ms (sync $presetSyncMs ms); slot_36/{} no-op (noop $presetNoopMs ms, empty $presetEmptyMs ms), rosters unchanged; 400 BAD_REQUEST 4/4, 401 anon"

    # ---- 15) preset queue CRUD: add / edit / delete (200 + delta) + 400/401 ----
    # The reference routes.ts:553-574 use res.send, so all three endpoints answer
    # 200 (not the 202 used by batchChangeWorkChar/useOnePresetQueue). CONTROL
    # slot_34 starts with one group [[170,190,128,278,307]]; the explicit list
    # [11,22,-1,-1,-1] is appended verbatim (no capacity/roster filtering), then
    # edited at index 1 and finally deleted again. Empty/no-queue/same-value
    # requests must not dirty the save (empty modified); delta carries the whole
    # presetQueue array.
    Write-Step 'presetCrud: judy slot_34 add [11,22,-1,-1,-1] -> 200, 2 groups'
    $judy = Login 'judy'
    Assert-True ($judy.result -eq 0 -and $judy.uid -eq 'judy') "judy login: $($judy | ConvertTo-Json -Compress)"
    $crudHeaders = @{ uid = 'judy'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $crudPlain = @{ uid = 'judy'; secret = '1'; seqnum = '1' }

    $swCrudSync0 = [System.Diagnostics.Stopwatch]::StartNew()
    $syncJ = Send-Raw '/account/syncData' '{"platform":2}' $crudPlain
    $swCrudSync0.Stop()
    Assert-True ($syncJ.Status -eq 200) "judy baseline syncData status $($syncJ.Status)"
    $syncJBody = Parse-JsonBytes $syncJ.Bytes 'judy baseline syncData'
    # Direct member access keeps the outer array (a helper return would enumerate one level).
    $jGroups = $syncJBody.user.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($jGroups.Count -eq 1) "judy baseline presetQueue groups $($jGroups.Count) (expected 1)"
    Compare-Json @($jGroups[0]) @(170, 190, 128, 278, 307) 'judy baseline presetQueue[0]'

    $swCrudAdd = [System.Diagnostics.Stopwatch]::StartNew()
    $addQ = Send-Raw '/building/addPresetQueue' '{"slotId":"slot_34","charInstIdList":[11,22,-1,-1,-1]}' $crudHeaders
    $swCrudAdd.Stop()
    $crudAddMs = $swCrudAdd.ElapsedMilliseconds
    Assert-True ($addQ.Status -eq 200) "addPresetQueue status $($addQ.Status) (expected 200, not 202; body: $(Body-Snippet $addQ.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($addQ.ContentEncoding)) "addPresetQueue must stay identity (Content-Encoding '$($addQ.ContentEncoding)')"
    $addQBody = Parse-JsonBytes $addQ.Bytes 'judy addPresetQueue'
    Assert-True ($null -eq $addQBody.PSObject.Properties['ts']) "addPresetQueue must not carry ts: $($addQBody | ConvertTo-Json -Compress -Depth 8)"
    $addQGroups = $addQBody.playerDataDelta.modified.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($addQGroups.Count -eq 2) "addPresetQueue delta groups $($addQGroups.Count) (expected 2): $($addQBody | ConvertTo-Json -Compress -Depth 10)"
    Compare-Json @($addQGroups[0]) @(170, 190, 128, 278, 307) 'addPresetQueue delta presetQueue[0]'
    Compare-Json @($addQGroups[1]) @(11, 22, -1, -1, -1) 'addPresetQueue delta presetQueue[1]'

    $swCrudSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncJA = Send-Raw '/account/syncData' '{"platform":2}' $crudPlain
    $swCrudSync.Stop()
    $crudSyncMs = $swCrudSync.ElapsedMilliseconds
    Assert-True ($syncJA.Status -eq 200) "judy syncData after addPresetQueue status $($syncJA.Status)"
    $syncJABody = Parse-JsonBytes $syncJA.Bytes 'judy syncData after addPresetQueue'
    $jAdded = $syncJABody.user.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($jAdded.Count -eq 2) "judy syncData presetQueue groups after add $($jAdded.Count) (expected 2)"
    Compare-Json @($jAdded[0]) @(170, 190, 128, 278, 307) 'judy syncData presetQueue[0] after add'
    Compare-Json @($jAdded[1]) @(11, 22, -1, -1, -1) 'judy syncData presetQueue[1] after add'

    Write-Step 'presetCrud: edit index 1 -> [5,6,-1,-1,-1]'
    $swCrudEdit = [System.Diagnostics.Stopwatch]::StartNew()
    $editQ = Send-Raw '/building/editPresetQueue' '{"slotId":"slot_34","index":1,"queue":[5,6,-1,-1,-1]}' $crudHeaders
    $swCrudEdit.Stop()
    $crudEditMs = $swCrudEdit.ElapsedMilliseconds
    Assert-True ($editQ.Status -eq 200) "editPresetQueue status $($editQ.Status) (expected 200, body: $(Body-Snippet $editQ.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($editQ.ContentEncoding)) "editPresetQueue must stay identity (Content-Encoding '$($editQ.ContentEncoding)')"
    $editQBody = Parse-JsonBytes $editQ.Bytes 'judy editPresetQueue'
    Assert-True ($null -eq $editQBody.PSObject.Properties['ts']) "editPresetQueue must not carry ts"
    $editQGroups = $editQBody.playerDataDelta.modified.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($editQGroups.Count -eq 2) "editPresetQueue delta groups $($editQGroups.Count) (expected 2): $($editQBody | ConvertTo-Json -Compress -Depth 10)"
    Compare-Json @($editQGroups[1]) @(5, 6, -1, -1, -1) 'editPresetQueue delta presetQueue[1]'

    $swCrudSync2 = [System.Diagnostics.Stopwatch]::StartNew()
    $syncJE = Send-Raw '/account/syncData' '{"platform":2}' $crudPlain
    $swCrudSync2.Stop()
    $crudSync2Ms = $swCrudSync2.ElapsedMilliseconds
    Assert-True ($syncJE.Status -eq 200) "judy syncData after editPresetQueue status $($syncJE.Status)"
    $syncJEBody = Parse-JsonBytes $syncJE.Bytes 'judy syncData after editPresetQueue'
    $jEdited = $syncJEBody.user.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($jEdited.Count -eq 2) "judy syncData presetQueue groups after edit $($jEdited.Count) (expected 2)"
    Compare-Json @($jEdited[0]) @(170, 190, 128, 278, 307) 'judy syncData presetQueue[0] after edit'
    Compare-Json @($jEdited[1]) @(5, 6, -1, -1, -1) 'judy syncData presetQueue[1] after edit'

    Write-Step 'presetCrud: delete index 1 via roomSlotId alias -> 200, 1 group'
    $swCrudDel = [System.Diagnostics.Stopwatch]::StartNew()
    $delQ = Send-Raw '/building/deletePresetQueue' '{"roomSlotId":"slot_34","index":1}' $crudHeaders
    $swCrudDel.Stop()
    $crudDelMs = $swCrudDel.ElapsedMilliseconds
    Assert-True ($delQ.Status -eq 200) "deletePresetQueue status $($delQ.Status) (expected 200, body: $(Body-Snippet $delQ.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($delQ.ContentEncoding)) "deletePresetQueue must stay identity (Content-Encoding '$($delQ.ContentEncoding)')"
    $delQBody = Parse-JsonBytes $delQ.Bytes 'judy deletePresetQueue'
    Assert-True ($null -eq $delQBody.PSObject.Properties['ts']) "deletePresetQueue must not carry ts"
    $delQGroups = $delQBody.playerDataDelta.modified.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($delQGroups.Count -eq 1) "deletePresetQueue delta groups $($delQGroups.Count) (expected 1): $($delQBody | ConvertTo-Json -Compress -Depth 10)"
    Compare-Json @($delQGroups[0]) @(170, 190, 128, 278, 307) 'deletePresetQueue delta presetQueue[0]'

    $swCrudSync3 = [System.Diagnostics.Stopwatch]::StartNew()
    $syncJD = Send-Raw '/account/syncData' '{"platform":2}' $crudPlain
    $swCrudSync3.Stop()
    $crudSync3Ms = $swCrudSync3.ElapsedMilliseconds
    Assert-True ($syncJD.Status -eq 200) "judy syncData after deletePresetQueue status $($syncJD.Status)"
    $syncJDBody = Parse-JsonBytes $syncJD.Bytes 'judy syncData after deletePresetQueue'
    $jDeleted = $syncJDBody.user.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($jDeleted.Count -eq 1) "judy syncData presetQueue groups after delete $($jDeleted.Count) (expected 1)"
    Compare-Json @($jDeleted[0]) @(170, 190, 128, 278, 307) 'judy syncData presetQueue[0] after delete'

    Write-Step 'presetCrud: empty bodies / edit without queue / same-value edit -> 200 empty modified'
    foreach ($crudPath in @('addPresetQueue', 'deletePresetQueue', 'editPresetQueue')) {
        $crudEmpty = Send-Raw ("/building/" + $crudPath) '{}' $crudHeaders
        Assert-True ($crudEmpty.Status -eq 200) "empty-body $crudPath status $($crudEmpty.Status) (expected 200)"
        $crudEmptyBody = Parse-JsonBytes $crudEmpty.Bytes ("judy empty " + $crudPath)
        Assert-True ($null -eq $crudEmptyBody.PSObject.Properties['ts']) "empty-body $crudPath must not carry ts"
        $crudEmptyMod = Get-PathChild $crudEmptyBody 'playerDataDelta.modified' ("empty " + $crudPath + " body")
        Assert-True (@($crudEmptyMod.PSObject.Properties).Count -eq 0) "empty-body $crudPath modified must be empty, got $($crudEmptyBody | ConvertTo-Json -Compress -Depth 8)"
    }

    $editNoQueue = Send-Raw '/building/editPresetQueue' '{"slotId":"slot_34","index":0}' $crudHeaders
    Assert-True ($editNoQueue.Status -eq 200) "editPresetQueue without queue status $($editNoQueue.Status) (expected 200)"
    $editNoQueueBody = Parse-JsonBytes $editNoQueue.Bytes 'judy editPresetQueue without queue'
    $editNoQueueMod = Get-PathChild $editNoQueueBody 'playerDataDelta.modified' 'editPresetQueue without queue'
    Assert-True (@($editNoQueueMod.PSObject.Properties).Count -eq 0) "edit without queue must be a no-op, got $($editNoQueueBody | ConvertTo-Json -Compress -Depth 8)"

    $editSame = Send-Raw '/building/editPresetQueue' '{"slotId":"slot_34","index":0,"queue":[170,190,128,278,307]}' $crudHeaders
    Assert-True ($editSame.Status -eq 200) "same-value editPresetQueue status $($editSame.Status) (expected 200)"
    $editSameBody = Parse-JsonBytes $editSame.Bytes 'judy same-value editPresetQueue'
    $editSameMod = Get-PathChild $editSameBody 'playerDataDelta.modified' 'same-value editPresetQueue'
    Assert-True (@($editSameMod.PSObject.Properties).Count -eq 0) "same-value edit must not dirty the save, got $($editSameBody | ConvertTo-Json -Compress -Depth 8)"

    $syncJN = Send-Raw '/account/syncData' '{"platform":2}' $crudPlain
    Assert-True ($syncJN.Status -eq 200) "judy syncData after CRUD no-ops status $($syncJN.Status)"
    $syncJNBody = Parse-JsonBytes $syncJN.Bytes 'judy syncData after CRUD no-ops'
    $jNoop = $syncJNBody.user.building.rooms.CONTROL.slot_34.presetQueue
    Assert-True ($jNoop.Count -eq 1) "no-op presetQueue groups $($jNoop.Count) (expected 1)"
    Compare-Json @($jNoop[0]) @(170, 190, 128, 278, 307) 'judy syncData presetQueue[0] after no-ops'

    Write-Step 'presetCrud: malformed bodies -> 400 BAD_REQUEST'
    $badCrudCases = @(
        @{ Path = 'addPresetQueue'; Body = '[]' },
        @{ Path = 'addPresetQueue'; Body = '{"slotId":5}' },
        @{ Path = 'deletePresetQueue'; Body = '{"index":"x"}' },
        @{ Path = 'editPresetQueue'; Body = '{"queue":"x"}' },
        @{ Path = 'editPresetQueue'; Body = 'not json' }
    )
    foreach ($crudCase in $badCrudCases) {
        $badCrud = Send-Raw ("/building/" + $crudCase.Path) $crudCase.Body $crudHeaders
        Assert-True ($badCrud.Status -eq 400) "malformed $($crudCase.Path) '$($crudCase.Body)' status $($badCrud.Status) (expected 400)"
        $badCrudJson = Parse-JsonBytes $badCrud.Bytes ("malformed " + $crudCase.Path + " body")
        Assert-Num (Get-JsonChild $badCrudJson 'status' 'malformed preset CRUD body') 1 'malformed preset CRUD status field'
        $badCrudCode = Get-JsonChild $badCrudJson 'code' 'malformed preset CRUD body'
        Assert-True ($badCrudCode -eq 'BAD_REQUEST') "malformed $($crudCase.Path) code = '$badCrudCode' (expected BAD_REQUEST)"
    }

    foreach ($crudPath in @('addPresetQueue', 'deletePresetQueue', 'editPresetQueue')) {
        $crudAnon = Send-Raw ("/building/" + $crudPath) '{"slotId":"slot_34","index":0}' @{ uid = 'judy'; seqnum = '1' }
        Assert-True ($crudAnon.Status -eq 401) "unauthenticated $crudPath status $($crudAnon.Status) (expected 401)"
    }
    Write-Step "presetCrud ok: add/edit/delete 200 identity no-ts in $crudAddMs/$crudEditMs/$($crudDelMs) ms (sync $($crudSyncMs+$crudSync2Ms+$crudSync3Ms) ms), no-op empty deltas, 400 BAD_REQUEST 5/5, 401 anon"

    # ---- 16) building settings: changeBGM + setBuildingAssist (200 + delta) ----
    # Both endpoints answer 200 (contract status; not 202) with {playerDataDelta},
    # identity JSON and no ts. Seed save: music.selected = bgm_building_default,
    # building.assist = [309,302,47,294,259]. BGM id is validated against the
    # content package (building_data.MusicData.MusicDatas); unknown track ->
    # byte-stable 400 BGM_UNKNOWN. setBuildingAssist only accepts an existing
    # troop.chars instance (-1 clears a slot); 47 already sits at index 2, so
    # moving it to slot 0 must clear index 2 -> [47,302,-1,294,259]; an
    # out-of-range type is a 200 no-op. kate is a fresh uid (judy belongs to
    # section 15).
    Write-Step 'settings: kate baseline music.selected + assist from the real save'
    $kate = Login 'kate'
    Assert-True ($kate.result -eq 0 -and $kate.uid -eq 'kate') "kate login: $($kate | ConvertTo-Json -Compress)"
    $setHeaders = @{ uid = 'kate'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $setPlain = @{ uid = 'kate'; secret = '1'; seqnum = '1' }

    $syncK0 = Send-Raw '/account/syncData' '{"platform":2}' $setPlain
    Assert-True ($syncK0.Status -eq 200) "kate baseline syncData status $($syncK0.Status)"
    $syncK0Body = Parse-JsonBytes $syncK0.Bytes 'kate baseline syncData'
    $kMusic0 = $syncK0Body.user.building.music.selected
    Assert-True ($kMusic0 -eq 'bgm_building_default') "kate baseline music.selected = '$kMusic0' (expected bgm_building_default)"
    $kAssist0 = @(Get-PathChild $syncK0Body 'user.building.assist' 'kate baseline syncData')
    Compare-Json $kAssist0 @(309, 302, 47, 294, 259) 'kate baseline building.assist'

    # Static business-error bodies are byte-stable contract strings (the msg field
    # is CJK; build it from code points so this file stays pure ASCII).
    $bgmUnknownMsg = -join @(0x672A, 0x77E5, 0x80CC, 0x666F, 0x97F3, 0x4E50 | ForEach-Object { [char]$_ })
    $bgmUnknownJson = '{"status":1,"msg":"' + $bgmUnknownMsg + '","code":"BGM_UNKNOWN"}'
    $charUnknownMsg = -join @(0x672A, 0x77E5, 0x5E72, 0x5458, 0x5B9E, 0x4F8B | ForEach-Object { [char]$_ })
    $charUnknownJson = '{"status":1,"msg":"' + $charUnknownMsg + '","code":"CHAR_INST_NOT_FOUND"}'

    Write-Step 'settings: changeBGM bgm_building_default -> bgm_bg_default'
    $swBgm = [System.Diagnostics.Stopwatch]::StartNew()
    $bgm1 = Send-Raw '/building/changeBGM' '{"musicId":"bgm_bg_default"}' $setHeaders
    $swBgm.Stop()
    $bgmMs = $swBgm.ElapsedMilliseconds
    Assert-True ($bgm1.Status -eq 200) "changeBGM status $($bgm1.Status) (expected 200, not 202; body: $(Body-Snippet $bgm1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($bgm1.ContentEncoding)) "changeBGM must stay identity (Content-Encoding '$($bgm1.ContentEncoding)')"
    $bgm1Body = Parse-JsonBytes $bgm1.Bytes 'kate changeBGM'
    Assert-True ($null -eq $bgm1Body.PSObject.Properties['ts']) "changeBGM must not carry ts: $($bgm1Body | ConvertTo-Json -Compress -Depth 8)"
    $bgmSelected = Get-PathChild $bgm1Body 'playerDataDelta.modified.building.music.selected' 'changeBGM delta'
    Assert-True ($bgmSelected -eq 'bgm_bg_default') "changeBGM delta selected = '$bgmSelected' (expected bgm_bg_default)"

    $swBgmSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncKB = Send-Raw '/account/syncData' '{"platform":2}' $setPlain
    $swBgmSync.Stop()
    $bgmSyncMs = $swBgmSync.ElapsedMilliseconds
    Assert-True ($syncKB.Status -eq 200) "kate syncData after changeBGM status $($syncKB.Status)"
    $syncKBBody = Parse-JsonBytes $syncKB.Bytes 'kate syncData after changeBGM'
    $kMusic1 = $syncKBBody.user.building.music.selected
    Assert-True ($kMusic1 -eq 'bgm_bg_default') "kate syncData music.selected = '$kMusic1' (expected bgm_bg_default)"

    $bgm2 = Send-Raw '/building/changeBGM' '{"musicId":"bgm_bg_default"}' $setHeaders
    Assert-True ($bgm2.Status -eq 200) "repeat changeBGM status $($bgm2.Status) (expected 200)"
    Assert-True ([string]::IsNullOrEmpty($bgm2.ContentEncoding)) "repeat changeBGM must stay identity"
    $bgm2Body = Parse-JsonBytes $bgm2.Bytes 'kate repeat changeBGM'
    Assert-True ($null -eq $bgm2Body.PSObject.Properties['ts']) "repeat changeBGM must not carry ts"
    $bgm2Mod = Get-PathChild $bgm2Body 'playerDataDelta.modified' 'repeat changeBGM body'
    Assert-True (@($bgm2Mod.PSObject.Properties).Count -eq 0) "repeat changeBGM modified must be empty, got $($bgm2Body | ConvertTo-Json -Compress -Depth 8)"

    Write-Step 'settings: unknown BGM -> 400 byte-exact BGM_UNKNOWN'
    $bgmBad = Send-Raw '/building/changeBGM' '{"musicId":"bgm_not_a_real_track"}' $setHeaders
    Assert-True ($bgmBad.Status -eq 400) "unknown changeBGM status $($bgmBad.Status) (expected 400, body: $(Body-Snippet $bgmBad.Bytes))"
    Assert-BytesEqual $bgmBad.Bytes ([System.Text.Encoding]::UTF8.GetBytes($bgmUnknownJson)) 'unknown BGM 400 body'
    $bgmBadJson = Parse-JsonBytes $bgmBad.Bytes 'unknown changeBGM body'
    Assert-True ((Get-JsonChild $bgmBadJson 'code' 'unknown changeBGM body') -eq 'BGM_UNKNOWN') 'unknown changeBGM code must be BGM_UNKNOWN'
    $syncKF = Send-Raw '/account/syncData' '{"platform":2}' $setPlain
    Assert-True ($syncKF.Status -eq 200) "kate syncData after unknown changeBGM status $($syncKF.Status)"
    $syncKFBody = Parse-JsonBytes $syncKF.Bytes 'kate syncData after unknown changeBGM'
    $kMusic2 = $syncKFBody.user.building.music.selected
    Assert-True ($kMusic2 -eq 'bgm_bg_default') "unknown changeBGM must leave selected = '$kMusic2' (expected bgm_bg_default)"

    Write-Step 'settings: setBuildingAssist type 0 <- inst 47 (clears the duplicate slot 2)'
    $swAssist = [System.Diagnostics.Stopwatch]::StartNew()
    $assist1 = Send-Raw '/building/setBuildingAssist' '{"type":0,"charInstId":47}' $setHeaders
    $swAssist.Stop()
    $assistMs = $swAssist.ElapsedMilliseconds
    Assert-True ($assist1.Status -eq 200) "setBuildingAssist status $($assist1.Status) (expected 200, body: $(Body-Snippet $assist1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($assist1.ContentEncoding)) "setBuildingAssist must stay identity (Content-Encoding '$($assist1.ContentEncoding)')"
    $assist1Body = Parse-JsonBytes $assist1.Bytes 'kate setBuildingAssist'
    Assert-True ($null -eq $assist1Body.PSObject.Properties['ts']) "setBuildingAssist must not carry ts: $($assist1Body | ConvertTo-Json -Compress -Depth 8)"
    $assistDelta = @(Get-PathChild $assist1Body 'playerDataDelta.modified.building.assist' 'setBuildingAssist delta')
    Compare-Json $assistDelta @(47, 302, -1, 294, 259) 'setBuildingAssist delta building.assist'

    $swAssistSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncKA = Send-Raw '/account/syncData' '{"platform":2}' $setPlain
    $swAssistSync.Stop()
    $assistSyncMs = $swAssistSync.ElapsedMilliseconds
    Assert-True ($syncKA.Status -eq 200) "kate syncData after setBuildingAssist status $($syncKA.Status)"
    $syncKABody = Parse-JsonBytes $syncKA.Bytes 'kate syncData after setBuildingAssist'
    $kAssist1 = @(Get-PathChild $syncKABody 'user.building.assist' 'kate syncData after setBuildingAssist')
    Compare-Json $kAssist1 @(47, 302, -1, 294, 259) 'kate syncData building.assist'

    $assist2 = Send-Raw '/building/setBuildingAssist' '{"type":0,"charInstId":47}' $setHeaders
    Assert-True ($assist2.Status -eq 200) "repeat setBuildingAssist status $($assist2.Status) (expected 200)"
    $assist2Body = Parse-JsonBytes $assist2.Bytes 'kate repeat setBuildingAssist'
    $assist2Mod = Get-PathChild $assist2Body 'playerDataDelta.modified' 'repeat setBuildingAssist body'
    Assert-True (@($assist2Mod.PSObject.Properties).Count -eq 0) "repeat setBuildingAssist modified must be empty, got $($assist2Body | ConvertTo-Json -Compress -Depth 8)"

    Write-Step 'settings: unknown assist inst -> 400 byte-exact CHAR_INST_NOT_FOUND; type 9 -> 200 empty'
    $assistBad = Send-Raw '/building/setBuildingAssist' '{"type":0,"charInstId":987654321}' $setHeaders
    Assert-True ($assistBad.Status -eq 400) "unknown setBuildingAssist status $($assistBad.Status) (expected 400, body: $(Body-Snippet $assistBad.Bytes))"
    Assert-BytesEqual $assistBad.Bytes ([System.Text.Encoding]::UTF8.GetBytes($charUnknownJson)) 'unknown assist 400 body'
    $assistBadJson = Parse-JsonBytes $assistBad.Bytes 'unknown setBuildingAssist body'
    Assert-True ((Get-JsonChild $assistBadJson 'code' 'unknown setBuildingAssist body') -eq 'CHAR_INST_NOT_FOUND') 'unknown assist code must be CHAR_INST_NOT_FOUND'

    $assistType9 = Send-Raw '/building/setBuildingAssist' '{"type":9,"charInstId":47}' $setHeaders
    Assert-True ($assistType9.Status -eq 200) "out-of-range setBuildingAssist type status $($assistType9.Status) (expected 200)"
    Assert-True ([string]::IsNullOrEmpty($assistType9.ContentEncoding)) "out-of-range setBuildingAssist must stay identity"
    $assistType9Body = Parse-JsonBytes $assistType9.Bytes 'out-of-range setBuildingAssist type'
    $assistType9Mod = Get-PathChild $assistType9Body 'playerDataDelta.modified' 'out-of-range setBuildingAssist type body'
    Assert-True (@($assistType9Mod.PSObject.Properties).Count -eq 0) "out-of-range type modified must be empty, got $($assistType9Body | ConvertTo-Json -Compress -Depth 8)"

    $syncKZ = Send-Raw '/account/syncData' '{"platform":2}' $setPlain
    Assert-True ($syncKZ.Status -eq 200) "kate syncData after rejected assist calls status $($syncKZ.Status)"
    $syncKZBody = Parse-JsonBytes $syncKZ.Bytes 'kate syncData after rejected assist calls'
    $kAssist2 = @(Get-PathChild $syncKZBody 'user.building.assist' 'kate syncData after rejected assist calls')
    Compare-Json $kAssist2 @(47, 302, -1, 294, 259) 'kate syncData assist after rejects'
    $kMusic3 = $syncKZBody.user.building.music.selected
    Assert-True ($kMusic3 -eq 'bgm_bg_default') "final music.selected = '$kMusic3' (expected bgm_bg_default)"

    Write-Step 'settings: malformed bodies -> 400 BAD_REQUEST'
    $badSettingsCases = @(
        @{ Path = 'changeBGM'; Body = '{}' },
        @{ Path = 'changeBGM'; Body = '{"musicId":5}' },
        @{ Path = 'changeBGM'; Body = 'not json' },
        @{ Path = 'setBuildingAssist'; Body = '{"type":0}' },
        @{ Path = 'setBuildingAssist'; Body = 'not json' }
    )
    foreach ($setCase in $badSettingsCases) {
        $badSet = Send-Raw ("/building/" + $setCase.Path) $setCase.Body $setHeaders
        Assert-True ($badSet.Status -eq 400) "malformed $($setCase.Path) '$($setCase.Body)' status $($badSet.Status) (expected 400)"
        $badSetJson = Parse-JsonBytes $badSet.Bytes ("malformed " + $setCase.Path + " body")
        Assert-Num (Get-JsonChild $badSetJson 'status' 'malformed settings body') 1 'malformed settings status field'
        $badSetCode = Get-JsonChild $badSetJson 'code' 'malformed settings body'
        Assert-True ($badSetCode -eq 'BAD_REQUEST') "malformed $($setCase.Path) code = '$badSetCode' (expected BAD_REQUEST)"
    }

    foreach ($setPath in @('changeBGM', 'setBuildingAssist')) {
        $setAnon = Send-Raw ("/building/" + $setPath) '{"musicId":"bgm_bg_default"}' @{ uid = 'kate'; seqnum = '1' }
        Assert-True ($setAnon.Status -eq 401) "unauthenticated $setPath status $($setAnon.Status) (expected 401)"
    }
    Write-Step "settings ok: bgm bgm_building_default->bgm_bg_default in $bgmMs ms (sync $bgmSyncMs ms); assist [309,302,47,294,259]->[47,302,-1,294,259] in $assistMs ms (sync $assistSyncMs ms); 400 BGM_UNKNOWN/CHAR_INST_NOT_FOUND byte-exact; 400 BAD_REQUEST 5/5, 401 anon"

    # ---- 17) workshopSynthesis: formula cost, clamp/no-op, 400/401 ----
    # Real save: inventory.3112 (carbon) = 1948, inventory.3131 (brick) = 0,
    # status.gold = 5729506, and the only WORKSHOP slot (slot_32) is empty ([-1]),
    # so the base AP cost applies but no mood is spent. Formula 1 = 2x3112 +
    # 800 gold -> 1x3131; results.count is the applied times (not the product
    # count) and the delta carries absolute post-values. Formula 12 is missing
    # 30084/30094/30104 and formula 68 needs the absent stage main_17-10 -> both
    # are 200 no-ops with results = null and an empty modified delta. leo is a
    # fresh uid (alice..kate are used by earlier sections).
    Write-Step 'workshopSynthesis: leo baseline carbon/brick/gold from the real save'
    $leo = Login 'leo'
    Assert-True ($leo.result -eq 0 -and $leo.uid -eq 'leo') "leo login: $($leo | ConvertTo-Json -Compress)"
    $synthHeaders = @{ uid = 'leo'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $synthPlain = @{ uid = 'leo'; secret = '1'; seqnum = '1' }

    $syncL0 = Send-Raw '/account/syncData' '{"platform":2}' $synthPlain
    Assert-True ($syncL0.Status -eq 200) "leo baseline syncData status $($syncL0.Status)"
    $syncL0Body = Parse-JsonBytes $syncL0.Bytes 'leo baseline syncData'
    Assert-Num (Get-PathChild $syncL0Body 'user.inventory.3112' 'leo baseline syncData') 1948 'leo baseline inventory.3112'
    Assert-Num (Get-PathChild $syncL0Body 'user.inventory.3131' 'leo baseline syncData') 0 'leo baseline inventory.3131'
    Assert-Num (Get-PathChild $syncL0Body 'user.status.gold' 'leo baseline syncData') 5729506 'leo baseline status.gold'

    Write-Step 'workshopSynthesis: formula 1 x3 -> 3131 count 3, carbon -6, gold -2400'
    $swSynth = [System.Diagnostics.Stopwatch]::StartNew()
    $synth1 = Send-Raw '/building/workshopSynthesis' '{"formulaId":"1","times":3}' $synthHeaders
    $swSynth.Stop()
    $synthMs = $swSynth.ElapsedMilliseconds
    Assert-True ($synth1.Status -eq 200) "workshopSynthesis status $($synth1.Status) (expected 200, body: $(Body-Snippet $synth1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($synth1.ContentEncoding)) "workshopSynthesis must stay identity (Content-Encoding '$($synth1.ContentEncoding)')"
    $synth1Body = Parse-JsonBytes $synth1.Bytes 'leo workshopSynthesis formula 1'
    Assert-True ($null -eq $synth1Body.PSObject.Properties['ts']) "workshopSynthesis must not carry ts: $($synth1Body | ConvertTo-Json -Compress -Depth 8)"
    $synthResults = Get-JsonChild $synth1Body 'results' 'workshopSynthesis response'
    Assert-Num (Get-JsonChild $synthResults 'type' 'workshopSynthesis results') 3 'workshopSynthesis results.type'
    $synthItemId = Get-JsonChild $synthResults 'id' 'workshopSynthesis results'
    Assert-True ($synthItemId -eq '3131') "workshopSynthesis results.id = '$synthItemId' (expected 3131)"
    Assert-Num (Get-JsonChild $synthResults 'count' 'workshopSynthesis results') 3 'workshopSynthesis results.count (applied times)'
    Assert-Num (Get-PathChild $synth1Body 'playerDataDelta.modified.inventory.3112' 'workshopSynthesis delta') 1942 'workshopSynthesis delta inventory.3112'
    Assert-Num (Get-PathChild $synth1Body 'playerDataDelta.modified.inventory.3131' 'workshopSynthesis delta') 3 'workshopSynthesis delta inventory.3131'
    Assert-Num (Get-PathChild $synth1Body 'playerDataDelta.modified.status.gold' 'workshopSynthesis delta') 5727106 'workshopSynthesis delta status.gold'

    $swSynthSync = [System.Diagnostics.Stopwatch]::StartNew()
    $syncL1 = Send-Raw '/account/syncData' '{"platform":2}' $synthPlain
    $swSynthSync.Stop()
    $synthSyncMs = $swSynthSync.ElapsedMilliseconds
    Assert-True ($syncL1.Status -eq 200) "leo syncData after workshopSynthesis status $($syncL1.Status)"
    $syncL1Body = Parse-JsonBytes $syncL1.Bytes 'leo syncData after workshopSynthesis'
    Assert-Num (Get-PathChild $syncL1Body 'user.inventory.3112' 'leo syncData after workshopSynthesis') 1942 'leo syncData inventory.3112'
    Assert-Num (Get-PathChild $syncL1Body 'user.inventory.3131' 'leo syncData after workshopSynthesis') 3 'leo syncData inventory.3131'
    Assert-Num (Get-PathChild $syncL1Body 'user.status.gold' 'leo syncData after workshopSynthesis') 5727106 'leo syncData status.gold'

    Write-Step 'workshopSynthesis: formula 1 x1 -> 1940 / 4 / 5726306'
    $swSynth2 = [System.Diagnostics.Stopwatch]::StartNew()
    $synth2 = Send-Raw '/building/workshopSynthesis' '{"formulaId":"1","times":1}' $synthHeaders
    $swSynth2.Stop()
    $synth2Ms = $swSynth2.ElapsedMilliseconds
    Assert-True ($synth2.Status -eq 200) "workshopSynthesis x1 status $($synth2.Status) (expected 200)"
    Assert-True ([string]::IsNullOrEmpty($synth2.ContentEncoding)) "workshopSynthesis x1 must stay identity"
    $synth2Body = Parse-JsonBytes $synth2.Bytes 'leo workshopSynthesis formula 1 x1'
    $synth2Results = Get-JsonChild $synth2Body 'results' 'workshopSynthesis x1 response'
    Assert-Num (Get-JsonChild $synth2Results 'count' 'workshopSynthesis x1 results') 1 'workshopSynthesis x1 results.count'
    Assert-Num (Get-PathChild $synth2Body 'playerDataDelta.modified.inventory.3112' 'workshopSynthesis x1 delta') 1940 'workshopSynthesis x1 delta inventory.3112'
    Assert-Num (Get-PathChild $synth2Body 'playerDataDelta.modified.inventory.3131' 'workshopSynthesis x1 delta') 4 'workshopSynthesis x1 delta inventory.3131'
    Assert-Num (Get-PathChild $synth2Body 'playerDataDelta.modified.status.gold' 'workshopSynthesis x1 delta') 5726306 'workshopSynthesis x1 delta status.gold'

    Write-Step 'workshopSynthesis: formula 12 (missing materials) + 68 (locked stage) -> no-op'
    foreach ($noopFormula in @('12', '68')) {
        $synthNoop = Send-Raw '/building/workshopSynthesis' ('{"formulaId":"' + $noopFormula + '","times":1}') $synthHeaders
        Assert-True ($synthNoop.Status -eq 200) "workshopSynthesis formula $noopFormula status $($synthNoop.Status) (expected 200, body: $(Body-Snippet $synthNoop.Bytes))"
        Assert-True ([string]::IsNullOrEmpty($synthNoop.ContentEncoding)) "workshopSynthesis formula $noopFormula must stay identity"
        $synthNoopBody = Parse-JsonBytes $synthNoop.Bytes ("leo workshopSynthesis formula " + $noopFormula)
        Assert-True ($null -eq $synthNoopBody.PSObject.Properties['ts']) "workshopSynthesis formula $noopFormula must not carry ts"
        $synthNoopResults = Get-JsonChild $synthNoopBody 'results' ("workshopSynthesis formula " + $noopFormula)
        Assert-True ($null -eq $synthNoopResults) "workshopSynthesis formula $noopFormula results must be null, got $($synthNoopBody | ConvertTo-Json -Compress -Depth 8)"
        $synthNoopMod = Get-PathChild $synthNoopBody 'playerDataDelta.modified' ("workshopSynthesis formula " + $noopFormula)
        Assert-True (@($synthNoopMod.PSObject.Properties).Count -eq 0) "workshopSynthesis formula $noopFormula modified must be empty, got $($synthNoopBody | ConvertTo-Json -Compress -Depth 8)"
    }

    $syncL2 = Send-Raw '/account/syncData' '{"platform":2}' $synthPlain
    Assert-True ($syncL2.Status -eq 200) "leo syncData after synthesis no-ops status $($syncL2.Status)"
    $syncL2Body = Parse-JsonBytes $syncL2.Bytes 'leo syncData after synthesis no-ops'
    Assert-Num (Get-PathChild $syncL2Body 'user.inventory.3112' 'leo syncData after synthesis no-ops') 1940 'leo syncData inventory.3112 after no-ops'
    Assert-Num (Get-PathChild $syncL2Body 'user.inventory.3131' 'leo syncData after synthesis no-ops') 4 'leo syncData inventory.3131 after no-ops'
    Assert-Num (Get-PathChild $syncL2Body 'user.status.gold' 'leo syncData after synthesis no-ops') 5726306 'leo syncData status.gold after no-ops'

    Write-Step 'workshopSynthesis: malformed bodies -> 400 BAD_REQUEST'
    $badSynthCases = @('{}', '{"formulaId":"1"}', '{"times":1}', '{"formulaId":1,"times":1}', '{"formulaId":"1","times":"x"}', 'not json')
    foreach ($badSynthBody in $badSynthCases) {
        $badSynth = Send-Raw '/building/workshopSynthesis' $badSynthBody $synthHeaders
        Assert-True ($badSynth.Status -eq 400) "malformed workshopSynthesis '$badSynthBody' status $($badSynth.Status) (expected 400)"
        $badSynthJson = Parse-JsonBytes $badSynth.Bytes 'malformed workshopSynthesis body'
        Assert-Num (Get-JsonChild $badSynthJson 'status' 'malformed workshopSynthesis body') 1 'malformed workshopSynthesis status field'
        $badSynthCode = Get-JsonChild $badSynthJson 'code' 'malformed workshopSynthesis body'
        Assert-True ($badSynthCode -eq 'BAD_REQUEST') "malformed workshopSynthesis '$badSynthBody' code = '$badSynthCode' (expected BAD_REQUEST)"
    }

    $synthAnon = Send-Raw '/building/workshopSynthesis' '{"formulaId":"1","times":1}' @{ uid = 'leo'; seqnum = '1' }
    Assert-True ($synthAnon.Status -eq 401) "unauthenticated workshopSynthesis status $($synthAnon.Status) (expected 401)"
    Write-Step "workshopSynthesis ok: formula1 x3 in $synthMs ms (sync $synthSyncMs ms) 1948->1942/0->3/gold 5729506->5727106; x1 in $synth2Ms ms 1940/4/5726306; formula 12/68 no-op results null empty delta; 400 BAD_REQUEST 6/6, 401 anon"

    # ---- 18) buyLabor: AP -> drones (capped), insufficient AP no-op, 400/401 ----
    # Real save: status.ap = 853, status.androidDiamond = 4, CONTROL is level 5
    # (>= ApToLaborUnlockLevel 4) so the AP path applies; labor is already full
    # (225/225), so the 10-AP purchase spends AP but gains 0 drones -> the delta
    # carries status.ap only. mia is a fresh uid (alice..leo are used above).
    Write-Step 'buyLabor: mia baseline ap/diamond/labor from the real save'
    $mia = Login 'mia'
    Assert-True ($mia.result -eq 0 -and $mia.uid -eq 'mia') "mia login: $($mia | ConvertTo-Json -Compress)"
    $buyHeaders = @{ uid = 'mia'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $buyPlain = @{ uid = 'mia'; secret = '1'; seqnum = '1' }

    $syncM0 = Send-Raw '/account/syncData' '{"platform":2}' $buyPlain
    Assert-True ($syncM0.Status -eq 200) "mia baseline syncData status $($syncM0.Status)"
    $syncM0Body = Parse-JsonBytes $syncM0.Bytes 'mia baseline syncData'
    Assert-Num (Get-PathChild $syncM0Body 'user.status.ap' 'mia baseline syncData') 853 'mia baseline status.ap'
    Assert-Num (Get-PathChild $syncM0Body 'user.status.androidDiamond' 'mia baseline syncData') 4 'mia baseline status.androidDiamond'
    Assert-Num (Get-PathChild $syncM0Body 'user.building.status.labor.value' 'mia baseline syncData') 225 'mia baseline labor.value'
    Assert-Num (Get-PathChild $syncM0Body 'user.building.status.labor.maxValue' 'mia baseline syncData') 225 'mia baseline labor.maxValue'

    Write-Step 'buyLabor: costAp 10 spends 10 AP (labor already capped at 225)'
    $swBuy = [System.Diagnostics.Stopwatch]::StartNew()
    $buy1 = Send-Raw '/building/buyLabor' '{"costAp":10}' $buyHeaders
    $swBuy.Stop()
    $buyMs = $swBuy.ElapsedMilliseconds
    Assert-True ($buy1.Status -eq 200) "buyLabor status $($buy1.Status) (expected 200, body: $(Body-Snippet $buy1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($buy1.ContentEncoding)) "buyLabor must stay identity (Content-Encoding '$($buy1.ContentEncoding)')"
    $buy1Body = Parse-JsonBytes $buy1.Bytes 'mia buyLabor'
    Assert-True ($null -eq $buy1Body.PSObject.Properties['ts']) "buyLabor must not carry ts: $($buy1Body | ConvertTo-Json -Compress -Depth 8)"
    Assert-Num (Get-PathChild $buy1Body 'playerDataDelta.modified.status.ap' 'buyLabor delta') 843 'buyLabor delta status.ap'
    $buyMod = Get-PathChild $buy1Body 'playerDataDelta.modified' 'buyLabor delta'
    Assert-True ($null -eq $buyMod.PSObject.Properties['building']) 'buyLabor must not rewrite a capped labor value'

    $syncM1 = Send-Raw '/account/syncData' '{"platform":2}' $buyPlain
    Assert-True ($syncM1.Status -eq 200) "mia syncData after buyLabor status $($syncM1.Status)"
    $syncM1Body = Parse-JsonBytes $syncM1.Bytes 'mia syncData after buyLabor'
    Assert-Num (Get-PathChild $syncM1Body 'user.status.ap' 'mia syncData after buyLabor') 843 'mia syncData status.ap'
    Assert-Num (Get-PathChild $syncM1Body 'user.building.status.labor.value' 'mia syncData after buyLabor') 225 'mia syncData labor.value'

    Write-Step 'buyLabor: insufficient AP + empty body -> 200 empty delta (no-op)'
    foreach ($noopBuyBody in @('{"costAp":10000}', '{}')) {
        $buyNoop = Send-Raw '/building/buyLabor' $noopBuyBody $buyHeaders
        Assert-True ($buyNoop.Status -eq 200) "buyLabor '$noopBuyBody' status $($buyNoop.Status) (expected 200)"
        $buyNoopBody = Parse-JsonBytes $buyNoop.Bytes ("mia buyLabor " + $noopBuyBody)
        $buyNoopMod = Get-PathChild $buyNoopBody 'playerDataDelta.modified' ("buyLabor " + $noopBuyBody)
        Assert-True (@($buyNoopMod.PSObject.Properties).Count -eq 0) "buyLabor '$noopBuyBody' modified must be empty, got $($buyNoopBody | ConvertTo-Json -Compress -Depth 8)"
    }

    Write-Step 'buyLabor: malformed bodies -> 400 BAD_REQUEST'
    $badBuyCases = @('{"costAp":"x"}', '{"buyCount":1.5}', '[]', 'not json')
    foreach ($badBuyBody in $badBuyCases) {
        $badBuy = Send-Raw '/building/buyLabor' $badBuyBody $buyHeaders
        Assert-True ($badBuy.Status -eq 400) "malformed buyLabor '$badBuyBody' status $($badBuy.Status) (expected 400)"
        $badBuyJson = Parse-JsonBytes $badBuy.Bytes 'malformed buyLabor body'
        Assert-Num (Get-JsonChild $badBuyJson 'status' 'malformed buyLabor body') 1 'malformed buyLabor status field'
        $badBuyCode = Get-JsonChild $badBuyJson 'code' 'malformed buyLabor body'
        Assert-True ($badBuyCode -eq 'BAD_REQUEST') "malformed buyLabor '$badBuyBody' code = '$badBuyCode' (expected BAD_REQUEST)"
    }

    $buyAnon = Send-Raw '/building/buyLabor' '{"costAp":10}' @{ uid = 'mia'; seqnum = '1' }
    Assert-True ($buyAnon.Status -eq 401) "unauthenticated buyLabor status $($buyAnon.Status) (expected 401)"
    Write-Step "buyLabor ok: costAp10 in $buyMs ms (200 identity no-ts) ap 853->843, labor stays 225/225; insufficient/{} empty delta; 400 BAD_REQUEST 4/4, 401 anon"
    # ---- 19) housing: setPrivateDormOwner + cleanRoomSlot ----
    # Real save: PRIVATE slot_47 owners [1] (amiya) and slot_41 owners [81] (folivo);
    # slot_28 is a level-5 dorm with [27,79,263,46,53] resting (changeScale 405 each).
    # neo is a fresh uid (alice..mia are used above).
    Write-Step 'housing: neo baseline private dorm / dorm slot from the real save'
    $neo = Login 'neo'
    Assert-True ($neo.result -eq 0 -and $neo.uid -eq 'neo') "neo login: $($neo | ConvertTo-Json -Compress)"
    $houseHeaders = @{ uid = 'neo'; secret = '1'; seqnum = '1'; 'Accept-Encoding' = 'gzip' }
    $housePlain = @{ uid = 'neo'; secret = '1'; seqnum = '1' }

    $syncN0 = Send-Raw '/account/syncData' '{"platform":2}' $housePlain
    Assert-True ($syncN0.Status -eq 200) "neo baseline syncData status $($syncN0.Status)"
    $syncN0Body = Parse-JsonBytes $syncN0.Bytes 'neo baseline syncData'
    Assert-True (((@(Get-PathChild $syncN0Body 'user.building.rooms.PRIVATE.slot_47.owners' 'neo baseline') -join ',') -eq '1')) 'neo baseline slot_47 owners'
    Assert-True (((@(Get-PathChild $syncN0Body 'user.building.rooms.PRIVATE.slot_41.owners' 'neo baseline') -join ',') -eq '81')) 'neo baseline slot_41 owners'
    Assert-True (((@(Get-PathChild $syncN0Body 'user.building.chars.1.privateRooms' 'neo baseline') -join ',') -eq 'slot_47')) 'neo baseline char 1 privateRooms'
    Assert-True (((@(Get-PathChild $syncN0Body 'user.building.roomSlots.slot_28.charInstIds' 'neo baseline') -join ',') -eq '27,79,263,46,53')) 'neo baseline slot_28 charInstIds'

    Write-Step 'setPrivateDormOwner: slot_47 owner 1 -> 81 (three-way sync)'
    $swDorm = [System.Diagnostics.Stopwatch]::StartNew()
    $dorm1 = Send-Raw '/building/setPrivateDormOwner' '{"slotId":"slot_47","charInsId":81}' $houseHeaders
    $swDorm.Stop()
    $dormMs = $swDorm.ElapsedMilliseconds
    Assert-True ($dorm1.Status -eq 200) "setPrivateDormOwner status $($dorm1.Status) (expected 200, body: $(Body-Snippet $dorm1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($dorm1.ContentEncoding)) "setPrivateDormOwner must stay identity (Content-Encoding '$($dorm1.ContentEncoding)')"
    $dorm1Body = Parse-JsonBytes $dorm1.Bytes 'neo setPrivateDormOwner'
    Assert-True ($null -eq $dorm1Body.PSObject.Properties['ts']) "setPrivateDormOwner must not carry ts: $($dorm1Body | ConvertTo-Json -Compress -Depth 8)"
    Assert-True (((@(Get-PathChild $dorm1Body 'playerDataDelta.modified.building.rooms.PRIVATE.slot_47.owners' 'dorm delta') -join ',') -eq '81')) 'dorm delta slot_47 owners'
    Assert-True ((@(Get-PathChild $dorm1Body 'playerDataDelta.modified.building.rooms.PRIVATE.slot_41.owners' 'dorm delta')).Count -eq 0) 'dorm delta slot_41 owners emptied'
    Assert-True ((@(Get-PathChild $dorm1Body 'playerDataDelta.modified.building.chars.1.privateRooms' 'dorm delta')).Count -eq 0) 'dorm delta old owner privateRooms emptied'
    Assert-True (((@(Get-PathChild $dorm1Body 'playerDataDelta.modified.building.chars.81.privateRooms' 'dorm delta') -join ',') -eq 'slot_47')) 'dorm delta new owner privateRooms'

    $syncN1 = Send-Raw '/account/syncData' '{"platform":2}' $housePlain
    Assert-True ($syncN1.Status -eq 200) "neo syncData after setPrivateDormOwner status $($syncN1.Status)"
    $syncN1Body = Parse-JsonBytes $syncN1.Bytes 'neo syncData after setPrivateDormOwner'
    Assert-True (((@(Get-PathChild $syncN1Body 'user.building.rooms.PRIVATE.slot_47.owners' 'neo syncData') -join ',') -eq '81')) 'persisted slot_47 owners'
    Assert-True (((@(Get-PathChild $syncN1Body 'user.building.chars.81.privateRooms' 'neo syncData') -join ',') -eq 'slot_47')) 'persisted char 81 privateRooms'

    Write-Step 'setPrivateDormOwner: same owner twice + unknown room + missing id -> empty delta'
    $dormRepeat = Send-Raw '/building/setPrivateDormOwner' '{"slotId":"slot_47","charInsId":81}' $houseHeaders
    Assert-True ($dormRepeat.Status -eq 200) "repeat setPrivateDormOwner status $($dormRepeat.Status) (expected 200)"
    $dormRepeatBody = Parse-JsonBytes $dormRepeat.Bytes 'repeat setPrivateDormOwner'
    $dormRepeatMod = Get-PathChild $dormRepeatBody 'playerDataDelta.modified' 'repeat setPrivateDormOwner'
    Assert-True (@($dormRepeatMod.PSObject.Properties).Count -eq 0) "repeat setPrivateDormOwner modified must be empty, got $($dormRepeatBody | ConvertTo-Json -Compress -Depth 8)"
    foreach ($dormNoopBody in @('{"slotId":"slot_999","charInsId":81}', '{"slotId":"slot_47"}')) {
        $dormNoop = Send-Raw '/building/setPrivateDormOwner' $dormNoopBody $houseHeaders
        Assert-True ($dormNoop.Status -eq 200) "setPrivateDormOwner '$dormNoopBody' status $($dormNoop.Status) (expected 200)"
        Assert-True ([string]::IsNullOrEmpty($dormNoop.ContentEncoding)) "setPrivateDormOwner '$dormNoopBody' must stay identity"
        $dormNoopBodyJson = Parse-JsonBytes $dormNoop.Bytes ("setPrivateDormOwner " + $dormNoopBody)
        $dormNoopMod = Get-PathChild $dormNoopBodyJson 'playerDataDelta.modified' ("setPrivateDormOwner " + $dormNoopBody)
        Assert-True (@($dormNoopMod.PSObject.Properties).Count -eq 0) "setPrivateDormOwner '$dormNoopBody' modified must be empty, got $($dormNoopBodyJson | ConvertTo-Json -Compress -Depth 8)"
    }

    Write-Step 'setPrivateDormOwner: compat charInstId spelling moves 81 from slot_47 to slot_44'
    $dormCompat = Send-Raw '/building/setPrivateDormOwner' '{"slotId":"slot_44","charInstId":81}' $houseHeaders
    Assert-True ($dormCompat.Status -eq 200) "compat setPrivateDormOwner status $($dormCompat.Status) (expected 200)"
    $dormCompatBody = Parse-JsonBytes $dormCompat.Bytes 'compat setPrivateDormOwner'
    Assert-True (((@(Get-PathChild $dormCompatBody 'playerDataDelta.modified.building.rooms.PRIVATE.slot_44.owners' 'compat dorm delta') -join ',') -eq '81')) 'compat dorm delta slot_44 owners'
    Assert-True ((@(Get-PathChild $dormCompatBody 'playerDataDelta.modified.building.rooms.PRIVATE.slot_47.owners' 'compat dorm delta')).Count -eq 0) 'compat dorm delta slot_47 owners emptied'
    Assert-True (((@(Get-PathChild $dormCompatBody 'playerDataDelta.modified.building.chars.81.privateRooms' 'compat dorm delta') -join ',') -eq 'slot_44')) 'compat dorm delta char 81 privateRooms'

    Write-Step 'cleanRoomSlot: slot_28 5 occupants -> all -1 (changeScale recomputed)'
    $swClean = [System.Diagnostics.Stopwatch]::StartNew()
    $clean1 = Send-Raw '/building/cleanRoomSlot' '{"roomSlotId":"slot_28"}' $houseHeaders
    $swClean.Stop()
    $cleanMs = $swClean.ElapsedMilliseconds
    Assert-True ($clean1.Status -eq 200) "cleanRoomSlot status $($clean1.Status) (expected 200, body: $(Body-Snippet $clean1.Bytes))"
    Assert-True ([string]::IsNullOrEmpty($clean1.ContentEncoding)) "cleanRoomSlot must stay identity (Content-Encoding '$($clean1.ContentEncoding)')"
    $clean1Body = Parse-JsonBytes $clean1.Bytes 'neo cleanRoomSlot'
    Assert-True ($null -eq $clean1Body.PSObject.Properties['ts']) "cleanRoomSlot must not carry ts: $($clean1Body | ConvertTo-Json -Compress -Depth 8)"
    Assert-True (((@(Get-PathChild $clean1Body 'playerDataDelta.modified.building.roomSlots.slot_28.charInstIds' 'clean delta') -join ',') -eq '-1,-1,-1,-1,-1')) 'clean delta slot_28 charInstIds'
    Assert-Num (Get-PathChild $clean1Body 'playerDataDelta.modified.building.chars.27.changeScale' 'clean delta') 0 'clean delta char 27 changeScale'
    $syncN2 = Send-Raw '/account/syncData' '{"platform":2}' $housePlain
    Assert-True ($syncN2.Status -eq 200) "neo syncData after cleanRoomSlot status $($syncN2.Status)"
    $syncN2Body = Parse-JsonBytes $syncN2.Bytes 'neo syncData after cleanRoomSlot'
    Assert-True (((@(Get-PathChild $syncN2Body 'user.building.roomSlots.slot_28.charInstIds' 'neo syncData after clean') -join ',') -eq '-1,-1,-1,-1,-1')) 'persisted slot_28 charInstIds'

    Write-Step 'cleanRoomSlot: repeat + unknown slot -> empty delta'
    foreach ($cleanNoopBody in @('{"roomSlotId":"slot_28"}', '{"roomSlotId":"slot_999"}')) {
        $cleanNoop = Send-Raw '/building/cleanRoomSlot' $cleanNoopBody $houseHeaders
        Assert-True ($cleanNoop.Status -eq 200) "cleanRoomSlot '$cleanNoopBody' status $($cleanNoop.Status) (expected 200)"
        $cleanNoopJson = Parse-JsonBytes $cleanNoop.Bytes ("cleanRoomSlot " + $cleanNoopBody)
        $cleanNoopMod = Get-PathChild $cleanNoopJson 'playerDataDelta.modified' ("cleanRoomSlot " + $cleanNoopBody)
        Assert-True (@($cleanNoopMod.PSObject.Properties).Count -eq 0) "cleanRoomSlot '$cleanNoopBody' modified must be empty, got $($cleanNoopJson | ConvertTo-Json -Compress -Depth 8)"
    }

    Write-Step 'housing: malformed bodies -> 400 BAD_REQUEST'
    $badDormCases = @('{}', '{"slotId":1}', '{"slotId":"slot_47","charInsId":1.5}', '[]', 'not json')
    foreach ($badDormBody in $badDormCases) {
        $badDorm = Send-Raw '/building/setPrivateDormOwner' $badDormBody $houseHeaders
        Assert-True ($badDorm.Status -eq 400) "malformed setPrivateDormOwner '$badDormBody' status $($badDorm.Status) (expected 400)"
        $badDormJson = Parse-JsonBytes $badDorm.Bytes 'malformed setPrivateDormOwner body'
        Assert-Num (Get-JsonChild $badDormJson 'status' 'malformed setPrivateDormOwner body') 1 'malformed setPrivateDormOwner status field'
        $badDormCode = Get-JsonChild $badDormJson 'code' 'malformed setPrivateDormOwner body'
        Assert-True ($badDormCode -eq 'BAD_REQUEST') "malformed setPrivateDormOwner '$badDormBody' code = '$badDormCode' (expected BAD_REQUEST)"
    }
    $badCleanCases = @('{}', '{"roomSlotId":123}', '[]', 'not json')
    foreach ($badCleanBody in $badCleanCases) {
        $badClean = Send-Raw '/building/cleanRoomSlot' $badCleanBody $houseHeaders
        Assert-True ($badClean.Status -eq 400) "malformed cleanRoomSlot '$badCleanBody' status $($badClean.Status) (expected 400)"
        $badCleanJson = Parse-JsonBytes $badClean.Bytes 'malformed cleanRoomSlot body'
        Assert-Num (Get-JsonChild $badCleanJson 'status' 'malformed cleanRoomSlot body') 1 'malformed cleanRoomSlot status field'
        $badCleanCode = Get-JsonChild $badCleanJson 'code' 'malformed cleanRoomSlot body'
        Assert-True ($badCleanCode -eq 'BAD_REQUEST') "malformed cleanRoomSlot '$badCleanBody' code = '$badCleanCode' (expected BAD_REQUEST)"
    }

    $dormAnon = Send-Raw '/building/setPrivateDormOwner' '{"slotId":"slot_47","charInsId":81}' @{ uid = 'neo'; seqnum = '1' }
    Assert-True ($dormAnon.Status -eq 401) "unauthenticated setPrivateDormOwner status $($dormAnon.Status) (expected 401)"
    $cleanAnon = Send-Raw '/building/cleanRoomSlot' '{"roomSlotId":"slot_28"}' @{ uid = 'neo'; seqnum = '1' }
    Assert-True ($cleanAnon.Status -eq 401) "unauthenticated cleanRoomSlot status $($cleanAnon.Status) (expected 401)"
    Write-Step "housing ok: setPrivateDormOwner slot_47 1->81 in $dormMs ms (200 identity no-ts) owner/privateRooms synced; repeat/unknown/missing empty delta; compat charInstId -> slot_44; cleanRoomSlot slot_28 -> [-1 x5] in $cleanMs ms (chars.27 changeScale 0); 400 BAD_REQUEST 5/5+4/4, 401 anon"

    $summary = "gzip identity $identityLen B -> wire $($gz1.Bytes.Length) B in $($gzipMs) ms; " +
        "identity response $identityLen2 B in $($identityMs) ms; cache byte-identical; " +
        "chars=$charCount; completeWorkTime=$cwCount; event.building=$eventBuilding; " +
        "passive: labor=$laborValue/$laborMax workAp=$workAp dormAp=8640000 favorBaseline=$ts (no troop delta); " +
        "alice 728->725 bob 728; 401/result3 ok; " +
        "settle alice: stop state 0 formula empty inv3003 +$settleHarvest; " +
        "settle carol: refill state 1 remain=$settleHarvest output 0 process 0 inv3003 +$settleHarvest; " +
        "settle contract: identity/no-ts, empty=0, invalid=400, mixed supplement=2; " +
        "settle 401 bad-secret/anon ok; " +
        "assign: slot_3 [11,-1,-1,-1,-1] slot_15 [141,-1,22] idempotent+capacity+slot_99 empty delta, training 170/307 state 3, 400 BAD_REQUEST, 401 anon; " +
        "batch: explicit slot_3 [11,-1,-1,-1,-1] slot_15 [141,-1,22]; auto slot_15 [284,140,289] slot_23 [79] slot_36 [213,160] slot_34 [170,190,128,278,307] slot_3/slot_13 kept; second auto roomSlots identical; 400 BAD_REQUEST, 401 anon; " +
        "changeSolution: slot_25 formula 4->1 in $($chgMs) ms (sync $($chgSyncMs) ms, noop $($chgNoopMs) ms), settled 99x3003 (inv 2140->2239), remain 40 output 0 completeWorkTime -1; unknown room/formula empty delta; 400 BAD_REQUEST, 401 anon; " +
        "buildRoom: slot_25 MANUFACTURE cost-rejected (no carbon) in $($buildMs) ms -> empty delta/no ts, sync $($bldSyncMs) ms, roomSlots state 2 roomId MANUFACTURE inv3131 0; 400 BAD_REQUEST, 401 anon; " +
        "roomLifecycle: upgrade max/unknown empty delta (up=$($upMs) ms); complete 202 event=$lifeBoundary (comp=$($compMs) ms); CONTROL rejected, DORM downgraded, POWER rejected; syncData persists; 400 BAD_REQUEST 7/7, 401 anon; " +
        "batchRestChar: slot_15 [141,11,22] -> [141,-1,22] in $($restMs) ms (200 not 202, sync $($restSyncMs) ms), empty body byte-exact no-op; 400 BAD_REQUEST 5/5, 401 anon; " +
        "usePreset: slot_34 -> [170,190,128,278,307] in $($presetMs) ms (202, sync $($presetSyncMs) ms); slot_36/{} no-op (noop $presetNoopMs ms, empty $presetEmptyMs ms) rosters unchanged; 400 BAD_REQUEST 4/4, 401 anon; " +
        "presetCrud: add/edit/delete 2->1 groups 200 identity no-ts in $($crudAddMs)/$($crudEditMs)/$($crudDelMs) ms (sync $($crudSyncMs+$crudSync2Ms+$crudSync3Ms) ms); {} / no-queue / same-value empty delta; 400 BAD_REQUEST 5/5, 401 anon; " +
        "settings: bgm bgm_building_default->bgm_bg_default in $($bgmMs) ms (200 identity no-ts, sync $($bgmSyncMs) ms), repeat empty, unknown 400 BGM_UNKNOWN byte-exact; assist [309,302,47,294,259]->[47,302,-1,294,259] in $($assistMs) ms (200, sync $($assistSyncMs) ms), repeat/type9 empty, unknown 400 CHAR_INST_NOT_FOUND byte-exact; 400 BAD_REQUEST 5/5, 401 anon; " +
        "workshop: formula1 x3 in $($synthMs) ms (200 identity no-ts, results 3131 count 3, sync $($synthSyncMs) ms) inv3112 1948->1942 inv3131 0->3 gold 5729506->5727106; x1 in $($synth2Ms) ms -> 1940/4/5726306; formula 12/68 no-op results null empty delta; 400 BAD_REQUEST 6/6, 401 anon; " +
        "buyLabor: costAp10 in $($buyMs) ms (200 identity no-ts) ap 853->843 labor stays 225/225; insufficient/{ } empty delta; 400 BAD_REQUEST 4/4, 401 anon; " +
        "housing: setPrivateDormOwner slot_47 1->81 in $($dormMs) ms (200 identity no-ts) owner/privateRooms 3-way sync, repeat/unknown/missing empty delta, compat charInstId -> slot_44; cleanRoomSlot slot_28 [-1 x5] in $($cleanMs) ms (chars.27 changeScale 0); 400 BAD_REQUEST 5/5+4/4, 401 anon; " +
        "startup=$($startupMs) ms"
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
