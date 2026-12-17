# Only standalone command-line launches use this legacy fallback. Never guess
# that a historical release or saved game belongs to the newest standalone package.
function Get-LegacyDesktopContentPackage([string]$Repo) {
    Get-ChildItem -LiteralPath (Join-Path $Repo 'data/pkg') -Directory -ErrorAction SilentlyContinue |
        Where-Object {
            -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
            [IO.File]::Exists((Join-Path $_.FullName 'manifest.json'))
        } |
        Sort-Object -Property @{Expression='LastWriteTime';Descending=$true}, FullName |
        Select-Object -First 1 -ExpandProperty FullName
}

function Get-CurrentHistoryContentPackage([string]$Repo) {
    $root = Join-Path $Repo 'data/resources'
    # No current pointer: the old standalone command remains usable without data-package.
    # A present but invalid pointer must never silently select a different package.
    try { $pointer = Get-Item -LiteralPath (Join-Path $root 'current.json') -Force -ErrorAction Stop }
    catch [System.Management.Automation.ItemNotFoundException] { $pointer = $null }
    if ($pointer) {
        Push-Location $Repo
        try {
            $output = & cargo xtask run data-package inspect-release --root $root
            if ($LASTEXITCODE -ne 0) { throw '当前资源发布检查失败，请用 -Package 指定内容包。' }
            $current = ($output -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable
        } finally { Pop-Location }
        if ($current -and $current.packagePath) { return [string]$current.packagePath }
    }
    Get-LegacyDesktopContentPackage $Repo
}
