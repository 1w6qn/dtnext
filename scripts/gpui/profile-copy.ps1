#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$ReleaseId,
    [switch]$Maxed, [string]$FixtureSource, [string]$FixtureDestination
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $IsWindows -or $repo -notmatch '^[D-Zd-z]:[\\/]') { throw '仅支持非 C 盘 Windows 仓库。' }
$legacy = Join-Path $repo 'run/native-gui'
$next = Join-Path $repo 'run/native-gpui/service'
$mode = if ($Maxed) { 'maxed' } else { 'normal' }
function Assert-NoLink([string]$Path) {
    $here = [IO.Path]::GetFullPath($Path)
    while ($here) {
        if ((Test-Path -LiteralPath $here) -and ((Get-Item -LiteralPath $here -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw '存档路径包含重解析点，拒绝复制。'
        }
        $here = [IO.Path]::GetDirectoryName($here)
    }
}
if ($FixtureSource -or $FixtureDestination) {
    if (-not ($FixtureSource -and $FixtureDestination)) { throw '夹具模式需同时指定源和目标。' }
    $tmp = (Join-Path $repo 'tmp') + '\'
    $legacy = [IO.Path]::GetFullPath($FixtureSource)
    $next = [IO.Path]::GetFullPath($FixtureDestination)
    if (-not ($legacy.StartsWith($tmp,[StringComparison]::OrdinalIgnoreCase) -and
              $next.StartsWith($tmp,[StringComparison]::OrdinalIgnoreCase))) { throw '夹具模式仅允许仓库 tmp 内路径。' }
}
$source = Join-Path $legacy "$ReleaseId/$mode"
$parent = Join-Path $next $ReleaseId
$target = Join-Path $parent $mode
if ($source -eq $target) { throw '源和目标不能相同。' }
Assert-NoLink $source
Assert-NoLink $target
$name = 'Local\DoctorateNext.Desktop.' + [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($legacy.ToUpperInvariant())))
$lease = [Threading.Mutex]::new($false,$name)
$taken = $false
$staging = $null
$files = [Collections.Generic.List[object]]::new()
function Reserve-Tree([string]$Base,[string]$Dest) {
    foreach ($entry in Get-ChildItem -LiteralPath $Base -Force) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw '存档内容包含重解析点。' }
        if ($entry.Name -eq 'admin-token') { continue }
        $path = Join-Path $Dest $entry.Name
        if ($entry.PSIsContainer) {
            [IO.Directory]::CreateDirectory($path) | Out-Null
            Reserve-Tree $entry.FullName $path
        } else {
            $stream = [IO.File]::Open($entry.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
            $files.Add(@{ stream=$stream; path=$path })
        }
    }
}
try {
    try { $taken = $lease.WaitOne(0) } catch [Threading.AbandonedMutexException] { $taken = $true }
    if (-not $taken) { throw '旧桌面控制台仍在运行，请先正常退出它。' }
    if (-not [IO.Directory]::Exists((Join-Path $source 'state'))) { throw '该版本未发现对应的旧桌面存档。' }
    if (Test-Path -LiteralPath $target) { throw '该版本已有 GPUI 工作目录，未覆盖。' }
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    $staging = Join-Path $parent ('.profile-copy-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($staging) | Out-Null
    foreach ($name in @('state','accounts')) {
        $entry = Join-Path $source $name
        if (-not [IO.Directory]::Exists($entry)) { continue }
        Assert-NoLink $entry
        $dest = Join-Path $staging $name
        [IO.Directory]::CreateDirectory($dest) | Out-Null
        Reserve-Tree $entry $dest
    }
    foreach ($file in $files) {
        $out = [IO.File]::Open($file.path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $file.stream.CopyTo($out); $out.Flush($true) } finally { $out.Dispose() }
    }
    [IO.Directory]::Move($staging,$target)
    $staging = $null
    @{ release=$ReleaseId; profile=$mode; files=$files.Count; copied=$true } | ConvertTo-Json
} finally {
    foreach ($file in $files) { $file.stream.Dispose() }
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
