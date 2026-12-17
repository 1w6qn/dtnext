#requires -Version 7.0
# Load test: 500 dev players on one server, mixed endpoints.
# Each invocation gets a fresh child of -LogDir. Existing directories are never emptied.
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
#   pwsh -NoProfile -File scripts/bench-multi.ps1 -SeedSave "<test-player.json>"
#   ... -Players 500 -Warmup 5 -Duration 10 -Connections 64
#   ... -Mix config/bench/building-mixed.json -ThresholdMs 20 -BuildingThresholdMs 20
#   ... -Mix config/bench/building-realtime.json -RealTime -Rate 1000
param(
    [string]$Exe = "target/release/dtnext.exe",
    [string]$BenchExe = "target/release/dtnext-bench.exe",
    [ValidateRange(1024,65535)][int]$Port = 19130,
    [ValidateRange(1,20000)][int]$Players = 500,
    [ValidateRange(0,300)][int]$Warmup = 5,
    [ValidateRange(1,300)][int]$Duration = 10,
    [ValidateRange(1,512)][int]$Connections = 64,
    [int]$Shards = 4,
    [int]$MaxPlayersPerShard = 512,
    [int]$ThresholdMs = 20,
    [int]$BuildingThresholdMs = 20,
    [string]$SeedSave,
    [string]$Package,
    [switch]$OneRequestPerPlayer,
    [string]$ReadbackMix,
    [string]$LogDir = "tmp/logs-bench-multi",
    [string]$Mix = "config/bench/account-sync.json",
    [switch]$RealTime,
    [ValidateRange(0,100000)][long]$Rate = 0
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) { throw "server exe not found: $Exe" }
if (-not (Test-Path $BenchExe)) { throw "bench exe not found: $BenchExe" }
if (-not (Test-Path $Mix)) { throw "mix spec not found: $Mix" }
if ([string]::IsNullOrWhiteSpace($SeedSave) -or -not (Test-Path -LiteralPath $SeedSave -PathType Leaf)) { throw 'Pass -SeedSave with an explicit disposable test save; no personal save is selected automatically.' }
$mixRequests = @((Get-Content -Raw -Encoding UTF8 -LiteralPath $Mix | ConvertFrom-Json).requests)
$checked = @($mixRequests | Where-Object { @($_.assertions | Where-Object { $null -ne $_ }).Count -gt 0 }).Count
if (($checked -gt 0 -or $OneRequestPerPlayer) -and !$Package) {
    throw 'Pass -Package explicitly for contract-checked or first-request scenarios.'
}
if ($OneRequestPerPlayer -and (!$RealTime -or $Warmup -ne 0 -or $mixRequests.Count -ne 1 -or
    $mixRequests[0].auth -eq $false -or $checked -ne 1)) {
    throw 'OneRequestPerPlayer needs -RealTime -Warmup 0 and exactly one authenticated, contract-checked operation.'
}
$needsWarm = $checked -gt 0 -and !$OneRequestPerPlayer
if ($needsWarm -and ($checked -ne $mixRequests.Count -or
    @($mixRequests | Where-Object { $_.auth -eq $false }).Count -gt 0 -or
    $Warmup -lt 1 -or ($Rate -gt 0 -and $Warmup * $Rate -lt $Players))) {
    throw 'A checked warm mix needs authenticated, checked operations and enough warmup time for every player.'
}
$readback = $null
if ($ReadbackMix) {
    if (!$IsWindows) { throw 'Guarded write/readback in this wrapper requires Windows listener ownership verification.' }
    $checkedRead = @((Get-Content -Raw -Encoding UTF8 -LiteralPath $ReadbackMix | ConvertFrom-Json).requests)
    if (!$OneRequestPerPlayer -or $checkedRead.Count -ne 1 -or
        $checkedRead[0].method -cne 'POST' -or $checkedRead[0].path -cne '/account/syncData' -or
        $checkedRead[0].auth -eq $false -or !$checkedRead[0].assertions.Count) {
        throw 'ReadbackMix needs OneRequestPerPlayer and one authenticated contract-checked syncData read.'
    }
    $readback = $checkedRead[0]
}
$contentHash = $null
if ($Package) {
    $pkg = [IO.Path]::GetFullPath($Package,$root)
    $manifest = Join-Path $pkg 'manifest.json'
    if (!(Test-Path -LiteralPath $manifest -PathType Leaf)) { throw 'Package manifest missing.' }
    $contentHash = (Get-Content -Raw -Encoding UTF8 -LiteralPath $manifest | ConvertFrom-Json).content_hash
    if ($contentHash -cnotmatch '^[0-9a-f]{64}$' -or [IO.Path]::GetFileName($pkg) -cne $contentHash) {
        throw 'Pass the local package directory named by its content hash.'
    }
}
if ([string]::IsNullOrWhiteSpace($LogDir)) { throw 'Choose a disposable benchmark folder.' }
if ($env:DTNEXT_LOG_FILE) { throw 'Use a separate shell without DTNEXT_LOG_FILE.' }
if ($IsWindows) { . (Join-Path $PSScriptRoot 'lib/desktop/runtime-checks.ps1') }
$parent = [IO.Path]::GetFullPath($LogDir,$root)
if ([IO.Directory]::Exists($parent)) {
    foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($parent)) {
        if ([IO.Path]::GetFileName($entry) -cnotmatch '^run-[0-9a-f]{32}$') {
            throw 'LogDir is not an empty or dedicated benchmark folder. Choose a new one. No files were deleted.'
        }
    }
}
$LogDir = Join-Path $parent ("run-" + [Guid]::NewGuid().ToString('N'))
$playerDir = Join-Path $LogDir 'players'
$null = [IO.Directory]::CreateDirectory($playerDir)
$configPath = Join-Path $LogDir 'bench-multi.toml'
function Toml-Path([string]$Path) {
    return ConvertTo-Json -InputObject ([IO.Path]::GetFullPath($Path,$root).Replace('\','/')) -Compress
}
$frozenLine = if ($RealTime) { '' } else { 'frozen_time = 1700000000' }
$packageLine = if ($Package) { 'package = ' + (Toml-Path $pkg) } else { '' }
$config = @"
listen = "127.0.0.1:$Port"
arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0"
shards = $Shards
auth_mode = "dev"
server_uid = "1"
dev_secret = "1"
major_version = "446"
$frozenLine
$packageLine
max_players_per_shard = $MaxPlayersPerShard
log_dir = $(Toml-Path $playerDir)
config_path = $(Toml-Path (Join-Path $LogDir 'config.redb'))
social_path = $(Toml-Path (Join-Path $LogDir 'social.redb'))
pay_orders_path = $(Toml-Path (Join-Path $LogDir 'orders.json'))
mail_path = $(Toml-Path (Join-Path $LogDir 'mails.json'))
seed_save = $(Toml-Path $SeedSave)
snapshot_interval_ms = 0
[capture]
capacity = 0
"@
[IO.File]::WriteAllText($configPath, $config, [Text.UTF8Encoding]::new($false))

$modeText = if ($RealTime) { "real-time (passive accrual on, caches expire per second)" } else { "frozen (cache-hit gate)" }
Write-Output "> exe: $Exe"
Write-Output "> mode: $modeText"
Write-Output "> players: $Players  connections: $Connections  warmup: $($Warmup)s  duration: $($Duration)s"
Write-Output "> mix: $Mix  seed: $SeedSave"
if ($Rate -gt 0) { Write-Output "> rate: $Rate req/s" }

Write-Output "> isolated report: $LogDir"
$start = @{
    FilePath = [IO.Path]::GetFullPath($Exe,$root)
    WorkingDirectory = $LogDir
    ArgumentList = @('--config', ('"{0}"' -f $configPath))
    RedirectStandardOutput = Join-Path $LogDir 'server.out'
    RedirectStandardError = Join-Path $LogDir 'server.err'
    PassThru = $true
}
if ($IsWindows) { $start.WindowStyle = 'Hidden' }
$guard = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $Port)
try { $guard.Start() } catch { throw 'Selected HTTP port is occupied. No request was sent.' } finally { $guard.Stop() }
$boot = [Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process @start
try {
    $ready = $false
    $url = "http://127.0.0.1:$Port/general/v1/server_time"
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
        if ($proc.HasExited) { throw "server exited early (code $($proc.ExitCode)); see server.err in $LogDir" }
        try {
            if ($IsWindows -and -not (Test-DesktopListener $Port $proc.Id)) { continue }
            $resp = Invoke-WebRequest -Uri $url -NoProxy -MaximumRedirection 0 -TimeoutSec 1
            if ($resp.StatusCode -eq 200) { $ready = $true; break }
        } catch { }
    }
    if (-not $ready) { throw "server not ready within 20s" }
    $readyMs = $boot.ElapsedMilliseconds
    Write-Output "> server is ready after ${readyMs}ms (100ms poll; separate from route latency)"

    $reportPath = Join-Path $LogDir 'bench.json'
    $benchArgs = @("--mix", $Mix, "--json-out", $reportPath, "--base-url", "http://127.0.0.1:$Port", "--uid-count", $Players, "--uid-prefix", "p", "--secret", "1", "--warmup", $Warmup, "--duration", $Duration, "--connections", $Connections)
    if ($Rate -gt 0) { $benchArgs += @("--rate", $Rate) }
    if ($OneRequestPerPlayer) { $benchArgs += @("--requests", $Players) }
    if ($proc.HasExited -or ($IsWindows -and -not (Test-DesktopListener $Port $proc.Id))) {
        throw 'The isolated server does not own this loopback port. Benchmark cancelled.'
    }
    $benchOut = & ([IO.Path]::GetFullPath($BenchExe,$root)) @benchArgs 2>&1
    $benchExit = $LASTEXITCODE
    $benchText = ($benchOut | Out-String)
    Write-Output "--- bench ---"
    Write-Output $benchText.TrimEnd()

    if ($benchExit -ne 0) { throw "bench exited with code $benchExit" }
    $reported = Get-Content -Raw -Encoding UTF8 -LiteralPath $reportPath | ConvertFrom-Json
    $measurement = $reported.measurement
    $context = [ordered]@{
        schema = 1
        source = 'isolated-http-load-generator'
        clock = $(if ($RealTime) { 'wall' } else { 'frozen' })
        oneRequestPerPlayer = [bool]$OneRequestPerPlayer
        package = $contentHash
        serverSha256 = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
        benchSha256 = (Get-FileHash -LiteralPath $BenchExe -Algorithm SHA256).Hash.ToLowerInvariant()
        seedSha256 = (Get-FileHash -LiteralPath $SeedSave -Algorithm SHA256).Hash.ToLowerInvariant()
        mixSha256 = (Get-FileHash -LiteralPath $Mix -Algorithm SHA256).Hash.ToLowerInvariant()
        readbackMixSha256 = $(if ($ReadbackMix) { (Get-FileHash -LiteralPath $ReadbackMix -Algorithm SHA256).Hash.ToLowerInvariant() })
        players = $Players; shards = $Shards; connections = $Connections
        warmupSeconds = $Warmup; durationSeconds = $Duration; targetRps = $Rate
        serverReadyMs = $readyMs; jsonCheckedOperations = $checked
    }
    [IO.File]::WriteAllText((Join-Path $LogDir 'context.json'),
        (ConvertTo-Json -InputObject $context), [Text.UTF8Encoding]::new($false))
    if ($null -eq $measurement.failed -or $measurement.operations.Count -ne $mixRequests.Count) {
        throw "incomplete measurement in $reportPath"
    }
    $failed = [int64]$measurement.failed
    $missed = [int64]$measurement.missed
    $warmupFailed = [int64]$reported.warmup.failed
    $warmupMissed = [int64]$reported.warmup.missed
    if ($needsWarm -and [int64]$reported.warmup.ok -lt $Players) {
        throw "not every player completed a read before measurement; increase warmup and repeat: $reportPath"
    }

    $parts = @()
    for ($i = 0; $i -lt $mixRequests.Count; $i++) {
        $expected = $mixRequests[$i]
        $op = $measurement.operations[$i]
        if ($op.name -cne $expected.name) { throw "missing measurement for $($expected.name)" }
        $wanted = @($expected.assertions | Where-Object { $null -ne $_ }).Count
        if ($wanted -gt 0 -and $op.jsonAssertions -ne $wanted) { throw "business checks did not run for $($op.name)" }
        $contract = if ($wanted) { "json=$wanted" } else { 'HTTP-only' }
        $sample = if ($null -eq $op.p95Us) { 'none' } else { "$($op.p95Us)us" }
        Write-Output "> $($op.name): $contract ok=$($op.ok) failed=$($op.failed) missed=$($op.missed) p95=$sample"
        if ($op.ok -lt 1 -or $null -eq $op.p99Us) { throw "no successful samples for $($op.name); inspect bench.json" }
        if ($OneRequestPerPlayer -and $op.ok -ne $Players) {
            throw "only $($op.ok) successful first requests for $Players players; inspect bench.json"
        }
        if ($op.name -ceq 'syncData') {
            $limit = $ThresholdMs
            if (-not $RealTime -and $op.ok -lt $Players) {
                throw "only $($op.ok) syncData responses for $Players players"
            }
        } elseif ($op.name -ceq 'buildingSync') {
            $limit = $BuildingThresholdMs
        } else {
            continue
        }
        $ms = ([int64]$op.p99Us / 1000.0).ToString('0.00')
        Write-Output "> $($op.name): ok=$($op.ok) p99=$($op.p99Us)us (${ms}ms)"
        $part = "$($op.name) p99=${ms}ms"
        if (-not $RealTime) {
            if ($op.p99Us -gt ($limit * 1000)) { throw "$part exceeds threshold ${limit}ms" }
            $part += " <= ${limit}ms"
        }
        $parts += $part
    }

    if ($failed -ne 0 -or $missed -ne 0 -or $warmupFailed -ne 0 -or $warmupMissed -ne 0) {
        throw "incomplete run: failed=$failed missed=$missed warmupFailed=$warmupFailed warmupMissed=$warmupMissed; inspect bench.json"
    }
    if ($readback) {
        if ($proc.HasExited -or ($IsWindows -and -not (Test-DesktopListener $Port $proc.Id))) {
            throw 'The isolated server disappeared before independent readback.'
        }
        $receiptPath = Join-Path $LogDir 'readback.json'
        $receiptArgs = @(
            '--mix', $ReadbackMix, '--json-out', $receiptPath, '--base-url', "http://127.0.0.1:$Port",
            '--uid-count', $Players, '--uid-prefix', 'p', '--secret', '1', '--warmup', '0',
            '--duration', $Duration, '--connections', $Connections, '--requests', $Players
        )
        if ($Rate -gt 0) { $receiptArgs += @('--rate', $Rate) }
        & ([IO.Path]::GetFullPath($BenchExe,$root)) @receiptArgs
        if ($LASTEXITCODE -ne 0) { throw 'Readback tool failed; no write verification.' }
        $receipt = (Get-Content -Raw -Encoding UTF8 -LiteralPath $receiptPath | ConvertFrom-Json).measurement
        if ($receipt.operations.Count -ne 1 -or $receipt.operations[0].name -cne $readback.name -or
            $receipt.operations[0].jsonAssertions -ne $readback.assertions.Count -or
            $receipt.ok -ne $Players -or $receipt.failed -ne 0 -or $receipt.missed -ne 0) {
            throw "readback did not verify every player in $receiptPath"
        }
        Write-Output "> independent readback: $Players published room rosters verified (not part of write latency)"
    }
    $summary = (@("$Players players") + $parts + @("failed=0, missed=0")) -join ', '
    if ($RealTime) {
        Write-Output "BENCH-MULTI INFO (real-time, not gated): $summary"
    } else {
        Write-Output "BENCH-MULTI OK: $summary"
    }
} finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -InputObject $proc -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}
