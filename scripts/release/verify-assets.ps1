#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')][string]$Tag,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
)
$ErrorActionPreference = 'Stop'
$checks = foreach ($suffix in @('windows-x64-core.zip','windows-x64-gpui.zip','linux-x64.tar.gz')) {
    $name = "dtnext-$Tag-$suffix"
    $archive = Join-Path $Directory $name
    $checksum = (Get-Content -LiteralPath "$archive.sha256" -Raw).Trim()
    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checksum -cne "$actual  $name") { throw "SHA-256 mismatch: $name" }
    if ($name.EndsWith('.zip',[StringComparison]::Ordinal)) {
        $zip = [IO.Compression.ZipFile]::OpenRead([IO.Path]::GetFullPath($archive))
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
    $platform = $suffix -replace '\.(zip|tar\.gz)$',''
    if ($manifest['schema'] -ne 1 -or $manifest['release'] -cne $Tag -or $manifest['commit'] -cne $Commit -or
        $manifest['dirty'] -ne $false -or $manifest['platform'] -cne $platform) {
        throw "Build provenance mismatch: $name"
    }
    "$actual  $name"
}
[IO.File]::WriteAllLines([IO.Path]::GetFullPath((Join-Path $Directory 'SHA256SUMS.txt')),[string[]]$checks)
