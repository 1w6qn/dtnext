# Load test: 500 dev players on one server, mixed endpoints.
#
# Two modes:
# - frozen (default): server clock frozen at 1700000000, so responses cache per
#   (ts, version) and the run measures cache-hit latency. Checks the M1 multi-player
#   gate: syncData p99 <= -ThresholdMs (default 20ms), failed = 0.
# - -RealTime: no frozen_time; every second the passive building tick runs and the
#   per-(ts, version) caches miss. Use -Rate to emulate a realistic client polling
#   frequency. Latency is reported as INFO (not gated) because the frozen-time gate
#   is defined on cache hits.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-multi.ps1
#   ... -Players 500 -Warmup 5 -Duration 10 -Connections 64
#   ... -Mix config/bench-m2-mixed.json -ThresholdMs 20 -BuildingThresholdMs 20
#   ... -Mix config/bench-m2-realtime.json -RealTime -Rate 1000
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
    [string]$Mix = "config/bench-m1-mixed.json",
    [switch]$RealTime,
    [long]$Rate = 0
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) { throw "server exe not found: $Exe" }
if (-not (Test-Path $BenchExe)) { throw "bench exe not found: $BenchExe" }
if (-not (Test-Path $Mix)) { throw "mix spec not found: $Mix" }
if (-not (Test-Path $SeedSave)) { throw "seed save not found: $SeedSave" }
if (-not $RealTime) { New-Item -ItemType Directory -Force -Path $LogDir | Out-Null }
Get-ChildItem $LogDir -Force | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue | Out-Null

$configPath = "tmp/bench-multi.toml"
$frozenLine = if ($RealTime) { "" } else { "frozen_time = 1700000000" }
$config = @"
listen = "127.0.0.1:$Port"
shards = $Shards
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
$frozenLine
max_players_per_shard = $MaxPlayersPerShard
log_dir = "$LogDir"
seed_save = "$SeedSave"
snapshot_interval_ms = 0
"@
[System.IO.File]::WriteAllText((Join-Path $root $configPath), $config, (New-Object System.Text.UTF8Encoding($false)))

$modeText = if ($RealTime) { "real-time (passive accrual on, caches expire per second)" } else { "frozen (cache-hit gate)" }
Write-Output "> exe: $Exe"
Write-Output "> mode: $modeText"
Write-Output "> players: $Players  connections: $Connections  warmup: $($Warmup)s  duration: $($Duration)s"
Write-Output "> mix: $Mix  seed: $SeedSave"
if ($Rate -gt 0) { Write-Output "> rate: $Rate req/s" }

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

    $benchArgs = @("--mix", $Mix, "--base-url", "http://127.0.0.1:$Port", "--uid-count", $Players, "--uid-prefix", "p", "--secret", "1", "--warmup", $Warmup, "--duration", $Duration, "--connections", $Connections)
    if ($Rate -gt 0) { $benchArgs += @("--rate", $Rate) }
    $benchOut = & (Join-Path $root $BenchExe) @benchArgs 2>&1
    $benchText = ($benchOut | Out-String)
    Write-Output "--- bench ---"
    Write-Output $benchText.TrimEnd()

    $failMatch = [regex]::Match($benchText, "ok=(\d+) failed=(\d+)")
    if (-not $failMatch.Success) { throw "could not parse bench summary" }
    $failed = [int64]$failMatch.Groups[2].Value
    if ($failed -ne 0) { throw "load test had $failed failed requests" }

    $dataMatch = [regex]::Match($benchText, "(?m)^syncData\s+ok=(\d+)\s+rps=(\d+)\s+p50=\s*(\d+)us p90=\s*(\d+)us p99=\s*(\d+)us")
    $dataP99 = $null
    if ($dataMatch.Success) {
        $dataOk = [int64]$dataMatch.Groups[1].Value
        $dataP99 = [int64]$dataMatch.Groups[5].Value
        $dataMs = [math]::Round($dataP99 / 1000.0, 2)
        Write-Output "> syncData: ok=$dataOk p99=$($dataP99)us ($($dataMs)ms)"
        if (-not $RealTime -and $dataOk -lt $Players) { throw "only $dataOk syncData responses for $Players players" }
        if (-not $RealTime -and $dataP99 -gt ($ThresholdMs * 1000)) {
            throw "syncData p99 $($dataMs)ms exceeds threshold $($ThresholdMs)ms"
        }
    }

    # /building/sync (second hottest M2 endpoint): 190KB identity + cached gzip.
    $buildingMatch = [regex]::Match($benchText, "(?m)^buildingSync\s+ok=(\d+)\s+rps=(\d+)\s+p50=\s*(\d+)us p90=\s*(\d+)us p99=\s*(\d+)us")
    $buildingP99 = $null
    if ($buildingMatch.Success) {
        $buildingOk = [int64]$buildingMatch.Groups[1].Value
        $buildingP99 = [int64]$buildingMatch.Groups[5].Value
        $buildingMs = [math]::Round($buildingP99 / 1000.0, 2)
        Write-Output "> buildingSync: ok=$buildingOk p99=$($buildingP99)us ($($buildingMs)ms)"
        if ($buildingOk -lt 1) { throw "no buildingSync responses recorded" }
        if (-not $RealTime -and $buildingP99 -gt ($BuildingThresholdMs * 1000)) {
            throw "buildingSync p99 $($buildingMs)ms exceeds threshold $($BuildingThresholdMs)ms"
        }
    }

    if ($RealTime) {
        $parts = @()
        if ($dataP99) { $parts += "syncData p99=$(($dataP99 / 1000.0).ToString('0.00'))ms" }
        if ($buildingP99) { $parts += "buildingSync p99=$(($buildingP99 / 1000.0).ToString('0.00'))ms" }
        Write-Output "BENCH-MULTI INFO (real-time, not gated): $Players players, $($parts -join ', '), failed=0"
    } else {
        $summary = "BENCH-MULTI OK: $Players players"
        if ($dataP99) { $summary += ", syncData p99=$(($dataP99 / 1000.0).ToString('0.00'))ms <= $($ThresholdMs)ms" }
        if ($buildingP99) { $summary += ", buildingSync p99=$(($buildingP99 / 1000.0).ToString('0.00'))ms <= $($BuildingThresholdMs)ms" }
        $summary += ", failed=0"
        Write-Output $summary
    }
} finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}
