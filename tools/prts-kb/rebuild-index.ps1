param(
    [string]$OutputPath = (Join-Path $PSScriptRoot '../../data/prts/index.json'),
    [switch]$PrepareSimdjson
)

$ErrorActionPreference = 'Stop'
$snapshotRoot = Join-Path $PSScriptRoot '../../data/prts/pages'
$config = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'pages.json') -Raw -Encoding utf8 |
    ConvertFrom-Json -AsHashtable
if ($config.version -ne 1) { throw 'Unexpected page catalog version' }

function Read-SnapshotMetadata {
    $repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
    $cache = Join-Path $repo 'tmp/simdjson-3.12.3'
    $source = Join-Path $PSScriptRoot 'read-snapshots.cpp'
    $hashes = [ordered]@{
        'simdjson.h' = 'D930DBC24ECBA8FB7FCBA534E1932375964BB2FAB82A396D3B810B42968C1863'
        'simdjson.cpp' = '17A1E9B70A8CC0A5BE3B3E95DDB26838BCEBDC8BB6CB93980A9628B065CBAF72'
    }
    foreach ($name in $hashes.Keys) {
        $path = Join-Path $cache $name
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
            if (!$PrepareSimdjson) {
                throw 'simdjson source is not cached. Run once with -PrepareSimdjson to download the pinned upstream release.'
            }
            $null = New-Item -ItemType Directory -Force -Path $cache
            $download = "$path.$([Guid]::NewGuid().ToString('N')).download"
            try {
                Invoke-WebRequest -UseBasicParsing -TimeoutSec 90 -OutFile $download -Uri "https://raw.githubusercontent.com/simdjson/simdjson/v3.12.3/singleheader/$name"
                if ((Get-FileHash -LiteralPath $download).Hash -ne $hashes[$name]) {
                    throw "Upstream hash mismatch: $name"
                }
                [IO.File]::Move($download, $path, $true)
            } finally {
                if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download }
            }
        }
        if ((Get-FileHash -LiteralPath $path).Hash -ne $hashes[$name]) {
            throw "Pinned simdjson source is invalid: $path"
        }
    }

    $compiler = $env:CXX
    if (!$compiler) { $compiler = (Get-Command g++ -CommandType Application -ErrorAction Ignore | Select-Object -First 1).Source }
    if (!$compiler -and $IsWindows) {
        $mingw = 'D:\Program Files\msys64\mingw64\bin\g++.exe'
        if (Test-Path -LiteralPath $mingw) { $compiler = $mingw }
    }
    $ext = if ($IsWindows) { '.exe' } else { '' }
    $fingerprint = (Get-FileHash -LiteralPath $source).Hash.Substring(0, 20)
    $reader = Join-Path $cache "read-snapshots-$fingerprint$ext"
    if (!(Test-Path -LiteralPath $reader -PathType Leaf)) {
        if (!$compiler) { throw 'Install g++ or set CXX to the compiler path before building the snapshot reader.' }
        $pending = "$reader.$([Guid]::NewGuid().ToString('N')).tmp$ext"
        $platform = if ($IsWindows) { @('-municode', '-static-libgcc', '-static-libstdc++') } else { @() }
        $tempBefore, $tmpBefore = $env:TEMP, $env:TMP
        try {
            $env:TEMP = $env:TMP = $cache
            & $compiler -std=c++17 -O2 @platform '-I' $cache $source (Join-Path $cache 'simdjson.cpp') '-o' $pending
            if ($LASTEXITCODE) { throw 'simdjson snapshot reader build failed' }
            [IO.File]::Move($pending, $reader, $true)
        } finally {
            $env:TEMP, $env:TMP = $tempBefore, $tmpBefore
            if (Test-Path -LiteralPath $pending) { Remove-Item -LiteralPath $pending }
        }
    }
    $encoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $output = & $reader $snapshotRoot
        if ($LASTEXITCODE) { throw 'simdjson failed to read local PRTS snapshots' }
        ConvertFrom-Json -InputObject ($output -join [char]10) -AsHashtable -DateKind String
    } finally {
        [Console]::OutputEncoding = $encoding
    }
}

$byTitle = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
foreach ($page in (Read-SnapshotMetadata)) {
    if (!$byTitle.TryAdd([string]$page.title, $page)) {
        throw "Duplicate snapshot title: $($page.title)"
    }
}

$pages = [ordered]@{}
$license = $null
foreach ($topic in $config.topics) {
    foreach ($title in $topic.pages) {
        if (!$byTitle.ContainsKey($title)) {
            throw "No local snapshot for '$title'. Restore the snapshot before rebuilding the index."
        }
        $page = $byTitle[$title]
        if (!$license) { $license = [ordered]@{ name = $page.license; url = $page.license_url } }
        if ($page.license -cne $license.name -or $page.license_url -cne $license.url) {
            throw "Conflicting snapshot license: $title"
        }
        if (!$pages.Contains($title)) {
            $pages[$title] = [ordered]@{
                pageid = $page.pageid
                revid = $page.revid
                timestamp = $page.timestamp
                file = $page.file
                topics = @()
                section_count = $page.section_count
                chars = $page.chars
                url = $page.url
            }
        }
        if ($topic.id -cnotin $pages[$title].topics) { $pages[$title].topics += $topic.id }
    }
}
if (!$pages.Count) { throw 'No snapshots to index' }

$index = [ordered]@{
    version = 1
    site = $config.site
    pages = $pages
    aliases = @{}
    missing = @()
    license = $license
    generated_at = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
}
$path = [IO.Path]::GetFullPath($OutputPath)
$pending = "$path.$([Guid]::NewGuid().ToString('N')).tmp"
try {
    $index | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $pending -Encoding utf8NoBOM
    [IO.File]::Move($pending, $path, $true)
} finally {
    if (Test-Path -LiteralPath $pending) { Remove-Item -LiteralPath $pending }
}
