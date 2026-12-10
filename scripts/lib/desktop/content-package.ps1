# Desktop scripts select paths; data-package authenticates and parses content.
function Invoke-DesktopContentPackage([string]$Repo, [string[]]$Arguments) {
    # Resolve through the paired service/tools catalog, including an archived build.
    $versionTool = Join-Path $Repo 'scripts/gpui/tool-versions.ps1'
    $resolved = & $versionTool -Action resolve -Component data-package
    if (-not $resolved) { throw '缺少资源包工具，请先构建服务与工具。' }
    $program = ($resolved | ConvertFrom-Json -AsHashtable).activePath
    if (-not $program -or -not [IO.File]::Exists($program)) { throw '未找到已选资源包工具。' }
    $PSNativeCommandUseErrorActionPreference = $false
    $output = @(& $program @Arguments 2>&1)
    $stderr = @($output | Where-Object { $_ -is [Management.Automation.ErrorRecord] })
    if ($LASTEXITCODE -ne 0) {
        $detail = ($stderr | ForEach-Object { $_.Exception.Message }) -join ' '
        if ($detail -match 'unrecognized subcommand') {
            throw '当前选中的资源包工具版本过旧，请在「版本」切回最新构建，或先构建服务与工具。'
        }
        throw "资源包检查失败。$detail"
    }
    ($output | Where-Object { $_ -isnot [Management.Automation.ErrorRecord] }) -join [Environment]::NewLine |
        ConvertFrom-Json -AsHashtable
}

function Get-InstalledResourceVersion([string]$Repo, [string]$GameDir) {
    $result = Invoke-DesktopContentPackage $Repo @('inspect-installed', '--game-dir', $GameDir)
    if ($result -and $result.resVersion -cmatch '\A[A-Za-z0-9_-]{1,96}\z') {
        [string]$result.resVersion
    }
}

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
        $current = Invoke-DesktopContentPackage $Repo @('inspect-release', '--root', $root)
        if ($current -and $current.packagePath) { return [string]$current.packagePath }
    }
    Get-LegacyDesktopContentPackage $Repo
}
