# One local bridge CLI selection for desktop state, import, solver and plugin configuration.
function Get-DesktopBridgeCliCandidates([string]$Repo, [string]$BridgeExe, [string]$BridgeSha256) {
    $repo = [IO.Path]::GetFullPath($Repo).TrimEnd([IO.Path]::DirectorySeparatorChar)
    . (Join-Path $PSScriptRoot '../tool-catalog.ps1')
    $catalog = Get-DtnextToolCatalog
    $paths = if ($BridgeExe) { @($BridgeExe) } else {
        @((Join-Path $repo $catalog['bridge-cli'].WindowsPath),
          (Join-Path $repo 'target/client-service-build/debug/il2cpp-bridge.exe'))
    }
    $matched = [Collections.Generic.List[string]]::new()
    foreach ($path in $paths) {
        try {
            $full = [IO.Path]::GetFullPath($path)
            if (-not $full.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { continue }
            $file = Get-Item -LiteralPath $full -ErrorAction Stop
            if ($file -isnot [IO.FileInfo]) { continue }
            $safe = -not ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)
            for ($node = $file.Directory; $node -and $node.FullName.Length -ge $repo.Length; $node = $node.Parent) {
                if ($node.Attributes -band [IO.FileAttributes]::ReparsePoint) { $safe = $false; break }
            }
            if (-not $safe) { continue }
            if ($BridgeSha256) {
                $dll = Get-Item -LiteralPath (Join-Path $file.DirectoryName 'il2cpp_bridge.dll') -ErrorAction Stop
                if ($dll -isnot [IO.FileInfo] -or ($dll.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                    (Get-FileHash -LiteralPath $dll.FullName -Algorithm SHA256).Hash -ine $BridgeSha256) { continue }
            }
            if (-not $matched.Contains($file.FullName)) { $matched.Add($file.FullName) }
        } catch { continue }
    }
    $matched.ToArray()
}

function Invoke-DesktopBridgeProbe([string]$Path, [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Path)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    try {
        if (-not $process.Start()) { throw '桥工具离线检查未启动。' }
        $out = $process.StandardOutput.ReadToEndAsync()
        $err = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(3000)) {
            # These probes are strictly --help/plugin-config and never submit client operations.
            $process.Kill()
            $process.WaitForExit()
            throw '桥工具离线能力检查超时。'
        }
        $text = $out.GetAwaiter().GetResult()
        $null = $err.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0 -or $text.Length -gt 512KB) { throw '桥工具离线能力检查失败。' }
        $text
    } finally { $process.Dispose() }
}

function Resolve-DesktopBridgeCli {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [string]$BridgeExe, [string]$GameDir, [string]$InstallStatePath,
        [ValidateSet('runtime','solver','plugins')][string]$Purpose = 'runtime',
        [int]$SchemaVersion = 1, [switch]$RequireBattleChildren
    )
    $expectedHash = $null
    if ($GameDir -and $Purpose -ne 'plugins') {
        if (-not $InstallStatePath) { $InstallStatePath = Join-Path $Repo 'tools/il2cpp-bridge/loader/install.state.json' }
        if ((Get-DesktopBridgeStatus $GameDir $InstallStatePath) -ne 'registered') {
            throw '所选客户端桥未通过安装记录校验；未发送请求。'
        }
        $expectedHash = (Read-DesktopBridgeRecord $InstallStatePath).bridgeSha256
    }
    foreach ($file in @(Get-DesktopBridgeCliCandidates $Repo $BridgeExe $expectedHash)) {
        try {
            $help = Invoke-DesktopBridgeProbe $file @('--help')
            if ($help -notmatch '(?m)^\s+plugin-config\s' -or
                ($Purpose -eq 'solver' -and $help -notmatch '(?m)^\s+client-solver\s') -or
                ($Purpose -eq 'runtime' -and $help -notmatch '(?m)^\s+lua-eval\s')) { continue }
            $schema = Invoke-DesktopBridgeProbe $file @('plugin-config') |
                ConvertFrom-Json -AsHashtable -NoEnumerate -ErrorAction Stop
            if ($schema.version -ne $SchemaVersion -or $schema.plugins -isnot [Collections.IDictionary] -or
                $schema.plugins['local-service'].historyResources.type -cne 'bool') { continue }
            if ($RequireBattleChildren) {
                if ($schema.battleChildren -isnot [array] -or $schema.battleChildren.Count -eq 0) { continue }
                $bad = @($schema.battleChildren | Where-Object {
                    $_.id -isnot [string] -or -not $_.id -or
                    $_.enabledKey -isnot [string] -or -not $_.enabledKey
                })
                if ($bad.Count) { continue }
            }
            return [pscustomobject]@{ Path=$file; Schema=$schema }
        } catch { continue }
    }
    if ($BridgeExe) { throw '指定的桥工具不在本仓库、能力不兼容或与已安装 DLL 不配套；未改用其他版本。' }
    if ($expectedHash) { throw '没有找到与已安装 DLL 配套且支持本功能的桥工具，请一并更新客户端桥与命令行工具。' }
    throw '未找到支持本功能的本机桥工具，请构建或更新客户端桥工具。'
}
