# Preview only the audited, frozen tmp cleanup plan. Add -Apply to delete it.
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [switch]$Apply,
    [string]$PlanPath
)

$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..')).TrimEnd('\')
if ([string]::IsNullOrWhiteSpace($PlanPath)) {
    $PlanPath = Join-Path $projectRoot 'run\tmp-cleanup-plan-f05aa34dcc1340da836fea2152a5d1cb.json'
}
$tmpRoot = Join-Path $projectRoot 'tmp'
$tmpPrefix = $tmpRoot + '\'
if (-not (Test-Path -LiteralPath $PlanPath -PathType Leaf)) {
    throw "Cleanup plan is missing: $PlanPath. Restore the audited plan; this script does not create a replacement."
}
$plan = Get-Content -LiteralPath $PlanPath -Raw -Encoding UTF8 | ConvertFrom-Json
if (-not $plan.Root -or -not $plan.TmpRoot -or
    [IO.Path]::GetFullPath([string]$plan.Root).TrimEnd('\') -ne $projectRoot -or
    [IO.Path]::GetFullPath([string]$plan.TmpRoot).TrimEnd('\') -ne $tmpRoot) {
    throw 'Cleanup plan Root/TmpRoot does not match this project and its exact tmp directory.'
}
if (-not $plan.Selected -or -not $plan.KeepNames) { throw 'Cleanup plan has no selections or preservation list.' }

$keepNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($name in $plan.KeepNames) {
    if (-not $name -or $name -in @('.', '..') -or $name -match '[\\/]') { throw 'Invalid KeepNames entry in cleanup plan.' }
    [void]$keepNames.Add([string]$name)
}
$entries = [Collections.Generic.List[object]]::new()
$seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($entry in $plan.Selected) {
    if (-not $entry.Path -or -not [IO.Path]::IsPathRooted([string]$entry.Path) -or $entry.Directory -isnot [bool]) {
        throw 'Every frozen selection must have an absolute Path and Boolean Directory value.'
    }
    $path = [IO.Path]::GetFullPath([string]$entry.Path).TrimEnd('\')
    if (-not $path.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase) -or -not $seen.Add($path)) {
        throw "Invalid, duplicate, or out-of-tmp selection: $path"
    }
    $entries.Add([pscustomobject]@{ Path = $path; Directory = $entry.Directory; Name = ($path.Substring($tmpPrefix.Length) -split '\\')[0] })
}
foreach ($entry in $entries) {
    $parent = Split-Path -Parent $entry.Path
    while ($parent.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        if ($seen.Contains($parent)) { throw "Overlapping frozen selections: $($entry.Path)" }
        $parent = Split-Path -Parent $parent
    }
}

$gitExe = (Get-Command git -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
$protected = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$readRepositories = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
function Read-Git([string]$Repository, [string]$Arguments) {
    # Redirect UTF-8 directly so Windows PowerShell does not misdecode tracked paths.
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $gitExe
    $start.Arguments = '-C "' + $Repository + '" ' + $Arguments
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = New-Object Text.UTF8Encoding($false)
    foreach ($variable in @('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR')) { $start.EnvironmentVariables.Remove($variable) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $errorOutput = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "Cannot inspect Git repository $Repository : $($errorOutput.Result.Trim())" }
        return $output.Result
    } finally { $process.Dispose() }
}
function Protect-GitFiles([string]$Repository) {
    if ($readRepositories.Contains($Repository)) { return }
    $actual = [IO.Path]::GetFullPath((Read-Git $Repository 'rev-parse --show-toplevel').Trim()).TrimEnd('\')
    if ($actual -ne $Repository) { throw "Cannot verify Git repository root: $Repository" }
    foreach ($file in ((Read-Git $Repository 'ls-files --cached -z') -split "`0")) {
        if (-not $file) { continue }
        $path = [IO.Path]::GetFullPath((Join-Path $Repository $file))
        while ($path.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            [void]$protected.Add($path)
            $path = Split-Path -Parent $path
        }
    }
    [void]$readRepositories.Add($Repository)
}
function Assert-Ancestry([string]$Path) {
    $cursor = Get-Item -LiteralPath $Path -Force
    while ($cursor) {
        if (($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Link/junction in ancestry: $($cursor.FullName)" }
        if ($cursor.Name -eq '.git') { throw "Git metadata path: $Path" }
        if ($cursor.PSIsContainer -and ($cursor.FullName -eq $projectRoot -or $cursor.FullName.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase) -or $cursor.FullName -eq $tmpRoot)) {
            $marker = Join-Path $cursor.FullName '.git'
            if (Test-Path -LiteralPath $marker) {
                if ($cursor.FullName -eq $Path) { throw "Repository root must be preserved: $Path" }
                Protect-GitFiles $cursor.FullName
            }
        }
        $parent = Split-Path -Parent $cursor.FullName
        if (-not $parent -or $parent -eq $cursor.FullName) { break }
        $cursor = Get-Item -LiteralPath $parent -Force
    }
}
function Get-ActiveProtection {
    $processes = @(Get-CimInstance Win32_Process -ErrorAction Stop)
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $all = $false
    $end = '(?=[\\\s"'';,\)\]}]|$)'
    $prefix = '(?:' + [regex]::Escape($tmpPrefix) + '|(?<![A-Za-z0-9_\\])(?:\.\\)?tmp\\)'
    $rootPattern = '(?:' + [regex]::Escape($tmpRoot) + '|(?<![A-Za-z0-9_\\])(?:\.\\)?tmp)(?=[\s"'';,\)\]}]|$)'
    $topNames = @($entries | ForEach-Object Name | Sort-Object -Unique)
    foreach ($process in $processes) {
        if ($process.ProcessId -eq $PID) { continue }
        if (-not $process.CommandLine) { continue }
        $command = $process.CommandLine.Replace('/', '\')
        if ($command -match $rootPattern) { $all = $true }
        foreach ($name in $topNames) {
            if ($command -match ($prefix + [regex]::Escape($name) + $end)) { [void]$names.Add($name) }
        }
    }
    return [pscustomobject]@{ All = $all; Names = $names }
}
function Measure-Selection($Entry, $Active) {
    if ($keepNames.Contains($Entry.Name)) { throw 'Plan KeepNames protection' }
    if ($Active.All -or $Active.Names.Contains($Entry.Name)) { throw 'Running process references this tmp branch' }
    Assert-Ancestry $Entry.Path
    $item = Get-Item -LiteralPath $Entry.Path -Force
    if ([bool]$item.PSIsContainer -ne $Entry.Directory) { throw 'File/directory type changed since the audited plan' }
    if ($protected.Contains($Entry.Path)) { throw 'Contains currently Git-tracked content' }
    [long]$files = 0
    [long]$bytes = 0
    if (-not $Entry.Directory) { $files = 1; $bytes = $item.Length }
    else {
        $pending = [Collections.Generic.Stack[string]]::new()
        $pending.Push($Entry.Path)
        while ($pending.Count -gt 0) {
            foreach ($child in Get-ChildItem -LiteralPath $pending.Pop() -Force) {
                if ($child.Name -eq '.git') { throw 'Contains a nested Git repository/worktree' }
                if (($child.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Contains a link/junction' }
                if ($child.PSIsContainer) { $pending.Push($child.FullName) }
                else { $files++; $bytes += $child.Length }
            }
        }
    }
    return [pscustomobject]@{ Path = $Entry.Path; Directory = $Entry.Directory; Name = $Entry.Name; Files = $files; Bytes = $bytes }
}
function Get-CurrentSelection {
    $protected.Clear()
    $readRepositories.Clear()
    Protect-GitFiles $projectRoot
    $active = Get-ActiveProtection
    $valid = [Collections.Generic.List[object]]::new()
    $kept = [Collections.Generic.List[object]]::new()
    $missing = 0
    foreach ($entry in $entries) {
        if (-not (Test-Path -LiteralPath $entry.Path)) { $missing++; continue }
        try { $valid.Add((Measure-Selection $entry $active)) }
        catch {
            $kept.Add([pscustomobject]@{ Path = $entry.Path; Reason = $_.Exception.Message })
            Write-Verbose "Keeping $($entry.Path): $($_.Exception.Message)"
        }
    }
    return [pscustomobject]@{ Valid = $valid; Kept = $kept; Missing = $missing; Active = $active }
}

$state = Get-CurrentSelection
$currentBytes = ($state.Valid | Measure-Object -Property Bytes -Sum).Sum
$currentFiles = ($state.Valid | Measure-Object -Property Files -Sum).Sum
Write-Host ('Frozen plan: {0} paths; currently eligible: {1}; preserved/rejected: {2}; missing: {3}.' -f $entries.Count, $state.Valid.Count, $state.Kept.Count, $state.Missing)
Write-Host ('Current eligible size: {0:N0} files, {1:N2} GB ({2:N2} GiB).' -f $currentFiles, ($currentBytes / 1e9), ($currentBytes / 1GB))
if ($state.Kept.Count) { $state.Kept | Group-Object Reason | Select-Object Count, Name | Format-Table -Wrap -AutoSize | Out-Host }
Write-Host 'Largest eligible paths (at most 8):'
$state.Valid | Sort-Object Bytes -Descending | Select-Object -First 8 @{Name = 'GB'; Expression = { [math]::Round($_.Bytes / 1e9, 2) }}, Path | Format-Table -AutoSize -Wrap | Out-Host
if (-not $Apply) { Write-Host 'Preview only. Add -Apply to delete the validated frozen selections; -Apply -WhatIf remains a preview.'; return }

# Refresh indexes, process references, sizes, types, and links after the preview.
$state = Get-CurrentSelection
if (-not $state.Valid.Count) { Write-Host 'No eligible planned paths to delete.'; return }
$builds = @(Get-Process -ErrorAction Stop | Where-Object { $_.ProcessName -match '^(cargo|rustc|gcc|g\+\+|cc|cc1|cc1plus|collect2|ld|lld|lld-link|ld\.lld|link|cl|clang|clang\+\+|clang-cl|lto-wrapper|lto1|msbuild|ninja)$' })
if ($builds.Count) { throw ('Stop active compiler/build processes before cleanup: ' + (($builds.ProcessName | Sort-Object -Unique) -join ', ')) }
$freeBefore = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($projectRoot)).AvailableFreeSpace
$removed = 0
$failed = 0
$changed = 0
if ($PSCmdlet.ShouldProcess($tmpRoot, ('Delete {0} validated paths from the frozen cleanup plan' -f $state.Valid.Count))) {
    foreach ($entry in $state.Valid) {
        if (-not (Test-Path -LiteralPath $entry.Path)) { continue }
        try { $null = Measure-Selection $entry $state.Active }
        catch { $changed++; Write-Warning "Keeping changed/protected path $($entry.Path): $($_.Exception.Message)"; continue }
        try {
            if ($entry.Directory) { Remove-Item -LiteralPath $entry.Path -Recurse -Force -Confirm:$false -ErrorAction Stop }
            else { Remove-Item -LiteralPath $entry.Path -Force -Confirm:$false -ErrorAction Stop }
            if (Test-Path -LiteralPath $entry.Path) { throw 'Path still exists after Remove-Item.' }
            $removed++
            Write-Verbose "Removed $($entry.Path)"
        } catch { $failed++; Write-Warning "Could not remove $($entry.Path): $($_.Exception.Message)" }
    }
}
$remaining = @($entries | Where-Object { Test-Path -LiteralPath $_.Path }).Count
$freeAfter = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($projectRoot)).AvailableFreeSpace
Write-Host ('Removed: {0}; remaining planned paths: {1}; preserved/rejected: {2}; changed during cleanup: {3}; deletion errors: {4}.' -f $removed, $remaining, $state.Kept.Count, $changed, $failed)
Write-Host ('Disk free-space change: {0:N2} GB.' -f (($freeAfter - $freeBefore) / 1e9))
if ($failed -gt 0 -and -not $WhatIfPreference) { throw 'Some planned deletions failed. See warnings; no paths outside the frozen plan were selected.' }
