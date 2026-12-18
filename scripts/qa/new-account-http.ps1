#Requires -Version 7.0
<#
.SYNOPSIS
Run the production account API on an isolated Windows loopback server.
Build first: cargo build --locked --offline -p dtnext-bin --bin dtnext
Uses a fresh D: tmp directory, the local current resource package, and no seed.
No client, production config, external connections, or captured response data.
#>
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-Smoke([bool]$Ok, [string]$Check) {
    if (!$Ok) { throw "New account smoke failed: $Check" }
}
function Read-Object([string]$Path) {
    Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json -AsHashtable
}
function Node($Value, [string[]]$Path) {
    foreach ($key in $Path) {
        if ($Value -isnot [Collections.IDictionary]) { return $null }
        $Value = $Value[$key]
    }
    return $Value
}
function Toml([string]$Value) { ConvertTo-Json -InputObject ($Value.Replace('\','/')) -Compress }
function Directory-Only([string]$Path) {
    $entry = Get-Item -LiteralPath $Path -Force
    Assert-Smoke ($entry.PSIsContainer -and !($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) 'non-redirected workspace directory'
    return $entry.FullName
}

$repo = Directory-Only (Join-Path $PSScriptRoot '../..')
Assert-Smoke ($IsWindows -and $repo.StartsWith('D:\',[StringComparison]::OrdinalIgnoreCase)) 'run on the repository D: drive'
$tmp = Directory-Only (Join-Path $repo 'tmp')
$exe = Join-Path $repo 'target/debug/dtnext.exe'
Assert-Smoke (Test-Path -LiteralPath $exe -PathType Leaf) 'build the production service first'
. (Join-Path $PSScriptRoot '../lib/bench-listener.ps1')

$resource = Join-Path $repo 'data/resources'
$release = (Read-Object (Join-Path $resource 'current.json'))['release']
Assert-Smoke ($release -cmatch '\A[0-9a-f]{64}\z') 'valid local release ID'
$releaseDir = Join-Path $resource "releases/$release"
$releaseFile = Join-Path $releaseDir 'release.json'
Assert-Smoke ((Get-FileHash -LiteralPath $releaseFile -Algorithm SHA256).Hash -ieq $release) 'release manifest digest'
$r = Read-Object $releaseFile
$pkgKey = $r['package']
Assert-Smoke ($pkgKey -cmatch '\Apkg/[0-9a-f]{64}\z') 'local release package path'
$package = Join-Path $releaseDir $pkgKey
$manifest = Join-Path $package 'manifest.json'
$hash = (Read-Object $manifest)['content_hash']
Assert-Smoke ($hash -ceq $pkgKey.Substring(4) -and $r['files']["$pkgKey/manifest.json"] -ieq (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash) 'content manifest matches the release'

$nonce = [Guid]::NewGuid().ToString('N')
$run = Join-Path $tmp "new-account-http-$nonce"
Assert-Smoke (!(Test-Path -LiteralPath $run)) 'refuse to reuse any existing test folder'
$null = New-Item -ItemType Directory -Path $run
$state = Join-Path $run 'state'
$lab = Join-Path $state '.dtnext-clock-lab'
$cfg = Join-Path $run 'test.toml'
$uid = "new-role-$nonce"
$nick = 'QA' + $nonce.Substring(0, 6)
$secret = [Guid]::NewGuid().ToString('N')
$originalTemp = @($env:TEMP,$env:TMP,$env:TMPDIR)
$env:TEMP = $env:TMP = $env:TMPDIR = $run

function New-Config([int]$Port, [long]$Time) {
    # No managed accounts, resource updater, asset distributor, plugin delivery, or seed.
    # Every writable default is given a local parent even before the clock guard rewrites them.
    $content = @"
listen = "127.0.0.1:$Port"
arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0"
shards = 1
auth_mode = "dev"
server_uid = "$uid"
dev_secret = "$secret"
frozen_time = $Time
package = $(Toml $package)
log_dir = $(Toml $state)
config_path = $(Toml (Join-Path $lab 'config.redb'))
social_path = $(Toml (Join-Path $lab 'social.redb'))
mail_path = $(Toml (Join-Path $lab 'mails.json'))
pay_orders_path = $(Toml (Join-Path $lab 'orders.json'))
snapshot_interval_ms = 0
client_lua_console = false
[capture]
capacity = 0
max_body_bytes = 0
[manage]
token_file = $(Toml (Join-Path $lab 'admin-token'))
[storage]
require_shard_storage_on_start = true
"@
    [IO.File]::WriteAllText($cfg, $content, [Text.UTF8Encoding]::new($false))
}

function Launch([bool]$Check) {
    $startInfo = [Diagnostics.ProcessStartInfo]::new($exe)
    $startInfo.WorkingDirectory = $run
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardInput = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    foreach ($key in @('DTNEXT_LOG_FILE','DTNEXT_LOG_FILTER','DTNEXT_LOG_FORMAT','RUST_LOG')) {
        $null = $startInfo.Environment.Remove($key)
    }
    $startInfo.ArgumentList.Add('--config')
    $startInfo.ArgumentList.Add($cfg)
    $startInfo.ArgumentList.Add($(if ($Check) { '--check-config' } else { '--launcher-stdin' }))
    $process = [Diagnostics.Process]::Start($startInfo)
    return @{ Process = $process; Out = $process.StandardOutput.ReadToEndAsync(); Err = $process.StandardError.ReadToEndAsync() }
}

function Close-Owned($Child, [int]$Port) {
    $process = $Child.Process
    $pidOwn = $process.Id
    $timedOut = $false
    try {
        $process.StandardInput.Close()
        if (!$process.WaitForExit(15000)) {
            $timedOut = $true
            if (!$process.HasExited) { $process.Kill() }
            [void]$process.WaitForExit(5000)
        }
        Assert-Smoke ($process.HasExited -and !(Test-DesktopListener $Port $pidOwn)) 'owned service process and listener stopped'
        Assert-Smoke (!$timedOut -and $process.ExitCode -eq 0) 'service stopped gracefully with exit 0'
    } finally {
        $process.Dispose()
    }
}

function Request($Client, $Child, [int]$Port, [string]$Route, $Body, $Headers) {
    Assert-Smoke (!$Child.Process.HasExited -and (Test-DesktopListener $Port $Child.Process.Id)) 'request is on the owned loopback listener'
    $req = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Post, "http://127.0.0.1:$Port/$Route")
    try {
        $req.Content = [Net.Http.StringContent]::new((ConvertTo-Json -InputObject $Body -Compress),[Text.Encoding]::UTF8,'application/json')
        foreach ($header in $Headers.GetEnumerator()) {
            [void]$req.Headers.TryAddWithoutValidation($header.Key,[string]$header.Value)
        }
        $res = $Client.SendAsync($req).GetAwaiter().GetResult()
        try {
            Assert-Smoke ($res.IsSuccessStatusCode) "$Route HTTP succeeded"
            return $res.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json -AsHashtable -Depth 100
        } finally { $res.Dispose() }
    } finally { $req.Dispose() }
}

function Login-Sync($Client, $Child, [int]$Port) {
    $login = Request $Client $Child $Port 'account/login' @{ token=$uid; clientVersion=$r['client_version']; assetsVersion=$r['res_version'] } @{}
    Assert-Smoke ($login['result'] -eq 0 -and $login['uid'] -ceq $uid -and $login['secret'] -ceq $secret) 'local role authenticated with generated credentials'
    $who = @{ uid=$uid; secret=$login['secret'] }
    $sync = Request $Client $Child $Port 'account/syncData' @{ platform=1 } $who
    Assert-Smoke ($sync['result'] -eq 0 -and (Node $sync @('user','status','uid')) -ceq $uid) 'production sync returned the owned synthetic role'
    return @{ User=$sync['user']; Who=$who }
}

$handler = [Net.Http.HttpClientHandler]::new()
$handler.UseProxy = $false
$handler.AllowAutoRedirect = $false
$client = [Net.Http.HttpClient]::new($handler)
$client.Timeout = [TimeSpan]::FromSeconds(10)
$startTime = ([DateTimeOffset]'2026-12-18T01:00:00Z').ToUnixTimeSeconds()
try {
    foreach ($phase in 0,1) {
        $reserve = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
        try { $reserve.Start(); $port = $reserve.LocalEndpoint.Port }
        finally { $reserve.Stop() }
        Assert-Smoke (!([Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners().Port -contains $port)) 'selected port has no existing listener'
        New-Config $port ($startTime + 86400 * $phase)
        Close-Owned (Launch $true) $port
        $child = Launch $false
        try {
            $deadline = [Diagnostics.Stopwatch]::StartNew()
            $ownedListener = { !$child.Process.HasExited -and (Test-DesktopListener $port $child.Process.Id) }
            $labReady = {
                (Test-Path -LiteralPath (Join-Path $lab 'clock.identity') -PathType Leaf) -and
                (Test-Path -LiteralPath (Join-Path $lab 'config.redb') -PathType Leaf) -and
                (Test-Path -LiteralPath (Join-Path $lab 'social.redb') -PathType Leaf) -and
                (Test-Path -LiteralPath (Join-Path $lab 'players') -PathType Container)
            }
            # The game socket binds before the shard database is ready.
            while (!$child.Process.HasExited -and $deadline.Elapsed.TotalSeconds -lt 20 -and !((& $ownedListener) -and (& $labReady))) {
                Start-Sleep -Milliseconds 150
            }
            Assert-Smoke (& $ownedListener) 'isolated server started on owned PID'
            Assert-Smoke (& $labReady) 'clock guard redirected the database and WAL'
            $s = Login-Sync $client $child $port
            $user = $s.User
            $roster = Node $user @('troop','chars')
            Assert-Smoke ($null -ne $roster -and $roster.Count -eq 1) 'only the implemented single starter was granted'
            Assert-Smoke ((Node $user @('troop','chars','1','charId')) -ceq 'char_002_amiya') 'starter identity'
            Assert-Smoke ((Node $user @('status','registerTs')) -eq $startTime -and (Node $user @('troop','chars','1','gainTime')) -eq $startTime) 'original timestamps survived repeated sync/restart'
            Assert-Smoke (((Node $user @('dungeon','stages','main_00-10','completeTimes')) -as [long]) -eq 0 -and ((Node $user @('openServerV3','fullOpen','remain')) -as [long]) -eq 0) 'fresh role did not start a resource window'
            if ($phase -eq 0) {
                $ap = Node $user @('status','ap')
                Assert-Smoke ($ap -gt 0 -and $ap -eq (Node $user @('status','maxAp'))) 'fresh role AP initialized'
                Assert-Smoke ((Node $user @('status','nickName')) -ceq '') 'real first sync awaits naming'
                $changed = Request $client $child $port 'user/bindNickName' @{ nickName=$nick } $s.Who
                Assert-Smoke ($changed['result'] -eq 0) 'write a temporary name to the owned role'
                $relogin = Login-Sync $client $child $port
                Assert-Smoke ((Node $relogin.User @('status','nickName')) -ceq $nick) 'second login did not recreate the character'
            } else {
                Assert-Smoke ((Node $user @('status','nickName')) -ceq $nick) 'owned role name survived restart and next-day sync'
            }
        } finally { Close-Owned $child $port }
    }
    [ordered]@{ passed=$true; release=$release; contentHash=$hash; httpRequests=7; gracefulRestarts=1; serverSha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant() } | ConvertTo-Json -Compress
} finally {
    $client.Dispose()
    $env:TEMP,$env:TMP,$env:TMPDIR = $originalTemp
}
