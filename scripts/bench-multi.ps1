# M1 load test: 500 dev players on one server, mixed syncData/syncStatus/syncPushMessage.
# Measures steady-state latency after a warmup phase; checks the M1 gate:
#   syncData cache-hit p99 <= -ThresholdMs (default 20ms), failed = 0.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-multi.ps1
#   ... -Players 500 -Warmup 5 -Duration 10 -Connections 64
param(
    [string]$Exe = "target/release/dtnext.exe",
    [string]$BenchExe = "target/release/dtnext-bench.exe",
    [int]$Port = 19130,
    [int]$Players = 500,
    [int]$Warmup = 5,
    [int]$Duration = 10,
    [int]$Connections = 64,
    [int]$Shards = 4,
    [int]$MaxPlayersPerShard = 512,
    [int]$ThresholdMs = 20,
    [int]$BuildingThresholdMs = 20,
    [string]$SeedSave = "D:/develop/DoctorateTs/data/user/databases/1.json",
    [string]$LogDir = "tmp/logs-bench-multi",
    [string]$Mix = "config/bench-m1-mixed.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) { throw "server exe not found: $Exe" }
if (-not (Test-Path $BenchExe)) { throw "bench exe not found: $BenchExe" }
if (-not (Test-Path $Mix)) { throw "mix spec not found: $Mix" }
if (-not (Test-Path $SeedSave)) { throw "seed save not found: $SeedSave" }

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Get-ChildItem $LogDir -Force | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue | Out-Null

$configPath = "tmp/bench-multi.toml"
$config = @"
listen = "127.0.0.1:$Port"
shards = $Shards
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
frozen_time = 1700000000
max_players_per_shard = $MaxPlayersPerShard
log_dir = "$LogDir"
seed_save = "$SeedSave"
snapshot_interval_ms = 0
"@
[System.IO.File]::WriteAllText((Join-Path $root $configPath), $config, (New-Object System.Text.UTF8Encoding($false)))

Write-Output "> exe: $Exe"
Write-Output "> players: $Players  connections: $Connections  warmup: $($Warmup)s  duration: $($Duration)s"
Write-Output "> mix: $Mix  seed: $SeedSave"

$outLog = Join-Path $root "$LogDir/server.out"
$errLog = Join-Path $root "$LogDir/server.err"
$proc = Start-Process -FilePath (Join-Path $root $Exe) -ArgumentList @("--config", (Join-Path $root $configPath)) -PassThru -RedirectStandardOutput $outLog -RedirectStandardError $errLog
try {
    $ready = $false
    $url = "http://127.0.0.1:$Port/general/v1/server_time"
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
        if ($proc.HasExited) { throw "server exited early (code $($proc.ExitCode)); see $errLog" }
        try {
            $resp = Invoke-WebRequest -Uri $url -UseBasicParsing -TimeoutSec 1
            if ($resp.StatusCode -eq 200) { $ready = $true; break }
        } catch { }
    }
    if (-not $ready) { throw "server not ready within 20s" }
    Write-Output "> server is ready"

    $benchOut = & (Join-Path $root $BenchExe) --mix $Mix --base-url "http://127.0.0.1:$Port" --uid-count $Players --uid-prefix "p" --secret "1" --warmup $Warmup --duration $Duration --connections $Connections 2>&1
    $benchText = ($benchOut | Out-String)
    Write-Output "--- bench ---"
    Write-Output $benchText.TrimEnd()

    $failMatch = [regex]::Match($benchText, "ok=(\d+) failed=(\d+)")
    if (-not $failMatch.Success) { throw "could not parse bench summary" }
    $failed = [int64]$failMatch.Groups[2].Value
    $dataMatch = [regex]::Match($benchText, "(?m)^syncData\s+ok=(\d+)\s+rps=(\d+)\s+p50=\s*(\d+)us p90=\s*(\d+)us p99=\s*(\d+)us")
    if (-not $dataMatch.Success) { throw "could not parse syncData latency line" }
    $okCount = [int64]$dataMatch.Groups[1].Value
    $p99us = [int64]$dataMatch.Groups[5].Value
    $p99ms = [math]::Round($p99us / 1000.0, 2)
    $limit = $ThresholdMs * 1000
    Write-Output "> syncData: ok=$okCount p99=$($p99us)us ($($p99ms)ms)  threshold=$($ThresholdMs)ms"

    # /building/sync (second hottest M2 endpoint): 190KB identity + cached gzip.
    $buildingUs = $null
    $buildingMatch = [regex]::Match($benchText, "(?m)^buildingSync\s+ok=(\d+)\s+rps=(\d+)\s+p50=\s*(\d+)us p90=\s*(\d+)us p99=\s*(\d+)us")
    if ($buildingMatch.Success) {
        $buildingOk = [int64]$buildingMatch.Groups[1].Value
        $buildingUs = [int64]$buildingMatch.Groups[5].Value
        $buildingMs = [math]::Round($buildingUs / 1000.0, 2)
        $buildingLimit = $BuildingThresholdMs * 1000
        Write-Output "> buildingSync: ok=$buildingOk p99=$($buildingUs)us ($($buildingMs)ms)  threshold=$($BuildingThresholdMs)ms"
        if ($buildingOk -lt $Players) { throw "only $buildingOk buildingSync responses for $Players players" }
        if ($buildingUs -gt $buildingLimit) { throw "buildingSync p99 $($buildingMs)ms exceeds threshold $($BuildingThresholdMs)ms" }
    }

    if ($failed -ne 0) { throw "load test had $failed failed requests" }
    if ($p99us -gt $limit) { throw "syncData p99 $($p99ms)ms exceeds threshold $($ThresholdMs)ms" }
    if ($okCount -lt $Players) { throw "only $okCount syncData responses for $Players players" }

    if ($buildingMatch.Success) {
        Write-Output "BENCH-MULTI OK: $Players players, syncData p99=$($p99ms)ms <= $($ThresholdMs)ms, buildingSync p99=$($buildingMs)ms <= $($BuildingThresholdMs)ms, failed=0"
    } else {
        Write-Output "BENCH-MULTI OK: $Players players, syncData p99=$($p99ms)ms <= $($ThresholdMs)ms, failed=0"
    }
} finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}
