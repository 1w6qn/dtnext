#requires -Version 7.0
[CmdletBinding()]
param(
    [switch]$Auto,
    [ValidatePattern('^[0-9a-f]{64}$')][string]$ReleaseId,
    [ValidateSet('gpui','legacy')][string]$SourceKind,
    [switch]$InitializeEmpty,
    [switch]$Maxed,
    [string]$FixtureSource,
    [string]$FixtureDestination
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$PSStyle.OutputRendering = 'PlainText'
if ([bool]$Auto -eq [bool]$ReleaseId -or ($ReleaseId -and -not $SourceKind) -or
    ($Auto -and $SourceKind) -or ($InitializeEmpty -and -not $Auto)) {
    throw '请指定 -Auto，或用 -ReleaseId 和 -SourceKind 明确指定旧存档。'
}
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
. (Join-Path $PSScriptRoot '../lib/desktop/volume.ps1')
if (-not (Test-DesktopLocalVolume $repo)) { throw '仅支持 Windows 本机磁盘。' }
$legacy = Join-Path $repo 'run/native-gui'
$next = Join-Path $repo 'run/native-gpui/service'
$mode = if ($Maxed) { 'maxed' } else { 'normal' }
function Assert-NoLink([string]$Path) {
    $here = [IO.Path]::GetFullPath($Path)
    while ($here) {
        if ((Test-Path -LiteralPath $here) -and ((Get-Item -LiteralPath $here -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw '存档路径经过重解析点，拒绝迁移。'
        }
        $here = [IO.Path]::GetDirectoryName($here)
    }
}
if ($FixtureSource -or $FixtureDestination) {
    if (-not ($FixtureSource -and $FixtureDestination)) { throw '夹具模式须同时指定源和目标。' }
    $tmp = (Join-Path $repo 'tmp') + '\'
    $legacy = [IO.Path]::GetFullPath($FixtureSource)
    $next = [IO.Path]::GetFullPath($FixtureDestination)
    if (-not ($legacy.StartsWith($tmp,[StringComparison]::OrdinalIgnoreCase) -and
              $next.StartsWith($tmp,[StringComparison]::OrdinalIgnoreCase))) { throw '夹具模式仅允许仓库 tmp 内路径。' }
}
$parent = Join-Path $next 'shared'
$target = Join-Path $parent $mode
Assert-NoLink $legacy
Assert-NoLink $target
$name = 'Local\DoctorateNext.Desktop.' + [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($legacy.ToUpperInvariant())))
$lease = [Threading.Mutex]::new($false,$name)
$taken = $false
$staging = $null
$sourceLock = $null
$files = [Collections.Generic.List[object]]::new()

function Assert-Stopped {
    # The fixture roots above are both constrained under tmp; no real save is accessed.
    if (-not $FixtureSource -and (Get-Process -Name dtnext,Arknights -ErrorAction SilentlyContinue)) {
        throw '请退出游戏并停止所有 DTNext 服务，再迁移旧存档。未改动旧存档。'
    }
}

function Reserve-Tree([string]$Base,[string]$Dest) {
    foreach ($entry in Get-ChildItem -LiteralPath $Base -Force) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw '存档数据包含重解析点，拒绝迁移。' }
        if ($entry.Name -eq 'admin-token') { continue }
        $path = Join-Path $Dest $entry.Name
        if ($entry.PSIsContainer) {
            [IO.Directory]::CreateDirectory($path) | Out-Null
            Reserve-Tree $entry.FullName $path
        } else {
            # Allow concurrent readers but deny new writers or deletes through publication.
            $stream = [IO.File]::Open($entry.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
            $files.Add(@{ stream=$stream; path=$path })
        }
    }
}

function Find-Saves([string]$Root,[string]$Kind) {
    if (-not [IO.Directory]::Exists($Root)) { return }
    Assert-NoLink $Root
    foreach ($release in Get-ChildItem -LiteralPath $Root -Directory -Force) {
        if ($release.Name -cnotmatch '^[0-9a-f]{64}$') { continue }
        if ($ReleaseId -and ($release.Name -ne $ReleaseId -or $Kind -ne $SourceKind)) { continue }
        $work = Join-Path $release.FullName $mode
        $state = Join-Path $work 'state'
        $accounts = Join-Path $work "accounts/$($release.Name)"
        Assert-NoLink $work
        Assert-NoLink $state
        if ($Maxed) {
            Assert-NoLink $accounts
            if (-not [IO.Directory]::Exists($accounts)) { continue }
            if (-not (Get-ChildItem -LiteralPath $accounts -Force | Where-Object Name -ne 'admin-token' | Select-Object -First 1)) { continue }
        } else {
            if (-not [IO.Directory]::Exists($state)) { continue }
            if (-not (Get-ChildItem -LiteralPath $state -Force | Where-Object Name -ne 'admin-token' | Select-Object -First 1)) { continue }
        }
        [pscustomobject]@{ Release=$release.Name; Kind=$Kind; Work=$work; State=$state; Accounts=$accounts }
    }
}

try {
    try { $taken = $lease.WaitOne(0) } catch [Threading.AbandonedMutexException] { $taken = $true }
    if (-not $taken) { throw '请先退出旧版桌面控制台或等待另一个存档迁移结束。' }
    if (Test-Path -LiteralPath $target) {
        if ($InitializeEmpty -and [IO.Directory]::Exists($target)) { return }
        throw '这个共用存档槽已经存在，不会覆盖或合并。'
    }
    $candidates = @(Find-Saves $next 'gpui'; Find-Saves $legacy 'legacy')
    if ($candidates.Count -gt 1) {
        $commands = foreach ($item in $candidates) {
            $maxedArg = if ($Maxed) { ' -Maxed' } else { '' }
            "pwsh -File .\scripts\gpui\profile-copy.ps1 -SourceKind $($item.Kind) -ReleaseId $($item.Release)$maxedArg"
        }
        throw ("发现多个旧存档。请退出游戏、停服，在 GUI 的「本机服务」页选择要迁移的存档。也可在仓库 PowerShell 中只运行对应的一条命令；不会合并。" +
            [Environment]::NewLine + ($commands -join [Environment]::NewLine))
    }
    if (-not $candidates.Count -and -not $InitializeEmpty) { throw '未发现可迁移的旧存档。' }
    $source = $candidates | Select-Object -First 1
    if ($source) {
        Assert-Stopped
        $oldLock = Join-Path $source.Work 'launcher.lock'
        Assert-NoLink $oldLock
        if ([IO.File]::Exists($oldLock)) {
            $sourceLock = [IO.File]::Open($oldLock,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::None)
        }
    }
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    $staging = Join-Path $parent ('.profile-copy-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($staging) | Out-Null
    if ($source) {
        if ([IO.Directory]::Exists($source.State)) {
            $dest = Join-Path $staging 'state'
            [IO.Directory]::CreateDirectory($dest) | Out-Null
            Reserve-Tree $source.State $dest
        }
        if ($Maxed) {
            $dest = Join-Path $staging 'accounts'
            [IO.Directory]::CreateDirectory($dest) | Out-Null
            Reserve-Tree $source.Accounts $dest
        }
        foreach ($file in $files) {
            $out = [IO.File]::Open($file.path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            try { $file.stream.CopyTo($out); $out.Flush($true) } finally { $out.Dispose() }
        }
        Assert-Stopped
    }
    [IO.Directory]::Move($staging,$target)
    $staging = $null
    @{ release=$source.Release; kind=$source.Kind; profile=$mode; files=$files.Count; copied=[bool]$source } | ConvertTo-Json
} finally {
    foreach ($file in $files) { $file.stream.Dispose() }
    if ($sourceLock) { $sourceLock.Dispose() }
    if ($staging -and [IO.Directory]::Exists($staging)) {
        $resolved = (Resolve-Path -LiteralPath $staging).Path
        if ($resolved -eq $staging -and [IO.Path]::GetDirectoryName($resolved) -eq $parent -and
            [IO.Path]::GetFileName($resolved) -cmatch '^\.profile-copy-[0-9a-f]{32}$') {
            Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    if ($taken) { $lease.ReleaseMutex() }
    $lease.Dispose()
}
