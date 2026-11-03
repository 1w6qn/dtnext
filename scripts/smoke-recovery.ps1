# M1 recovery smoke: kill -9 the server, then verify snapshot + WAL replay.
#
# Phase A: fresh server (dev auth, shards=N, snapshot_interval_ms) -> login alice/bob,
#          alice uses 3x item 30011 (728 -> 725), bob stays 728, wait past the snapshot
#          interval, one more syncData per player, then TerminateProcess
#          (Stop-Process -Force == kill -9). Assert shard-<N>/snapshot.bin and
#          shard-<N>/wal-*.log exist and phase A stdout/stderr has no panic.
# Phase B: restart with the same log_dir; measure Start-Process -> first HTTP-ready ms
#          (PASS <= 1000ms, WARN > 1000ms, FAIL > 2500ms); assert alice==725, bob==728,
#          empty playerDataDelta, ts/pushFlags unchanged, and stdout contains "recovered".
#
# The server keeps its log/stdout files open: every read uses FileShare.ReadWrite.
# No cargo build here: pass -Exe or build first (scripts/build.ps1).

param(
    [int]$Port = 19220,
    [long]$FrozenTime = 1700000000,
    [string]$SeedSave = 'D:/develop/DoctorateTs/data/user/databases/1.json',
    [string]$Package = 'data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793',
    [string]$Exe = 'target/debug/dtnext.exe',
    [int]$SnapshotIntervalMs = 1000,
    [int]$Shards = 4,
    [switch]$KeepLogs
)
$ErrorActionPreference = 'Stop'

$proj = Split-Path -Parent $PSScriptRoot
if ([System.IO.Path]::IsPathRooted($Exe)) { $bin = $Exe } else { $bin = Join-Path $proj $Exe }
if (-not (Test-Path $bin)) {
    throw "missing server exe: $bin (this script never runs cargo; run scripts/build.ps1 first)"
}

$logDir = Join-Path $proj 'tmp\logs-smoke-recovery'
$cfgPath = Join-Path $proj 'tmp\smoke-recovery.toml'
$outA = Join-Path $proj 'tmp\smoke-recovery-a.out'
$errA = Join-Path $proj 'tmp\smoke-recovery-a.err'
$outB = Join-Path $proj 'tmp\smoke-recovery-b.out'
$errB = Join-Path $proj 'tmp\smoke-recovery-b.err'
if ([System.IO.Path]::IsPathRooted($Package)) { $pkgPath = $Package } else { $pkgPath = Join-Path $proj $Package }
if ([System.IO.Path]::IsPathRooted($SeedSave)) { $seedPath = $SeedSave } else { $seedPath = Join-Path $proj $SeedSave }

function Write-Step([string]$Text) { Write-Output ("> " + $Text) }

# Server holds write handles on its logs/stdout: read with explicit FileShare.ReadWrite.
function Read-SharedText([string]$Path) {
    if (-not (Test-Path $Path)) { return '' }
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try { $sr = New-Object System.IO.StreamReader($fs); return $sr.ReadToEnd() } finally { $fs.Dispose() }
}

