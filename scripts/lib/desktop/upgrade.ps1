# Package upgrades move only the immutable application set. run/, data/,
# config/, installed plugins, and everything else stay rooted in place.
$ProgramEntries = @(
    'target','runtime','scripts','tools/dtnext-gpui/vendor/proc-macro-error2',
    'README.txt','LICENSE','NOTICE.md','THIRD_PARTY.md','build-manifest.json',
    'SHA256SUMS.txt','DoctorateNext.exe.version.json'
)
$LauncherName = 'DoctorateNext.exe'

function Assert-UpdatePath([string]$Root,[string]$Relative) {
    if (-not $Relative -or $Relative -match '[\\:*?"<>|\x00-\x1f]' -or
        ($Relative.Split('/') -match '^$|[. ]$|^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)')) {
        throw "安装包路径无效：$Relative"
    }
    $path = [IO.Path]::GetFullPath([IO.Path]::Combine($Root,$Relative))
    $prefix = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($Root)) + [IO.Path]::DirectorySeparatorChar
    if (-not $path.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) { throw '安装包路径超出目录。' }
    $parent = $path
    while ($parent) {
        if ([IO.Path]::Exists($parent) -and ([IO.File]::GetAttributes($parent) -band [IO.FileAttributes]::ReparsePoint)) {
            throw "升级路径包含链接：$Relative"
        }
        $parent = [IO.Path]::GetDirectoryName($parent)
    }
    return $path
}

function Test-ProgramEntry([string]$Name) {
    return ($Name -cin ($ProgramEntries + $LauncherName) -or
        $Name -cmatch '^(target|runtime/pwsh|scripts|tools/dtnext-gpui/vendor/proc-macro-error2)/')
}

function Get-UpdateHash([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Read-UpdateJson([string]$Path) {
    if ((Get-Item -LiteralPath $Path).Length -gt 1MB) { throw '版本元数据过大。' }
    [IO.File]::ReadAllText($Path) | ConvertFrom-Json -AsHashtable -Depth 16
}

function Write-UpdateJson([string]$Path,$Data) {
    $file = "$Path.$([guid]::NewGuid().ToString('N')).pending"
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Data | ConvertTo-Json -Depth 10 -Compress))
    $out = [IO.File]::Open($file,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $out.Write($bytes,0,$bytes.Length); $out.Flush($true) } finally { $out.Dispose() }
    [IO.File]::Move($file,$Path,$true)
}

function Assert-DesktopIdentity($Manifest,[string]$Platform) {
    if ($Manifest.schema -ne 1 -or $Manifest.dirty -isnot [bool] -or $Manifest.dirty -or
        $Manifest.release -cnotmatch '^(v\d+\.\d+\.\d+|git-[a-f0-9]{12})$' -or
        $Manifest.commit -cnotmatch '^[a-f0-9]{40}$' -or
        $Manifest.platform -cnotin @('windows-x64-desktop','windows-x64-management') -or
        ($Platform -and $Manifest.platform -cne $Platform)) {
        throw '桌面版本、平台或来源不符。请使用同一类型的完整桌面包。'
    }
    $required = @('launcher','gui','server','data-package','base-plan')
    if ($Manifest.platform -ceq 'windows-x64-desktop') {
        $required += @('battle-plan','bridge-cli','bridge-dll')
    }
    foreach ($id in $required) {
        $rows = @($Manifest.components | Where-Object id -CEQ $id)
        if ($rows.Count -ne 1 -or $rows[0].commit -cne $Manifest.commit -or
            $rows[0].release -cne $Manifest.release -or $rows[0].sha256 -cnotmatch '^[a-f0-9]{64}$') {
            throw "桌面包缺少配套组件或版本不符：$id"
        }
    }
}

