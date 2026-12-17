#requires -Version 7.0

function Get-ReleaseBuildDirectory([string]$Repo, [string]$Platform) {
    # 管理版与完整 Core 使用相同的目标、编译参数和构建缓存，制品清单各自独立。
    $build = if ($Platform -ceq 'windows-x64-service') { 'windows-x64-core' } else { $Platform }
    Join-Path $Repo "target/release-ci/$build"
}

function Get-ReleaseLabel([string]$Commit) {
    if ($env:GITHUB_ACTIONS -ceq 'true' -and $env:GITHUB_REF_TYPE -ceq 'tag') {
        if ($env:GITHUB_REF_NAME -cnotmatch '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
            throw 'Release tags must be stable vMAJOR.MINOR.PATCH.'
        }
        return $env:GITHUB_REF_NAME
    }
    "git-$($Commit.Substring(0,12))"
}

function Read-ReleasePackage([string]$Directory, [string]$Platform, [string]$Label, [string]$Commit) {
    $extension = if ($Platform.StartsWith('windows-')) { '.zip' } else { '.tar.gz' }
    $name = "dtnext-$Label-$Platform$extension"
    $archive = [IO.Path]::GetFullPath((Join-Path $Directory $name))
    $checksum = (Get-Content -LiteralPath "$archive.sha256" -Raw).Trim()
    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checksum -cne "$actual  $name") { throw "SHA-256 mismatch: $name" }
    if ($extension -eq '.zip') {
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            $entries = @($zip.Entries | Where-Object FullName -CIn @('build-manifest.json','./build-manifest.json'))
            if ($entries.Count -ne 1 -or $entries[0].Length -gt 1MB) { throw "Archive has no unique build manifest: $name" }
            $reader = [IO.StreamReader]::new($entries[0].Open())
            try { $info = $reader.ReadToEnd() } finally { $reader.Dispose() }
        } finally { $zip.Dispose() }
    } else {
        $info = (tar -xOf $archive './build-manifest.json') -join [Environment]::NewLine
        if ($LASTEXITCODE -ne 0 -or $info.Length -gt 1MB) { throw "Archive has no valid build manifest: $name" }
    }
    $manifest = $info | ConvertFrom-Json -AsHashtable
    if ($manifest['schema'] -ne 1 -or $manifest['release'] -cne $Label -or $manifest['commit'] -cne $Commit -or
        $manifest['dirty'] -ne $false -or $manifest['platform'] -cne $Platform) {
        throw "Build provenance mismatch: $name"
    }
    [pscustomobject]@{ Archive=$archive; Sha256=$actual; Checksum=$checksum; Manifest=$manifest }
}

function Assert-DesktopStage([string]$Stage,[string]$Platform) {
    # The same inventory and bootstrap checks that a player will use. Never
    # open a window, start a server or apply a queued upgrade during packaging.
    . (Join-Path $PSScriptRoot '../lib/desktop/upgrade.ps1')
    [void](Read-DesktopBundle $Stage $Platform -Fresh)
    $launcher = Assert-UpdatePath $Stage 'DoctorateNext.exe'
    $check = Start-Process -FilePath $launcher -ArgumentList '--check' -WorkingDirectory $Stage -WindowStyle Hidden -Wait -PassThru
    if ($check.ExitCode -ne 0) { throw "Desktop bootstrap check failed: $($check.ExitCode)" }
}

function Write-ReleasePackage([System.Collections.IDictionary]$Manifest, [scriptblock]$StageFiles) {
    $root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
    $archiveBase = "dtnext-$($Manifest.release)-$($Manifest.platform)"
    $windows = $Manifest.platform.StartsWith('windows-')
    $extension = if ($windows) { '.zip' } else { '.tar.gz' }
    $out = Join-Path $root 'target/release-out'
    $archive = Join-Path $out ($archiveBase + $extension)
    $tempArchive = Join-Path $out ($archiveBase + '-' + [Guid]::NewGuid().ToString('N') + $extension)
    # Each writer gets an empty tree. Never collect the contents of a local runtime directory.
    $stage = Join-Path $root ('target/release-staging/' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($out)
    [void][IO.Directory]::CreateDirectory($stage)
    try {
        & $StageFiles $stage
        $Manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $stage 'build-manifest.json') -Encoding utf8
        $sha = foreach ($file in [IO.Directory]::EnumerateFiles($stage, '*', [IO.SearchOption]::AllDirectories)) {
            $relative = [IO.Path]::GetRelativePath($stage, $file).Replace('\','/')
            "$((Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant())  $relative"
        }
        [IO.File]::WriteAllText((Join-Path $stage 'SHA256SUMS.txt'), (($sha | Sort-Object) -join "`n") + "`n")
        if ($Manifest.platform -cin @('windows-x64-desktop','windows-x64-management')) {
            Assert-DesktopStage $stage $Manifest.platform
        }
        if ($windows) {
            $level = [IO.Compression.CompressionLevel]::SmallestSize ?? [IO.Compression.CompressionLevel]::Optimal
            [IO.Compression.ZipFile]::CreateFromDirectory($stage, $tempArchive, $level, $false)
        } else {
            tar --format=ustar -C $stage -czf $tempArchive .
            if ($LASTEXITCODE -ne 0) { throw 'Archive creation failed.' }
        }
        [IO.File]::Move($tempArchive,$archive,$true)
        $checksum = (Get-FileHash -LiteralPath $archive).Hash.ToLowerInvariant()
        [IO.File]::WriteAllText("$archive.sha256","$checksum  $([IO.Path]::GetFileName($archive))`n")
        Write-Output $archive
    } finally {
        $item = Get-Item -LiteralPath $stage -ErrorAction SilentlyContinue
        if ($item -and $item.FullName -eq [IO.Path]::GetFullPath($stage) -and -not $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            Remove-Item -LiteralPath $stage -Recurse -Force
        }
        if (Test-Path -LiteralPath $tempArchive -PathType Leaf) { Remove-Item -LiteralPath $tempArchive -Force }
    }
}
