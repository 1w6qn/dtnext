# Preview project caches by default; add -Apply to delete them.
# Does not delete compiled programs, toolchains, downloads, logs, or game data.
[CmdletBinding(SupportsShouldProcess = $true)]
param([switch]$Apply)

$ErrorActionPreference = 'Stop'
$projectRoot = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path.TrimEnd('\')
$rootPrefix = $projectRoot + '\'
$cacheNames = @('incremental', '__pycache__', '.pytest_cache', '.mypy_cache', '.ruff_cache')
$selected = [Collections.Generic.List[object]]::new()

function Assert-ProjectPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if (-not $full.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing a path outside the project: $full"
    }
    $cursor = Get-Item -LiteralPath $full -Force
    while ($cursor.FullName -ne $projectRoot) {
        if (($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Refusing a link or junction: $full"
        }
        $cursor = Get-Item -LiteralPath (Split-Path -Parent $cursor.FullName) -Force
    }
}

function Get-CacheFiles([string]$Path) {
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($Path)
    while ($pending.Count -gt 0) {
        foreach ($item in Get-ChildItem -LiteralPath $pending.Pop() -Force) {
            if ($item.Name -eq '.git') {
                throw "Refusing a cache containing Git metadata: $($item.FullName)"
            }
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing cache content containing a link: $($item.FullName)"
            }
            if ($item.PSIsContainer) { $pending.Push($item.FullName) }
            else { $item }
        }
    }
}