function Read-DesktopBundle([string]$Root,[string]$Platform,[string]$ExpectedInventory,[switch]$Fresh) {
    $list = Assert-UpdatePath $Root 'SHA256SUMS.txt'
    if ((Get-Item -LiteralPath $list).Length -gt 8MB) { throw '包内校验单过大。' }
    $inventory = Get-UpdateHash $list
    if ($ExpectedInventory -and $inventory -cne $ExpectedInventory) { throw '待切换版本的校验单已改变。' }
    $manifest = Read-UpdateJson (Assert-UpdatePath $Root 'build-manifest.json')
    Assert-DesktopIdentity $manifest $Platform
    $files = @{}
    foreach ($line in [IO.File]::ReadLines($list)) {
        if ($line -cnotmatch '^([a-f0-9]{64})  (.+)$') { throw '包内校验单格式无效。' }
        $digest = $Matches[1]; $name = $Matches[2]
        if ($files.ContainsKey($name) -or $files.Count -ge 20000) { throw "重复或过多包文件：$name" }
        $files.Add($name, $digest)
        if (-not (Test-ProgramEntry $name)) {
            if ($name -cnotin @('config/dtnext.toml','config/resources.toml')) { throw "非程序数据不能随升级写入：$name" }
            if (-not $Fresh) { continue }
        }
        $path = Assert-UpdatePath $Root $name
        if (-not [IO.File]::Exists($path) -or (Get-UpdateHash $path) -cne $digest) {
            throw "文件丢失或指纹不符：$name"
        }
    }
    foreach ($name in @('build-manifest.json','DoctorateNext.exe','scripts/gpui/desktop-update.ps1',
        'scripts/lib/desktop/upgrade.ps1','scripts/lib/desktop/volume.ps1','scripts/gpui/save-overview.ps1',
        'runtime/pwsh/pwsh.exe','runtime/pwsh/pwsh.dll','runtime/pwsh/hostfxr.dll','target/debug/dtnext-base-plan.exe',
        'target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe','target/debug/dtnext.exe','target/debug/data-package.exe')) {
        if (-not $files.ContainsKey($name)) { throw "安装包中缺少：$name" }
    }
    foreach ($component in $manifest.components) {
        if ($files[$component.file] -cne $component.sha256) { throw "组件校验和不匹配：$($component.id)" }
    }
    # A stray file under a program tree may be a local edit. Do not silently
    # relocate it into a rollback snapshot or leave it active in the new app.
    foreach ($entry in $ProgramEntries) {
        $path = Assert-UpdatePath $Root $entry
        if (-not [IO.Path]::Exists($path)) { throw "安装包中缺少：$entry" }
        if (-not [IO.Directory]::Exists($path)) {
            if ($entry -ne 'SHA256SUMS.txt' -and -not $files.ContainsKey($entry)) { throw "未登记程序文件：$entry" }
            continue
        }
        $stack = [Collections.Generic.Stack[string]]::new()
        $stack.Push($path)
        while ($stack.Count) {
            foreach ($item in [IO.Directory]::EnumerateFileSystemEntries($stack.Pop())) {
                $attrs = [IO.File]::GetAttributes($item)
                if ($attrs -band [IO.FileAttributes]::ReparsePoint) { throw '程序目录不能含链接。' }
                if ($attrs -band [IO.FileAttributes]::Directory) { $stack.Push($item); continue }
                $relative = [IO.Path]::GetRelativePath($Root,$item).Replace('\','/')
                if (-not $files.ContainsKey($relative)) { throw "程序目录有额外文件，请先另存：$relative" }
            }
        }
    }
    return @{ inventory=$inventory; manifest=$manifest; files=$files }
}

function Read-DesktopArchive([string]$Archive,[string]$Platform,[string]$Expected,[string]$Destination) {
    $file = Get-Item -LiteralPath $Archive
    if ($file.PSIsContainer -or $file.Extension -ine '.zip' -or $file.Length -gt 2GB -or
        ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw '请选发行页下载的桌面 ZIP。' }
    $checks = @("$Archive.sha256",(Join-Path $file.DirectoryName 'SHA256SUMS.txt'))
    $published = @(foreach ($path in $checks) {
        if (-not [IO.File]::Exists($path)) { continue }
        if ((Get-Item -LiteralPath $path).Length -gt 1MB) { throw '外部校验文件过大。' }
        foreach ($line in [IO.File]::ReadLines($path)) {
            if ($line -match '^([a-f0-9]{64})  (.+)$' -and $Matches[2] -ceq $file.Name) { $Matches[1].ToLowerInvariant() }
        }
    })
    $published = @($published | Sort-Object -Unique)
    if ($published.Count -ne 1) { throw '请把同一发行页的 SHA256SUMS.txt 放在 ZIP 旁，并保留原文件名。' }
    $stream = [IO.File]::OpenRead($file.FullName)
    try {
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
        if ($hash -cne $published[0] -or ($Expected -and $Expected -cne $hash)) { throw '桌面压缩包指纹不符，未升级。' }
        $stream.Position=0
        $zip = [IO.Compression.ZipArchive]::new($stream,[IO.Compression.ZipArchiveMode]::Read,$true)
        try {
            if ($zip.Entries.Count -gt 20001) { throw '包内文件过多。' }
            $entries = @{}; $total = 0L
            foreach ($entry in $zip.Entries) {
                $name = $entry.FullName.Replace('\','/')
                if (-not (Test-ProgramEntry $name) -and $name -cnotin @('config/dtnext.toml','config/resources.toml')) {
                    throw "升级包中包含不允许的目录：$name"
                }
                if ($entries.ContainsKey($name) -or $entry.Length -gt 1GB -or ($total += $entry.Length) -gt 4GB) { throw "包内条目无效：$name" }
                $entries.Add($name,$entry)
            }
            $manifest = $entries['build-manifest.json']
            if (-not $manifest -or $manifest.Length -gt 1MB) { throw '没有可读的发行清单。' }
            $reader = [IO.StreamReader]::new($manifest.Open())
            try { $info = $reader.ReadToEnd() | ConvertFrom-Json -AsHashtable -Depth 16 }
            finally { $reader.Dispose() }
            Assert-DesktopIdentity $info $Platform
            if ($Destination) {
                foreach ($row in $entries.GetEnumerator()) {
                    $dest = Assert-UpdatePath $Destination $row.Key
                    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
                    [IO.Compression.ZipFileExtensions]::ExtractToFile($row.Value,$dest,$false)
                }
            }
            return @{ hash=$hash; manifest=$info }
        } finally { $zip.Dispose() }
    } finally { $stream.Dispose() }
}


function Get-DesktopSlot([string]$Vault,[string]$Id) {
    if ($Id -cnotmatch '^[0-9a-f]{32}$') { throw '版本槽标识无效。' }
    return Assert-UpdatePath $Vault "slots/$Id"
}

function Copy-DesktopWorker([string]$Root,[string]$Vault,$Current) {
    # The cold-switch process must not hold handles on the runtime it replaces.
    $worker = Assert-UpdatePath $Vault 'worker'
    foreach ($row in $Current.files.GetEnumerator()) {
        if (-not $row.Key.StartsWith('runtime/pwsh/',[StringComparison]::Ordinal) -and
            $row.Key -cnotin @('scripts/lib/desktop/upgrade.ps1','scripts/gpui/desktop-update.ps1')) { continue }
        $dest = Assert-UpdatePath $worker $row.Key
        if ([IO.File]::Exists($dest) -and (Get-UpdateHash $dest) -ceq $row.Value) { continue }
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
        $temp = "$dest.$([guid]::NewGuid().ToString('N')).pending"
        [IO.File]::Copy((Assert-UpdatePath $Root $row.Key),$temp)
        if ((Get-UpdateHash $temp) -cne $row.Value) { throw '本机升级工具复制时发生变化。' }
        [IO.File]::Move($temp,$dest,$true)
    }
}

function Move-DesktopEntry([string]$From,[string]$To,[string]$Entry) {
    if ($Entry -cnotin $ProgramEntries) { throw '拒绝移动非程序数据。' }
    $src = Assert-UpdatePath $From $Entry
    $dst = Assert-UpdatePath $To $Entry
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dst))
    if ([IO.Directory]::Exists($src)) { [IO.Directory]::Move($src,$dst) }
    else { [IO.File]::Move($src,$dst) }
}