# POST JSON and return @{ Status = <int>; Body = <string> }; 4xx does not throw.
function Send-Json([string]$Path, [string]$Json, $Headers) {
    $p = @{
        Uri = "http://127.0.0.1:$Port$Path"
        Method = 'Post'
        Body = [System.Text.Encoding]::UTF8.GetBytes($Json)
        ContentType = 'application/json; charset=utf-8'
        UseBasicParsing = $true
        TimeoutSec = 5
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

function Login([string]$Token) {
    $r = Send-Json '/account/login' ('{"token":' + (ConvertTo-Json $Token -Compress) + '}') $null
    if ($r.Status -ne 200) { throw "login $Token status $($r.Status): $($r.Body)" }
    return $r.Body | ConvertFrom-Json
}

function SyncData([string]$Uid, [string]$Secret, [string]$Tag) {
    $h = @{ uid = $Uid; secret = $Secret; seqnum = '1' }
    $r = Send-Json '/account/syncData' '{"platform":2}' $h
    if ($r.Status -ne 200) { throw "$Tag syncData status $($r.Status): $($r.Body)" }
    return $r.Body | ConvertFrom-Json
}

function Assert-EmptyDelta($Sync, [string]$Tag) {
    $mod = @($Sync.playerDataDelta.modified.PSObject.Properties).Count
    $del = @($Sync.playerDataDelta.deleted.PSObject.Properties).Count
    if ($mod -ne 0 -or $del -ne 0) {
        throw "$Tag playerDataDelta not empty after recovery (modified=$mod deleted=$del)"
    }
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

function Wait-Ready($Proc, [int]$TimeoutSec) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    do {
        if ($Proc.HasExited) { throw "server exited early: code $($Proc.ExitCode)" }
        Start-Sleep -Milliseconds 50
        $r = $null
        try { $r = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/general/v1/server_time" -UseBasicParsing -TimeoutSec 1 } catch { $r = $null }
    } while (-not $r -and (Get-Date) -lt $deadline)
    if (-not $r) { throw "server not ready within $($TimeoutSec)s (GET /general/v1/server_time)" }
}

function Start-Server([string]$OutLog, [string]$ErrLog) {
    Remove-Item -Force $OutLog, $ErrLog -ErrorAction SilentlyContinue
    return Start-Process -FilePath $bin -ArgumentList @('--config', $cfgPath) -WorkingDirectory $proj -PassThru -WindowStyle Hidden -RedirectStandardOutput $OutLog -RedirectStandardError $ErrLog
}

$fail = $null
$summary = ''
$pA = $null
$pB = $null
$startupMs = 0
$recoveryMs = 0
$preKillAliceTs = 0
$preKillBobTs = 0

try {
    Assert-PortFree $Port
    Write-Step "exe: $bin"
    Write-Step "clean $logDir and $cfgPath"
    Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
    Remove-Item -Force $cfgPath, $outA, $errA, $outB, $errB -ErrorAction SilentlyContinue

    $cfg = @"
listen = "127.0.0.1:$Port"
shards = $Shards
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
frozen_time = $FrozenTime
log_dir = "$($logDir.Replace('\', '/'))"
max_players_per_shard = 512
seed_save = "$($seedPath.Replace('\', '/'))"
package = "$($pkgPath.Replace('\', '/'))"
snapshot_interval_ms = $SnapshotIntervalMs
"@
    Set-Content -Path $cfgPath -Value $cfg -Encoding UTF8

    # ---- Phase A: mutate, snapshot, kill -9 ----------------------------------
    Write-Step "phase A: start server (snapshot_interval_ms=$SnapshotIntervalMs)"
    $swA = [System.Diagnostics.Stopwatch]::StartNew()
    $pA = Start-Server $outA $errA
    Wait-Ready $pA 20
    $swA.Stop()
    $startupMs = $swA.ElapsedMilliseconds
    Write-Step "phase A: HTTP-ready in $startupMs ms"

    $alice = Login 'alice'
    $bob = Login 'bob'
    if ($alice.result -ne 0 -or $alice.uid -ne 'alice') { throw "alice login: $($alice | ConvertTo-Json -Compress)" }
    if ($bob.result -ne 0 -or $bob.uid -ne 'bob') { throw "bob login: $($bob | ConvertTo-Json -Compress)" }
    if ($alice.secret -ne '1') { throw "dev secret: $($alice.secret)" }

    $syncAlice0 = SyncData 'alice' '1' 'phaseA/alice/first'
    $syncBob0 = SyncData 'bob' '1' 'phaseA/bob/first'
    if ([long]$syncAlice0.ts -ne $FrozenTime) { throw "alice ts: $($syncAlice0.ts)" }
    if ([long]$syncBob0.ts -ne $FrozenTime) { throw "bob ts: $($syncBob0.ts)" }
    $invAlice = [int]$syncAlice0.user.inventory.'30011'
    $invBob = [int]$syncBob0.user.inventory.'30011'
    if ($invAlice -ne 728) { throw "unexpected seed inventory 30011=$invAlice (expected 728)" }
    if ($invBob -ne 728) { throw "unexpected bob inventory 30011=$invBob (expected 728)" }

    $use = Send-Json '/user/useItem' '{"itemId":"30011","instId":null,"count":3}' @{ uid = 'alice'; secret = '1' }
    if ($use.Status -ne 200) { throw "alice useItem status $($use.Status): $($use.Body)" }
    $useBody = $use.Body | ConvertFrom-Json
    if ($useBody.playerDataDelta.modified.inventory.'30011' -ne 725) { throw "useItem delta inventory: $($use.Body)" }
    $syncAlice1 = SyncData 'alice' '1' 'phaseA/alice/after-use'
    if ([int]$syncAlice1.user.inventory.'30011' -ne 725) { throw "alice inventory after useItem: $($syncAlice1.user.inventory.'30011')" }

    Write-Step "phase A: wait $($SnapshotIntervalMs + 1500) ms past snapshot interval"
    Start-Sleep -Milliseconds ($SnapshotIntervalMs + 1500)
    $syncAlice2 = SyncData 'alice' '1' 'phaseA/alice/snapshot-trigger'
    $syncBob2 = SyncData 'bob' '1' 'phaseA/bob/snapshot-trigger'
    if ([int]$syncAlice2.user.inventory.'30011' -ne 725) { throw "alice inventory before kill: $($syncAlice2.user.inventory.'30011')" }
    $preKillAliceTs = [long]$syncAlice2.ts
    $preKillBobTs = [long]$syncBob2.ts
    # Give the snapshot writer a moment to flush after the trigger request.
    Start-Sleep -Milliseconds 300

    Write-Step 'phase A: kill -9 (Stop-Process -Force)'
    Stop-Process -Id $pA.Id -Force
    if (-not $pA.WaitForExit(5000)) { throw 'server process did not exit after kill' }
    $pA = $null

    $shardDirs = @(Get-ChildItem -Path $logDir -Directory -Filter 'shard-*' -ErrorAction SilentlyContinue)
    if ($shardDirs.Count -lt 1) {
        $names = @(Get-ChildItem -Path $logDir -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) -join ', '
        throw "no shard-<N> subdirs under $logDir (found: $names); per-shard persistence layout missing?"
    }
    $snapshots = @()
    $wals = @()
    foreach ($d in $shardDirs) {
        $snapshots += @(Get-ChildItem -Path $d.FullName -File -Filter 'snapshot.bin' -ErrorAction SilentlyContinue)
        $wals += @(Get-ChildItem -Path $d.FullName -File -Filter 'wal-*.log' -ErrorAction SilentlyContinue)
    }
    if ($snapshots.Count -lt 1) { throw "no snapshot.bin under any $logDir\shard-* (snapshot not flushed before kill)" }
    if ($wals.Count -lt 1) { throw "no wal-*.log under any $logDir\shard-* (WAL missing)" }
    if ($shardDirs.Count -lt $Shards) { Write-Output ("WARN: only " + $shardDirs.Count + "/" + $Shards + " shard dirs created") }
    Write-Step ("phase A: artifacts ok: " + $shardDirs.Count + " shard dir(s), " + $snapshots.Count + " snapshot(s), " + $wals.Count + " wal file(s)")

    $logA = Read-SharedText $outA
    $errTextA = Read-SharedText $errA
    $allA = $logA + [Environment]::NewLine + $errTextA
    if ($allA -match 'panicked at|RUST_BACKTRACE|thread .* panicked') { throw "server panicked during phase A: $($allA)" }
    if ($logA -notmatch 'dtnext ready') { throw "phase A stdout missing 'dtnext ready': $($logA)" }

    # ---- Phase B: restart, replay snapshot + WAL tail, verify state ----------
    Write-Step 'phase B: restart with the same log_dir'
    Assert-PortFree $Port
    $swB = [System.Diagnostics.Stopwatch]::StartNew()
    $pB = Start-Server $outB $errB
    Wait-Ready $pB 20
    $swB.Stop()
    $recoveryMs = $swB.ElapsedMilliseconds
    if ($recoveryMs -gt 2500) { throw "recovery took $recoveryMs ms (> 2500 ms FAIL threshold)" }
    if ($recoveryMs -gt 1000) {
        Write-Output ("WARN: recovery took $recoveryMs ms (> 1000 ms target, <= 2500 ms)")
    } else {
        Write-Step "phase B: recovered in $recoveryMs ms (target <= 1000 ms)"
    }

    $aliceB = Login 'alice'
    $bobB = Login 'bob'
    if ($aliceB.result -ne 0 -or $aliceB.uid -ne 'alice') { throw "alice login after restart: $($aliceB | ConvertTo-Json -Compress)" }
    if ($bobB.result -ne 0 -or $bobB.uid -ne 'bob') { throw "bob login after restart: $($bobB | ConvertTo-Json -Compress)" }

    $syncAliceB = SyncData 'alice' '1' 'phaseB/alice'
    $syncBobB = SyncData 'bob' '1' 'phaseB/bob'
    $invAliceB = [int]$syncAliceB.user.inventory.'30011'
    $invBobB = [int]$syncBobB.user.inventory.'30011'
    if ($invAliceB -ne 725) { throw "alice inventory after recovery = $invAliceB (expected 725)" }
    if ($invBobB -ne 728) { throw "bob inventory after recovery = $invBobB (expected 728)" }
    if ([long]$syncAliceB.ts -ne $FrozenTime) { throw "alice ts after recovery = $($syncAliceB.ts) (expected $FrozenTime)" }
    Assert-EmptyDelta $syncAliceB 'phaseB/alice'
    Assert-EmptyDelta $syncBobB 'phaseB/bob'
    if ([long]$syncAliceB.user.pushFlags.status -ne $preKillAliceTs) {
        throw "alice pushFlags.status = $($syncAliceB.user.pushFlags.status), expected pre-kill ts $preKillAliceTs"
    }
    if ([long]$syncBobB.user.pushFlags.status -ne $preKillBobTs) {
        throw "bob pushFlags.status = $($syncBobB.user.pushFlags.status), expected pre-kill ts $preKillBobTs"
    }

    Start-Sleep -Milliseconds 200
    $logB = Read-SharedText $outB
    $errTextB = Read-SharedText $errB
    $allB = $logB + [Environment]::NewLine + $errTextB
    if ($allB -match 'panicked at|RUST_BACKTRACE|thread .* panicked') { throw "server panicked after restart: $($allB)" }
    $recoveredLines = ([regex]::Matches($logB, 'recovered')).Count
    if ($recoveredLines -lt 1) { throw "phase B stdout has no 'recovered' line: $($logB)" }
    if ($recoveredLines -lt $Shards) { Write-Output ("WARN: only " + $recoveredLines + "/" + $Shards + " 'recovered' line(s) in stdout") }

    $summary = "dev login(alice/bob); useItem 30011 728->725; snapshot+WAL on disk; kill -9; " +
        "recovered in $recoveryMs ms; alice=725 bob=728; empty delta; ts=$FrozenTime; " +
        "recovered lines=$recoveredLines/$Shards; phase A startup=$($startupMs)ms"
}
catch {
    $fail = $_.Exception.Message
}
finally {
    foreach ($proc in @($pA, $pB)) {
        if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    }
    if (-not $KeepLogs -and -not $fail) {
        Remove-Item -Recurse -Force $logDir -ErrorAction SilentlyContinue
        Remove-Item -Force $cfgPath, $outA, $errA, $outB, $errB -ErrorAction SilentlyContinue
    }
}

if ($fail) {
    Write-Output ("SMOKE-RECOVERY FAIL: " + $fail)
    foreach ($pair in @(@('phase A stdout', $outA), @('phase A stderr', $errA), @('phase B stdout', $outB), @('phase B stderr', $errB))) {
        if (Test-Path $pair[1]) {
            Write-Output ("--- " + $pair[0] + " (tail) ---")
            Get-Content $pair[1] -Tail 10 -ErrorAction SilentlyContinue
        }
    }
    exit 1
}
Write-Output ("SMOKE-RECOVERY OK: " + $summary)
exit 0
