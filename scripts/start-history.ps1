#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$GameDir, [string]$InstallStatePath, [string]$Package, [string]$ServerExe,
    [string]$AssetRoot, [string]$HistoryRoot, [string]$MainWorkDir,
    [switch]$DesktopLaunch, [int]$ServiceId, [int]$ManagePort, [string]$ServiceWork,
    [ValidateRange(5,180)][int]$StartupTimeoutSeconds = 45,
    [switch]$List, [string]$CheckActivity, [string]$EnterActivity, [string]$VerifyActivityService,
    [switch]$UseStartingRoster, [string]$ExpectedResourceVersion, [long]$ExpectedHistoryTime,
    [ValidatePattern('^[a-f0-9]{64}$')][string]$ExpectedContentHash,
    [ValidatePattern('^[a-f0-9]{64}$')][string]$ExpectedManifestSha256,
    [ValidatePattern('^[A-Za-z0-9_-]{1,96}$')][string]$Slot = 'default',
    [ValidateRange(0,366)][int]$Day, [switch]$Rewards
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lib/ClientLaunch.psm1') -Scope Local
$repo = Split-Path -Parent $PSScriptRoot
if (-not ($List -or $CheckActivity -or $EnterActivity -or $VerifyActivityService)) {
    $gpui = @{ History = $true }
    foreach ($key in @('GameDir','InstallStatePath','Package','ServerExe','AssetRoot','HistoryRoot','MainWorkDir','StartupTimeoutSeconds')) {
        if ($PSBoundParameters.ContainsKey($key)) { $gpui[$key] = $PSBoundParameters[$key] }
    }
    & (Join-Path $PSScriptRoot 'start-gpui.ps1') @gpui
    exit $LASTEXITCODE
}
if (-not $AssetRoot) { $AssetRoot = Join-Path $repo 'data/resource-cache/resource-history' }
if (-not $HistoryRoot) { $HistoryRoot = Join-Path $repo 'run/activity-history' }
if (-not $MainWorkDir -and -not $DesktopLaunch) { $MainWorkDir = Join-Path $repo 'run/client-service' }
$AssetRoot = [IO.Path]::GetFullPath($AssetRoot)
$HistoryRoot = [IO.Path]::GetFullPath($HistoryRoot)
if (-not $ServerExe) {
    $ServerExe = @((Join-Path $repo 'target/client-service-build/debug/dtnext.exe'),
                  (Join-Path $repo 'target/debug/dtnext.exe')) |
        Where-Object { [IO.File]::Exists($_) } | Select-Object -First 1
}
if (-not $ServerExe) { throw '找不到 dtnext.exe，请先构建 dtnext-bin。' }
$ServerExe = (Resolve-Path -LiteralPath $ServerExe).Path
if (-not $Package) {
    $releaseRoot = Join-Path $repo 'data/resources'
    $pointer = Join-Path $releaseRoot 'current.json'
    if ([IO.File]::Exists($pointer)) {
        $release = ([IO.File]::ReadAllText($pointer) | ConvertFrom-Json).release
        if ($release -cnotmatch '^[0-9a-f]{64}$') { throw '发布 ID 无效；可用 -Package 指定内容包。' }
        $folder = Join-Path $releaseRoot "releases/$release"
        $manifest = Join-Path $folder 'release.json'
        if ((Get-FileHash -LiteralPath $manifest).Hash -ne $release) { throw '发布描述摘要不匹配。' }
        $relative = ([IO.File]::ReadAllText($manifest) | ConvertFrom-Json).package
        if ($relative -cmatch '^pkg/[0-9a-f]{64}$') { $Package = Join-Path $folder $relative }
    }
    if (-not $Package) {
        $Package = Get-ChildItem -LiteralPath (Join-Path $repo 'data/pkg') -Directory -ErrorAction SilentlyContinue |
            Where-Object { [IO.File]::Exists((Join-Path $_.FullName 'manifest.json')) } |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
}
if (-not $Package) { throw '找不到内容包，请先准备资源或用 -Package 指定内容包。' }
$Package = (Resolve-Path -LiteralPath $Package).Path

function Start-HistoryProcess([string[]]$Command, [switch]$Service) {
    $info = [Diagnostics.ProcessStartInfo]::new($ServerExe)
    $info.WorkingDirectory = $repo
    $info.UseShellExecute = $false
    $info.CreateNoWindow = -not $Service
    $info.RedirectStandardInput = [bool]$Service
    $info.RedirectStandardOutput = -not $Service -or [bool]($EnterActivity -or $VerifyActivityService)
    $info.RedirectStandardError = -not $Service
    if (-not $Service) {
        $info.StandardOutputEncoding = [Text.Encoding]::UTF8
        $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    }
    foreach ($arg in $Command) { $info.ArgumentList.Add($arg) }
    [Diagnostics.Process]::Start($info)
}

function Invoke-HistoryQuery([string[]]$Command) {
    $child = Start-HistoryProcess $Command
    try {
        $out = $child.StandardOutput.ReadToEndAsync()
        $err = $child.StandardError.ReadToEndAsync()
        $until = [DateTime]::UtcNow.AddMinutes(3)
        while (-not $child.WaitForExit(80)) {
            if ([DateTime]::UtcNow -ge $until) {
                $child.Kill()
                throw '历史活动检查超时；未启动服务。'
            }
        }
        if ($child.ExitCode -ne 0) { throw $err.GetAwaiter().GetResult().Trim() }
        $out.GetAwaiter().GetResult() | ConvertFrom-Json -AsHashtable
    } finally { $child.Dispose() }
}

function Get-HistoryCheck([string]$Id, [string]$Name, [int]$AtDay, [bool]$InRewards) {
    if ($Id -cnotmatch '^[A-Za-z0-9_-]{1,96}$' -or $Name -cnotmatch '^[A-Za-z0-9_-]{1,96}$') {
        throw '活动 ID 或槽名无效。'
    }
    if ($InRewards -and $AtDay) { throw '只可选择漫游日或领奖期之一。' }
    $cmd = @('--package', $Package, '--history-activity', $Id, '--history-assets', 'windows',
             '--history-asset-root', $AssetRoot, '--history-root', $HistoryRoot, '--history-slot', $Name, '--history-check')
    if ($EnterActivity -or $VerifyActivityService) { $cmd += '--history-cache-only' }
    if ($InRewards) { $cmd += '--history-rewards' }
    if ($AtDay) { $cmd += @('--history-day', [string]$AtDay) }
    Invoke-HistoryQuery $cmd
}

$catalogArgs = @('--package', $Package, '--history-list', '--history-list-json')
if ($List) {
    Invoke-HistoryQuery $catalogArgs | ConvertTo-Json -Depth 8
    return
}
if ($CheckActivity) {
    Get-HistoryCheck $CheckActivity $Slot $Day ([bool]$Rewards) | ConvertTo-Json -Depth 8
    return
}

if (-not $IsWindows) { throw '历史活动图形启动器仅支持 Windows。' }
if (-not $VerifyActivityService) {
if (-not $InstallStatePath) { $InstallStatePath = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json' }
$InstallStatePath = (Resolve-Path -LiteralPath $InstallStatePath).Path
$install = [IO.File]::ReadAllText($InstallStatePath) | ConvertFrom-Json
if (-not $GameDir) { $GameDir = $install.gameDir }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
if ($GameDir -ne (Resolve-Path -LiteralPath $install.gameDir).Path) { throw '游戏目录和桥安装状态不匹配。' }
}

function Assert-Client($Plan) {
    # PE ProductVersion 是 Unity 版本。仅识别已知 PC PlayerSettings 布局，未知布局拒绝猜测。
    $path = Join-Path $GameDir 'Arknights_Data/globalgamemanagers'
    if ((Get-Item -LiteralPath $path).Length -gt 16MB) { throw '无法识别客户端版本。' }
    $raw = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($path))
    $versions = @([regex]::Matches($raw,
        '\x01\x00\x01\x01\x01\x00\x00\x00(?<len>[\x05-\x10])\x00\x00\x00(?<ver>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00') |
        Where-Object { $_.Groups['ver'].Length -eq [int][char]$_.Groups['len'].Value } |
        ForEach-Object { $_.Groups['ver'].Value } | Sort-Object -Unique)
    if ($versions.Count -ne 1) { throw '无法从此客户端识别唯一版本；未切换。' }
    if ($versions[0] -cne $Plan.assets.clientVersion) {
        throw "此期需要客户端 $($Plan.assets.clientVersion)，当前为 $($versions[0])。不会自动更新或降级。"
    }
}

function Get-MainTroop {
    if ($DesktopLaunch -and -not $MainWorkDir) {
        if (-not $ServiceWork -or -not $ManagePort -or -not $ServiceId) {
            throw '请从本窗口启动所选存档的本机服务，或选择初始干员。'
        }
        . (Join-Path $PSScriptRoot 'lib/desktop/management.ps1')
        $session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
        try { return (Invoke-DesktopManageRequest $session 'players/1/partitions/troop').json }
        finally { $session.Client.Dispose() }
    }
    $launch = [IO.File]::ReadAllText((Join-Path $MainWorkDir 'launch.state.json')) | ConvertFrom-Json
    $base = [uri]$launch.manageUrl
    if ($launch.authMode -ne 'single' -or $base.Scheme -ne 'http' -or $base.Host -ne '127.0.0.1' -or
        $base.UserInfo -or $base.PathAndQuery -ne '/' -or $base.Fragment) { throw '常规本机服务不可用。' }
    $owner = Get-Process -Id ([int]$launch.serverPid)
    try {
        if ($owner.Path -ne $launch.serverExe -or $owner.StartTime.ToUniversalTime().Ticks -ne [long]$launch.serverStartUtcTicks -or
            -not (Get-NetTCPConnection -State Listen -LocalAddress 127.0.0.1 -LocalPort $base.Port -OwningProcess $owner.Id -ErrorAction SilentlyContinue)) {
            throw '没有找到原常规私服的监听进程。'
        }
        $token = [IO.File]::ReadAllText((Join-Path $MainWorkDir 'state/admin-token')).Trim()
        $url = [uri]::new($base, '/admin/v1/players/1/partitions/troop')
        $reply = Invoke-RestMethod -Uri $url -Headers @{ Authorization = "Bearer $token" } -TimeoutSec 3 -NoProxy -MaximumRedirection 0
        if (-not $reply.ok) { throw '未读取到主档拥有干员。' }
        $reply.data.json
    } finally { $owner.Dispose() }
}

function Get-MainRoster {
    $troop = Get-MainTroop
    if ($null -eq $troop.chars) { throw '未读取到主档拥有干员。' }
    foreach ($char in $troop.chars.PSObject.Properties.Value) {
        if ($char.charId -cmatch '^char_[a-zA-Z0-9_]{1,99}$') { [string]$char.charId }
    }
}

function Stop-RoamServer($Process) {
    try {
        if (-not $Process.HasExited) {
            $Process.StandardInput.Close()
            if (-not $Process.WaitForExit(30000)) { throw '漫游服务还在保存；没有强制结束进程。' }
        }
        if ($Process.ExitCode -ne 0) { throw "漫游服务退出码：$($Process.ExitCode)，请检查控制台。" }
    } finally { $Process.Dispose() }
}

function Restore-Client($Launch) {
    $switch = $Launch.Switch
    if (-not $switch.configChanged) { return }
    Restore-ClientPluginConfig $switch.pluginConfigPath $switch.pluginConfigSha256 $switch.originalPluginSha256 $switch.configBackup
}

function Start-Roam($Plan, [string[]]$Roster, [switch]$VerifyOnly) {
    if (-not $VerifyOnly) {
        Assert-Client $Plan
        if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先正常退出游戏。' }
    }
    $reserve = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $reserve.Start()
    try { $port = $reserve.LocalEndpoint.Port } finally { $reserve.Stop() }
    $cmd = @('--package', $Package, '--history-activity', [string]$Plan.activity, '--history-assets', 'windows',
        '--history-asset-root', $AssetRoot, '--history-root', $HistoryRoot, '--history-slot', [string]$Plan.slot,
        '--history-at', [string]$Plan.time, '--history-resource-version', [string]$Plan.assets.resVersion,
        '--listen', "127.0.0.1:$port", '--history-parent-stdin')
    if ($ExpectedContentHash) { $cmd += @('--history-content-hash', $ExpectedContentHash) }
    if ($ExpectedManifestSha256) { $cmd += @('--history-manifest-sha256', $ExpectedManifestSha256) }
    $rosterFile = $null
    $child = $null
    try {
        if ($null -eq $Plan.savedTime -and $Roster.Count) {
            $rosterFile = [IO.Path]::GetTempFileName()
            $ids = @($Roster | Sort-Object -Unique)
            [IO.File]::WriteAllText($rosterFile, (ConvertTo-Json -InputObject $ids -Compress))
            $cmd += @('--history-roster', $rosterFile)
        }
        $child = Start-HistoryProcess $cmd -Service
        if ($EnterActivity -or $VerifyActivityService) {
            $null = $child.StandardOutput.BaseStream.CopyToAsync([Console]::OpenStandardError())
        }
        $base = "http://127.0.0.1:$port"
        $until = [DateTime]::UtcNow.AddSeconds($StartupTimeoutSeconds)
        do {
            if ($child.HasExited) { throw "漫游服务启动失败（退出码 $($child.ExitCode)），请检查控制台。" }
            try {
                $time = Invoke-RestMethod "$base/general/v1/server_time" -TimeoutSec 1 -NoProxy -MaximumRedirection 0
                $version = Invoke-RestMethod "$base/config/prod/official/Windows/version" -TimeoutSec 1 -NoProxy -MaximumRedirection 0
                $ready = $time.status -eq 0 -and $time.data.serverTime -eq $Plan.time -and
                    $version.clientVersion -ceq $Plan.assets.clientVersion -and $version.resVersion -ceq $Plan.assets.resVersion
            } catch { $ready = $false }
            if (-not $ready) { Start-Sleep -Milliseconds 180 }
        } until ($ready -or [DateTime]::UtcNow -ge $until)
        if (-not $ready -or $child.HasExited) { throw '漫游未通过时钟和资源版本检查。' }
        if (-not (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort $port -State Listen -OwningProcess $child.Id -ErrorAction SilentlyContinue)) {
            throw '漫游服务未拥有对应监听端口。'
        }
        if ($VerifyOnly) {
            $service = $child
            $child = $null
            Stop-RoamServer $service
            return [ordered]@{activity=$Plan.activity;slot=$Plan.slot;time=$Plan.time;savedTime=$Plan.savedTime;verifiedService=$true;assets=$Plan.assets}
        }
        Assert-Client $Plan
        $launchArgs = @{
            Mode = 'Private'; HistoryResources = $true; PassThru = $true; GameDir = $GameDir
            InstallStatePath = $InstallStatePath; Port = $port; WorkDir = (Join-Path $HistoryRoot 'launcher')
        }
        $launch = & (Join-Path $PSScriptRoot 'start-client.ps1') @launchArgs
        $session = [pscustomobject]@{ Server = $child; Launch = $launch }
        $child = $null
        $session
    } finally {
        if ($rosterFile) { [IO.File]::Delete($rosterFile) }
        if ($child) { try { Stop-RoamServer $child } catch { Write-Warning $_.Exception.Message } }
    }
}

$mutex = [Threading.Mutex]::new($false, 'Local\DoctorateNext.HistoryLauncher')
if ($EnterActivity -or $VerifyActivityService) {
    $taken = $false
    try {
        try { $taken = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $taken = $true }
        if (-not $taken) { throw '历史活动已经在另一个窗口运行。' }
        $id = if ($VerifyActivityService) { $VerifyActivityService } else { $EnterActivity }
        $plan = Get-HistoryCheck $id $Slot $Day ([bool]$Rewards)
        if (($ExpectedContentHash -and $ExpectedContentHash -cne $plan.contentHash) -or
            ($ExpectedManifestSha256 -and $ExpectedManifestSha256 -cne $plan.assets.manifestSha256)) {
            throw '本地内容包或资源清单已变化，请重新检查。'
        }
        if ($VerifyActivityService) {
            $testBase = (Join-Path $repo 'tmp') + [IO.Path]::DirectorySeparatorChar
            if (-not $HistoryRoot.StartsWith($testBase,[StringComparison]::OrdinalIgnoreCase)) {
                throw '仅允许在仓库 tmp 下的隔离漫游槽验证服务。'
            }
            Start-Roam $plan @() -VerifyOnly | ConvertTo-Json -Depth 8
            return
        }
        if ($ExpectedResourceVersion -cne $plan.assets.resVersion -or $ExpectedHistoryTime -ne $plan.time) {
            throw '本地资源版本或槽位时间已变化，请重新检查。'
        }
        $roster = @()
        if ($null -eq $plan.savedTime -and -not $UseStartingRoster) {
            $roster = @(Get-MainRoster)
            if (-not $roster.Count) { throw '未读到本机主档阵容；请明确选择初始阵容。' }
        }
        $session = Start-Roam $plan $roster
        try {
            [Console]::Error.WriteLine('历史活动正在运行，正常退出游戏后将自动停服并还原连接。')
            $session.Launch.Game.WaitForExit()
            while (Get-Process Arknights -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 500 }
        } finally {
            try { Stop-RoamServer $session.Server }
            finally {
                try { Restore-Client $session.Launch } finally { $session.Launch.Game.Dispose() }
            }
        }
        [ordered]@{activity=$plan.activity;slot=$plan.slot;time=$plan.time;restored=$true} | ConvertTo-Json
        return
    } finally {
        if ($taken) { $mutex.ReleaseMutex() }
        $mutex.Dispose()
    }
}