function Restore-DesktopSwitch([string]$Root,[string]$Vault,$Plan) {
    $next = Get-DesktopSlot $Vault $Plan.next
    $backup = Get-DesktopSlot $Vault $Plan.backup
    foreach ($entry in $ProgramEntries) {
        if (-not [IO.Path]::Exists((Assert-UpdatePath $backup $entry))) { continue }
        if ([IO.Path]::Exists((Assert-UpdatePath $Root $entry))) { Move-DesktopEntry $Root $next $entry }
        Move-DesktopEntry $backup $Root $entry
    }
    $old = Assert-UpdatePath $backup $LauncherName
    if ([IO.File]::Exists($old)) {
        [IO.File]::Replace($old,(Assert-UpdatePath $Root $LauncherName),(Assert-UpdatePath $next $LauncherName))
    }
    [void](Read-DesktopBundle $Root $Plan.platform $Plan.before)
    [IO.File]::Delete((Assert-UpdatePath $Vault 'pending.json'))
    [IO.File]::Delete((Assert-UpdatePath $Vault 'switching.json'))
}

function Start-DesktopSwitch([string]$Root,[string]$Vault,$Plan) {
    $next = Get-DesktopSlot $Vault $Plan.next
    $backup = Get-DesktopSlot $Vault $Plan.backup
    if ([IO.Path]::Exists($backup)) { throw '回退槽已被占用，未变更当前版本。' }
    [void](Read-DesktopBundle $Root $Plan.platform $Plan.before)
    [void](Read-DesktopBundle $next $Plan.platform $Plan.after)
    [void][IO.Directory]::CreateDirectory($backup)
    Write-UpdateJson (Assert-UpdatePath $Vault 'switching.json') $Plan
    foreach ($entry in $ProgramEntries) {
        Move-DesktopEntry $Root $backup $entry
        Move-DesktopEntry $next $Root $entry
    }
    # Keep the clickable entry point available even across a machine restart.
    [IO.File]::Replace((Assert-UpdatePath $next $LauncherName),
        (Assert-UpdatePath $Root $LauncherName),(Assert-UpdatePath $backup $LauncherName))
    [void](Read-DesktopBundle $Root $Plan.platform $Plan.after)
}

function Complete-DesktopSwitch([string]$Vault,$Plan) {
    Write-UpdateJson (Assert-UpdatePath $Vault 'previous.json') @{slot=$Plan.backup;inventory=$Plan.before}
    [IO.File]::Delete((Assert-UpdatePath $Vault 'pending.json'))
    [IO.File]::Delete((Assert-UpdatePath $Vault 'switching.json'))
}
