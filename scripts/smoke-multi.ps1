# M1 smoke: dev auth + multi-player shards (isolation / LRU / DTL2 logs).
param(
    [int]$Port = 19120,
    [int]$FrozenTime = 1700000000,
    [string]$SeedSave = 'D:/develop/DoctorateTs/data/user/databases/1.json',
    [string]$Package = 'data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793',
    [int]$MaxPlayersPerShard = 8
)
$ErrorActionPreference = 'Stop'
$proj = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $proj 'target\debug\dtnext.exe'
if (-not (Test-Path $bin)) { $bin = Join-Path $proj 'target\release\dtnext.exe' }
if (-not (Test-Path $bin)) { throw 'missing dtnext.exe; run scripts/build.ps1 first' }

$logDir = Join-Path $proj 'tmp\logs-smoke-multi'
Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
$cfgPath = Join-Path $proj 'tmp\smoke-multi.toml'
$pkgPath = Join-Path $proj $Package
$cfg = @"
listen = "127.0.0.1:$Port"
shards = 4
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
# snapshot_interval_ms = 0 disables periodic snapshots so alice/bob WAL frames stay inspectable
log_dir = "$($logDir.Replace('\', '/'))"
frozen_time = $FrozenTime
max_players_per_shard = $MaxPlayersPerShard
snapshot_interval_ms = 0
seed_save = "$SeedSave"
package = "$($pkgPath.Replace('\', '/'))"
"@
Set-Content -Path $cfgPath -Value $cfg -Encoding UTF8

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
    } catch {
        $ex = $_.Exception
        if ($ex -is [System.Net.WebException]) {
            $code = 0
            $detail = $_.ErrorDetails.Message
            if ($ex.Response) {
                $code = [int]$ex.Response.StatusCode
                if (-not $detail) {
                    $reader = New-Object System.IO.StreamReader($ex.Response.GetResponseStream())
                    $detail = $reader.ReadToEnd()
                }
            } else {
                $detail = "transport: " + $ex.Status + ": " + $ex.Message
            }
            return New-Object PSObject -Property @{ Status = $code; Body = $detail }
        }
        throw
    }
}

# Server holds write handles on shard logs/stdout; read them with explicit FileShare.ReadWrite.
function Read-SharedText([string]$Path) {
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try { $sr = New-Object System.IO.StreamReader($fs); return $sr.ReadToEnd() } finally { $fs.Dispose() }
}

function Read-SharedBytes([string]$Path) {
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try { $ms = New-Object System.IO.MemoryStream; $fs.CopyTo($ms); return $ms.ToArray() } finally { $fs.Dispose() }
}

function Login([string]$Token) {
    $r = Send-Json '/account/login' ('{"token":' + (ConvertTo-Json $Token -Compress) + '}') $null
    if ($r.Status -ne 200) { throw "login $Token status $($r.Status)" }
    return $r.Body | ConvertFrom-Json
}

function SyncData([string]$Uid, [string]$Secret, [string]$Tag) {
    $h = @{ uid = $Uid; secret = $Secret; seqnum = '1' }
    $r = Send-Json '/account/syncData' '{"platform":2}' $h
    if ($r.Status -ne 200) { throw "$Tag syncData status $($r.Status): $($r.Body)" }
    return $r.Body | ConvertFrom-Json
}

