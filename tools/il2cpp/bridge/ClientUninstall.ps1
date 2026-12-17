# Read-only uninstall preflight shared by the capture and bridge removers.
function Get-ClientUninstallItem([string]$Path, [switch]$AllowMissing, [switch]$Directory) {
    if (-not [IO.Path]::IsPathFullyQualified($Path) -or $Path -notmatch '^[D-Zd-z]:[\\/]') {
        throw '卸载只接受非 C 盘的本机绝对路径。'
    }
    $full = [IO.Path]::GetFullPath($Path)
    for ($parent = [IO.DirectoryInfo]::new([IO.Path]::GetDirectoryName($full)); $parent; $parent = $parent.Parent) {
        if ($parent.Exists -and ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw '卸载路径包含重解析点，未修改任何文件。'
        }
    }
    $item = Get-Item -LiteralPath $full -Force -ErrorAction SilentlyContinue
    if (-not $item) {
        if ($AllowMissing) { return }
        throw "卸载所需文件或目录不存在：$full"
    }
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.PSIsContainer -ne [bool]$Directory) {
        throw "卸载路径不是预期的普通文件或目录：$full"
    }
    $item
}

function Get-ClientUninstallHash([string]$Path, [switch]$AllowMissing) {
    $item = Get-ClientUninstallItem $Path -AllowMissing:$AllowMissing
    if (-not $item) { return }
    (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-ClientUninstallPlan([string]$StateFile, [string]$BackupDir, [string]$GameDir, [switch]$Bridge) {
    $record = Get-ClientUninstallItem $StateFile
    if ($record.Length -gt 64KB) { throw '安装记录过大；未修改任何文件。' }
    $stateHash = Get-ClientUninstallHash $StateFile
    try { $state = [IO.File]::ReadAllText($StateFile) | ConvertFrom-Json -AsHashtable -NoEnumerate }
    catch { throw '安装记录无法读取；未修改任何文件。' }
    if ($state -isnot [Collections.IDictionary] -or $state.gameDir -isnot [string]) {
        throw '安装记录缺少目录；不自动处理未知旧布局。'
    }
    foreach ($key in @('proxySha256', 'originalSha256') + $(if ($Bridge) { 'bridgeSha256' })) {
        if ($state[$key] -isnot [string] -or $state[$key] -notmatch '\A[0-9a-fA-F]{64}\z') {
            throw "安装记录缺少完整的 $key；不自动处理未知旧布局。"
        }
    }
    $registered = Get-ClientUninstallItem $state.gameDir -Directory
    if (-not $GameDir) { $GameDir = $registered.FullName }
    $root = Get-ClientUninstallItem $GameDir -Directory
    if (-not [StringComparer]::OrdinalIgnoreCase.Equals($root.FullName.TrimEnd('\'), $registered.FullName.TrimEnd('\'))) {
        throw '目标目录与本卸载器的安装记录不符；未修改任何文件。'
    }
    $target = Join-Path $root.FullName 'd3dcompiler_47.dll'
    $targetHash = Get-ClientUninstallHash $target
    $proxyHash = $state.proxySha256.ToLowerInvariant()
    $originalHash = $state.originalSha256.ToLowerInvariant()
    if ($proxyHash -eq $originalHash -or $targetHash -notin @($proxyHash, $originalHash)) {
        throw '当前 DLL 不属于这份安装记录，可能已被其它工具或更新替换；未修改任何文件。'
    }
    $orig = Join-Path $root.FullName 'd3dcompiler_47_orig.dll'
    $origHash = Get-ClientUninstallHash $orig -AllowMissing
    if ($origHash -and $origHash -ne $originalHash) {
        throw '原 DLL 的完整 SHA-256 与安装记录不符；保留所有文件。'
    }
    $originalPath = if ($origHash) { $orig } else { $null }
    if ($targetHash -ne $originalHash -and -not $originalPath) {
        $null = Get-ClientUninstallItem $BackupDir -Directory
        foreach ($candidate in Get-ChildItem -LiteralPath $BackupDir -Filter 'd3dcompiler_47.*.original.dll' -File | Sort-Object Name) {
            if ((Get-ClientUninstallHash $candidate.FullName) -eq $originalHash) {
                $originalPath = $candidate.FullName
                break
            }
        }
        if (-not $originalPath) { throw '没有与安装记录完整 SHA-256 匹配的原 DLL 备份；保留所有文件。' }
    }
    $bridgePath = Join-Path $root.FullName 'il2cpp_bridge.dll'
    $bridgeHash = if ($Bridge) { Get-ClientUninstallHash $bridgePath -AllowMissing }
    if ($bridgeHash -and $bridgeHash -ne $state.bridgeSha256.ToLowerInvariant()) {
        throw '桥 DLL 已被其它版本替换；保留所有文件。'
    }
    [pscustomobject]@{
        GameDir=$root.FullName; StateHash=$stateHash; Target=$target; TargetHash=$targetHash
        Original=$orig; OriginalHash=$originalHash; OriginalPath=$originalPath
        AlreadyRestored=($targetHash -eq $originalHash)
        BridgePath=$bridgePath; BridgeHash=$bridgeHash
    }
}
