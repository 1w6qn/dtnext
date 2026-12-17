. (Join-Path $PSScriptRoot 'volume.ps1')

function Get-DesktopArknightsDirectory([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return }
    try {
        $full = [IO.Path]::GetFullPath($Path.Trim().Trim('"'))
        if (-not (Test-DesktopLocalVolume $Path.Trim().Trim('"'))) { return }
        $exe = Join-Path $full 'Arknights.exe'
        $required = @($exe, (Join-Path $full 'Arknights_Data/globalgamemanagers'),
            (Join-Path $full 'UnityPlayer.dll'), (Join-Path $full 'GameAssembly.dll'))
        foreach ($file in $required) {
            $item = Get-Item -LiteralPath $file -ErrorAction Stop
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return }
        }
        foreach ($dir in @((Join-Path $full 'Arknights_Data'), $full)) {
            for ($parent = [IO.DirectoryInfo]::new($dir); $parent; $parent = $parent.Parent) {
                if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) { return }
            }
        }
        $sign = Get-AuthenticodeSignature -LiteralPath $exe
        if ($sign.Status -ne 'Valid' -or $sign.SignerCertificate.Subject -notmatch '\bShanghai Hypergryph Network Technology\b') { return }
        return $full.TrimEnd('\')
    } catch { return }
}

function Read-DesktopBridgeRecord([string]$Path) {
    try {
        $file = Get-Item -LiteralPath $Path
        if ($file.PSIsContainer -or $file.Length -gt 64KB -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return }
        return [IO.File]::ReadAllText($Path) | ConvertFrom-Json -AsHashtable -NoEnumerate
    } catch { return }
}