$outLog = Join-Path $proj 'tmp\smoke-multi-server.out'
$errLog = Join-Path $proj 'tmp\smoke-multi-server.err'
Remove-Item -Force $outLog, $errLog -ErrorAction SilentlyContinue
$p = Start-Process -FilePath $bin -ArgumentList @('--config', $cfgPath) -WorkingDirectory $proj -PassThru -WindowStyle Hidden -RedirectStandardOutput $outLog -RedirectStandardError $errLog
try {
    $deadline = (Get-Date).AddSeconds(15)
    $r = $null
    do {
        if ($p.HasExited) { throw "server exited early: code $($p.ExitCode)" }
        Start-Sleep -Milliseconds 100
        try { $r = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/general/v1/server_time" -UseBasicParsing -TimeoutSec 1 } catch { $r = $null }
    } while (-not $r -and (Get-Date) -lt $deadline)
    if (-not $r) { throw 'server did not become ready' }

    $alice = Login 'alice'
    $bob = Login 'bob'
    if ($alice.result -ne 0 -or $alice.uid -ne 'alice') { throw "alice login: $($alice | ConvertTo-Json -Compress)" }
    if ($bob.result -ne 0 -or $bob.uid -ne 'bob') { throw "bob login: $($bob | ConvertTo-Json -Compress)" }
    if ($alice.secret -ne '1') { throw "dev secret: $($alice.secret)" }

    $syncAlice = SyncData 'alice' '1' 'alice'
    $syncBob0 = SyncData 'bob' '1' 'bob'
    if ($syncAlice.ts -ne $FrozenTime) { throw "alice ts: $($syncAlice.ts)" }
    if ($syncAlice.user.pushFlags.status -ne $syncAlice.ts) { throw 'alice pushFlags.status != ts' }
    if ($syncBob0.user.pushFlags.status -ne $syncBob0.ts) { throw 'bob pushFlags.status != ts' }

    $invBefore = [int]$syncAlice.user.inventory.'30011'
    $bobInvBefore = [int]$syncBob0.user.inventory.'30011'
    if ($invBefore -lt 3) { throw "seed inventory 30011 too small: $invBefore" }
    $use = Send-Json '/user/useItem' '{"itemId":"30011","count":3}' @{ uid = 'alice'; secret = '1' }
    if ($use.Status -ne 200) { throw "alice useItem status $($use.Status): $($use.Body)" }
    $useBody = $use.Body | ConvertFrom-Json
    if ($useBody.playerDataDelta.modified.inventory.'30011' -ne ($invBefore - 3)) { throw "useItem delta: $($use.Body)" }
    $syncBob1 = SyncData 'bob' '1' 'bob'
    if ([int]$syncBob1.user.inventory.'30011' -ne $bobInvBefore) { throw "bob inventory changed: $($syncBob1.user.inventory.'30011')" }
    $syncAlice2 = SyncData 'alice' '1' 'alice'
    if ([int]$syncAlice2.user.inventory.'30011' -ne ($invBefore - 3)) { throw "alice inventory after useItem: $($syncAlice2.user.inventory.'30011')" }

    foreach ($u in @('alice', 'bob')) {
        $s = Send-Json '/account/syncStatus' '{}' @{ uid = $u; secret = '1' }
        $body = $s.Body | ConvertFrom-Json
        $modCount = @($body.playerDataDelta.modified.PSObject.Properties).Count
        $delCount = @($body.playerDataDelta.deleted.PSObject.Properties).Count
        if ($modCount -ne 0 -or $delCount -ne 0) { throw "$u unexpected delta: $($s.Body)" }
    }

    $bad = Send-Json '/account/syncData' '{"platform":2}' @{ uid = 'alice'; secret = 'wrong' }
    if ($bad.Status -ne 401) { throw "bad secret status: $($bad.Status) body=$($bad.Body)" }
    foreach ($token in @('', ' ', 'a b', 'ali ce')) {
        $lr = Send-Json '/account/login' ('{"token":' + (ConvertTo-Json $token -Compress) + '}') $null
        $lb = $lr.Body | ConvertFrom-Json
        if ($lb.result -ne 3) { throw "token $token should fail login: $($lr.Body)" }
    }

    # per-shard limit is 8 and there are 4 shards: 40 uids guarantee >8 in at least one shard
    for ($i = 1; $i -le 40; $i++) {
        $u = "u$i"
        $null = SyncData $u '1' $u
    }

    # M1 persistence layout: log_dir/shard-<id>/wal-<first_seq>.log (+ snapshot.bin, cold.log)
    $logs = Get-ChildItem $logDir -Recurse -Filter 'wal-*.log' -ErrorAction SilentlyContinue
    if (-not $logs) { throw "no shard wal logs under $logDir" }
    $all = ($logs | ForEach-Object { Read-SharedText $_.FullName }) -join ([Environment]::NewLine)
    if ($all -notmatch 'alice') { throw 'shard logs missing uid alice' }
    if ($all -notmatch 'bob') { throw 'shard logs missing uid bob' }
    $dtl2 = $false
    foreach ($log in $logs) {
        $bytes = Read-SharedBytes $log.FullName
        if ($bytes.Length -ge 4 -and $bytes[0] -eq 68 -and $bytes[1] -eq 84 -and $bytes[2] -eq 76 -and $bytes[3] -eq 50) { $dtl2 = $true }
    }
    if (-not $dtl2) { throw 'no DTL2 magic in shard wal logs' }
    $cold = Get-ChildItem $logDir -Recurse -Filter 'cold.log' -ErrorAction SilentlyContinue
    if (-not $cold) { throw "no cold.log under ${logDir}: LRU eviction did not persist state" }

    Start-Sleep -Milliseconds 200
    $serverOut = Read-SharedText $outLog
    if ($serverOut -notmatch 'evict player state') { throw "expected LRU eviction warn; server output: $serverOut" }

    Write-Output "SMOKE-MULTI OK: dev login(alice/bob) uid=token; isolation(30011: $invBefore -> $($invBefore - 3), bob stays $bobInvBefore); 401/result=3 ok; 40 players triggered per-shard LRU eviction; DTL2 uid logs + cold.log in $logDir"
}
finally {
    if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    Write-Output '--- server stderr ---'
    Get-Content $errLog -ErrorAction SilentlyContinue | Select-Object -Last 10
}