# Protect tracked files in the main project and any nested worktree/repository.
$protected = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
function Protect-GitFiles([string]$Repository) {
    $gitRoot = & git -C $Repository rev-parse --show-toplevel
    if ($LASTEXITCODE -ne 0 -or [IO.Path]::GetFullPath([string]$gitRoot).TrimEnd('\') -ne $Repository) {
        throw "Cannot verify the Git project root: $Repository"
    }
    $trackedFiles = @(& git -C $Repository -c core.quotepath=false ls-files --cached)
    if ($LASTEXITCODE -ne 0) { throw "Cannot read tracked files: $Repository" }
    foreach ($file in $trackedFiles) {
        $path = [IO.Path]::GetFullPath((Join-Path $Repository $file))
        while ($path.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            [void]$protected.Add($path)
            $path = Split-Path -Parent $path
        }
    }
}
Protect-GitFiles $projectRoot

# Discover cache directories without following links. Leave local Rust installs alone.
$pending = [Collections.Generic.Stack[string]]::new()
foreach ($name in @('target', 'tmp', 'tools')) {
    $path = Join-Path $projectRoot $name
    if (Test-Path -LiteralPath $path -PathType Container) {
        Assert-ProjectPath $path
        if (Test-Path -LiteralPath (Join-Path $path '.git')) { Protect-GitFiles $path }
        $pending.Push($path)
    }
}
while ($pending.Count -gt 0) {
    foreach ($dir in Get-ChildItem -LiteralPath $pending.Pop() -Directory -Force) {
        if (($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { continue }
        if ($dir.Name -in @('.git', '.agents', '.codex', '.aws', 'node_modules')) { continue }
        if ($dir.FullName -eq (Join-Path $projectRoot 'tmp\rust')) { continue }
        $isRepository = Test-Path -LiteralPath (Join-Path $dir.FullName '.git')
        if ($isRepository) { Protect-GitFiles $dir.FullName }
        $isCache = $dir.Name -in $cacheNames -and -not $isRepository
        if ($dir.Name -eq 'incremental' -and $dir.Parent.Name -notin @('debug', 'release')) {
            $isCache = $false
        }
        if (-not $isCache) { $pending.Push($dir.FullName); continue }
        Assert-ProjectPath $dir.FullName
        if ($protected.Contains($dir.FullName)) {
            Write-Warning "Keeping cache directory containing tracked files: $($dir.FullName)"
            continue
        }
        $stats = Get-CacheFiles $dir.FullName | Measure-Object -Property Length -Sum
        $selected.Add([pscustomobject]@{
            Path = $dir.FullName
            Directory = $true
            Kind = $(if ($dir.Name -eq 'incremental') { 'Rust incremental' } else { 'Python cache' })
            Files = $stats.Count
            Bytes = [long]$stats.Sum
        })
    }
}

# GCC leaves randomly named ccXXXXXX files in the project-local temporary folder.
$tempPath = Join-Path $projectRoot 'tmp\temp'
if (Test-Path -LiteralPath $tempPath -PathType Container) {
    Assert-ProjectPath $tempPath
    foreach ($file in Get-ChildItem -LiteralPath $tempPath -File -Force) {
        if ($file.Name -cnotmatch '^cc[A-Za-z0-9]{6}$') { continue }
        if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { continue }
        if ($protected.Contains($file.FullName)) { continue }
        $selected.Add([pscustomobject]@{
            Path = $file.FullName; Directory = $false; Kind = 'Compiler temporary'
            Files = 1; Bytes = $file.Length
        })
    }
}

if ($selected.Count -eq 0) { Write-Host 'No matching caches found.'; return }
$totalFiles = ($selected | Measure-Object -Property Files -Sum).Sum
$totalBytes = ($selected | Measure-Object -Property Bytes -Sum).Sum
$selected | Group-Object Kind | ForEach-Object {
    [pscustomobject]@{
        Type = $_.Name
        Paths = $_.Count
        Files = ($_.Group | Measure-Object -Property Files -Sum).Sum
        GB = [math]::Round(($_.Group | Measure-Object -Property Bytes -Sum).Sum / 1e9, 2)
    }
} | Format-Table -AutoSize | Out-Host
Write-Host ('Total: {0:N0} files, {1:N2} GB ({2:N2} GiB).' -f $totalFiles, ($totalBytes / 1e9), ($totalBytes / 1GB))
Write-Host 'Largest cache paths:'
$selected | Sort-Object Bytes -Descending | Select-Object -First 8 `
    @{Name = 'GB'; Expression = { [math]::Round($_.Bytes / 1e9, 2) }}, Path |
    Format-Table -AutoSize -Wrap | Out-Host
if (-not $Apply) {
    Write-Host 'Preview only. Run again with -Apply to delete these generated caches.'
    return
}

$activeBuilds = @(Get-Process -ErrorAction Stop | Where-Object {
    $_.ProcessName -match '^(cargo|rustc|gcc|g\+\+|cc1|cc1plus|collect2|ld|lto-wrapper|lto1)$'
})
if ($activeBuilds.Count -gt 0) {
    throw ('Stop active builds before cleaning: ' + (($activeBuilds | ForEach-Object ProcessName) -join ', '))
}

$freeBefore = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($projectRoot)).AvailableFreeSpace
$removed = 0
$failed = 0
foreach ($entry in $selected) {
    if (-not (Test-Path -LiteralPath $entry.Path)) { continue }
    Assert-ProjectPath $entry.Path
    if (-not $PSCmdlet.ShouldProcess($entry.Path, 'Delete generated cache')) { continue }
    try {
        if ($entry.Directory) {
            # Recheck descendants before recursive deletion, including empty links.
            Get-CacheFiles $entry.Path | Out-Null
            Remove-Item -LiteralPath $entry.Path -Recurse -Force -ErrorAction Stop
        } else {
            Remove-Item -LiteralPath $entry.Path -Force -ErrorAction Stop
        }
        $removed++
        Write-Verbose "Removed $($entry.Path)"
    } catch {
        $failed++
        Write-Warning "Could not clean $($entry.Path): $($_.Exception.Message)"
    }
}
$remaining = @($selected | Where-Object { Test-Path -LiteralPath $_.Path }).Count
$freeAfter = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($projectRoot)).AvailableFreeSpace
Write-Host ('Removed paths: {0}; remaining paths: {1}; errors: {2}.' -f $removed, $remaining, $failed)
Write-Host ('Disk free-space change: {0:N2} GB.' -f (($freeAfter - $freeBefore) / 1e9))
if ($remaining -gt 0 -and -not $WhatIfPreference) {
    throw 'Some cache paths remain. See warnings above; close any process using these files and retry.'
}