function Find-DesktopArknights([string]$InstallPath) {
    $record = Read-DesktopBridgeRecord $InstallPath
    $running = @(Get-Process Arknights -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.Path) { Split-Path -Parent $_.Path }
    })
    $keys = @(
        'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    $registered = @(Get-ItemProperty -Path $keys -ErrorAction SilentlyContinue | Where-Object {
        $_.DisplayName -match 'Hypergryph|鹰角|明日方舟|Arknights'
    } | ForEach-Object {
        if ($_.InstallLocation) { $_.InstallLocation }
        if ($_.DisplayIcon -match '^\s*(?:"(?<exe>[^"]+\.exe)"|(?<exe>[^"]+?\.exe))(?:\s*,\s*-?\d+)?\s*$') {
            Split-Path -Parent ($Matches.exe.Trim())
        }
    })
    $common = @(
        foreach ($drive in [IO.DriveInfo]::GetDrives()) {
            if ($drive.DriveType -ne 'Fixed' -or -not $drive.IsReady) { continue }
            foreach ($parent in @('','Game','Games','Program Files','Program Files (x86)')) {
                foreach ($name in @('Hypergryph Launcher','Arknights')) {
                    $root = if ($parent) { Join-Path $drive.Name $parent } else { $drive.Name }
                    Join-Path $root $name
                }
            }
        }
    )

    $candidates = [ordered]@{}
    $checked = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($group in @(
        @{ Hints=@($record.gameDir); Source='现有客户端安装记录' },
        @{ Hints=$running; Source='运行中的游戏' },
        @{ Hints=$registered; Source='鹰角启动器安装记录' },
        @{ Hints=$common; Source='常见安装目录' }
    )) {
        foreach ($hint in ($group.Hints | Select-Object -Unique -First 300)) {
            if (-not $hint) { continue }
            $base = $hint.Trim().Trim('"')
            if (-not (Test-DesktopLocalVolume $base)) { continue }
            foreach ($suffix in @('','games/Arknights','Arknights')) {
                try {
                    $path = if ($suffix) { [IO.Path]::Combine($base, $suffix) } else { $base }
                    if (-not $checked.Add([IO.Path]::GetFullPath($path).TrimEnd('\'))) { continue }
                    if (-not [IO.File]::Exists([IO.Path]::Combine($path,'Arknights.exe'))) { continue }
                    $match = Get-DesktopArknightsDirectory $path
                } catch { continue }
                if ($match) { $candidates[$match] = $group.Source }
            }
        }
    }
    $found = @($candidates.Keys)
    [pscustomobject]@{
        Path = if ($found.Count -eq 1) { $found[0] }
        Candidates = $found
        Source = if ($found.Count -eq 1) { $candidates[$found[0]] }
    }
}
function Get-DesktopBridgeStatus([string]$Dir,[string]$InstallPath) {
    $record = Read-DesktopBridgeRecord $InstallPath
    $spec = [ordered]@{
        'd3dcompiler_47.dll' = $record.proxySha256
        'd3dcompiler_47_orig.dll' = $record.originalSha256
        'il2cpp_bridge.dll' = $record.bridgeSha256
    }
    foreach ($name in @($spec.Keys) + @('dtnext-plugins.json')) {
        $item = Get-Item -LiteralPath (Join-Path $Dir $name) -ErrorAction SilentlyContinue
        if ($item -and ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint))) { return 'unverified' }
    }
    $originalBackup = [IO.File]::Exists((Join-Path $Dir 'd3dcompiler_47_orig.dll'))
    $bridge = [IO.File]::Exists((Join-Path $Dir 'il2cpp_bridge.dll'))
    if (-not $originalBackup -and -not $bridge -and
        -not [IO.File]::Exists((Join-Path $Dir 'dtnext-plugins.json'))) {
        $sign = Get-AuthenticodeSignature -LiteralPath (Join-Path $Dir 'd3dcompiler_47.dll') -ErrorAction SilentlyContinue
        if ($sign.Status -eq 'Valid' -and $sign.SignerCertificate.Subject -match '\bMicrosoft Corporation\b') { return 'clean' }
    }
    if (-not $record.gameDir -or $Dir -ine [IO.Path]::GetFullPath($record.gameDir).TrimEnd('\')) { return 'unverified' }
    foreach ($name in $spec.Keys) {
        $path = Join-Path $Dir $name
        if ($spec[$name] -notmatch '^[0-9a-f]{64}$' -or -not [IO.File]::Exists($path) -or
            (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ine $spec[$name]) { return 'unverified' }
    }
    return 'registered'
}

function Get-DesktopBridgeCompatibility([string]$Status,[string]$Version,[string]$InstallPath,[ref]$Mismatch) {
    if ($Mismatch) { $Mismatch.Value = $false }
    if ($Status -eq 'unverified') { return '组件或记录不匹配，暂停使用。先修复原客户端，再重新核验。' }
    if ($Status -eq 'clean') { return '当前为原版，已核对主程序签名、原始组件签名和桥文件状态。' }
    if (-not $Version) { return '尚未读到游戏版本，不能判断适用性。' }
    $record = Read-DesktopBridgeRecord $InstallPath
    $declared = $record.clientVersion
    if ($declared -isnot [string] -or $declared -cnotmatch '^\d{1,3}\.\d{1,3}\.\d{1,5}$') {
        return "已核对已装文件；安装记录未声明适用版本，不能确认支持 PC $Version。"
    }
    if ($declared -cne $Version) {
        if ($Mismatch) { $Mismatch.Value = $true }
        return "版本不匹配：记录为 PC $declared，当前为 PC $Version。请勿沿用旧版。"
    }
    return "已装文件与 PC $Version 的安装记录匹配；仍须核对本次启动结果。"
}

function Get-DesktopBridgeInventory([string]$Dir,[string]$InstallPath,[string]$Repo,[string]$Status = (Get-DesktopBridgeStatus $Dir $InstallPath)) {
    $items = [Collections.Generic.List[object]]::new()
    $installed = Join-Path $Dir 'il2cpp_bridge.dll'
    $file = Get-Item -LiteralPath $installed -ErrorAction SilentlyContinue
    $activeHash = $null
    if ($file -and -not $file.PSIsContainer -and $file.Length -le 64MB -and
        -not ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        $activeHash = (Get-FileHash -LiteralPath $installed).Hash.ToLowerInvariant()
        $items.Add([pscustomobject]@{ 名称='已安装桥'; 状态=$status; SHA256=$activeHash; 更新=$file.LastWriteTime.ToString('yyyy-MM-dd HH:mm'); 路径=$installed })
    }
    $loaderDist = Join-Path $Repo 'tools/il2cpp-bridge/loader/dist'
    $bins = @(Get-Item -LiteralPath (Join-Path $Repo 'target/debug/il2cpp_bridge.dll') -ErrorAction SilentlyContinue)
    $bins += @(Get-ChildItem -LiteralPath $loaderDist -File -Filter 'il2cpp_bridge*.dll' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 20)
    foreach ($bin in $bins) {
        if ($bin.PSIsContainer -or $bin.Length -gt 64MB -or ($bin.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        $sha = (Get-FileHash -LiteralPath $bin.FullName).Hash.ToLowerInvariant()
        $items.Add([pscustomobject]@{
            名称=$bin.Name; 状态=if ($sha -eq $activeHash) {'与已安装相同'} else {'本地候选'}
            SHA256=$sha; 更新=$bin.LastWriteTime.ToString('yyyy-MM-dd HH:mm'); 路径=$bin.FullName
        })
    }
    return $items.ToArray()
}

function Get-DesktopPluginConfig([string]$Dir) {
    $path = Join-Path $Dir 'dtnext-plugins.json'
    if ($env:DTNEXT_PLUGIN_CONFIG -and [IO.Path]::GetFullPath($env:DTNEXT_PLUGIN_CONFIG) -ine $path) {
        throw '客户端使用自定义插件配置路径，本页不会读取或改写该文件。'
    }
    $file = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
    $bytes = $null
    if ($file) {
        if ($file.PSIsContainer -or $file.Length -gt 512KB -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw '插件配置不是可安全读取的普通 JSON。'
        }
        $bytes = [IO.File]::ReadAllBytes($path)
        $encoding = [Text.UTF8Encoding]::new($false,$true)
        try {
            $doc = $encoding.GetString($bytes).TrimStart([char]0xFEFF) | ConvertFrom-Json -AsHashtable -NoEnumerate -ErrorAction Stop
        } catch { throw '插件配置不是有效的 UTF-8 JSON；未改动配置。' }
        if ($doc -isnot [System.Collections.IDictionary] -or $doc.version -isnot [long] -and $doc.version -isnot [int] -or
            $doc.version -ne 1 -or $doc.plugins -isnot [System.Collections.IDictionary]) {
            throw '插件配置不是 v1；未改文件。'
        }
    } else { $doc = @{version=1;plugins=@{}} }
    [pscustomobject]@{ Path=$path; Bytes=$bytes; Doc=$doc }
}
