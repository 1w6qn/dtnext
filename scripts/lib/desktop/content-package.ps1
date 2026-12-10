# Desktop scripts select paths; data-package authenticates and parses content.
function Invoke-DesktopContentPackage([string]$Repo, [string[]]$Arguments) {
    # Resolve through the paired service/tools catalog, including an archived build.
    $versionTool = Join-Path $Repo 'scripts/gpui/tool-versions.ps1'
    $resolved = & $versionTool -Action resolve -Component data-package -AllowMissing
    if (-not $resolved) { throw '无法读取所选工具，请在「构建版本」检查服务端和资源打包器。' }
    $tool = $resolved | ConvertFrom-Json -AsHashtable
    if ($null -eq $tool) {
        throw [IO.FileNotFoundException]::new('缺少服务端或配套资源打包器，请在「项目维护」构建服务与工具。')
    }
    $program = $tool.activePath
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
    if (-not $result -or $result.resVersion -cnotmatch '\A[A-Za-z0-9_-]{1,96}\z') {
        throw '资源打包器未返回有效的游戏资源版本。'
    }
    [string]$result.resVersion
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
