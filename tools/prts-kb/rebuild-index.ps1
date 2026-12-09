param(
    [string]$OutputPath = (Join-Path $PSScriptRoot '../../data/prts/index.json')
)

$ErrorActionPreference = 'Stop'
$snapshotRoot = Join-Path $PSScriptRoot '../../data/prts/pages'
$config = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'pages.json') -Raw -Encoding utf8 |
    ConvertFrom-Json -AsHashtable
if ($config.version -ne 1) { throw 'Unexpected page catalog version' }

$byTitle = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
foreach ($file in Get-ChildItem -LiteralPath $snapshotRoot -File -Filter '*.json') {
    $page = Get-Content -LiteralPath $file.FullName -Raw -Encoding utf8 |
        ConvertFrom-Json -AsHashtable -DateKind String
    if ([string]::IsNullOrEmpty($page.title) -or !$page.pageid -or !$page.revid -or
        $page.text -isnot [string] -or $page.sections -isnot [array]) {
        throw "Invalid snapshot: $($file.Name)"
    }
    if (!$byTitle.TryAdd([string]$page.title, @{ file = $file.Name; snapshot = $page })) {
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
        $entry = $byTitle[$title]
        $page = $entry.snapshot
        if (!$license) { $license = [ordered]@{ name = $page.license; url = $page.license_url } }
        if ($page.license -cne $license.name -or $page.license_url -cne $license.url) {
            throw "Conflicting snapshot license: $title"
        }
        if (!$pages.Contains($title)) {
            $chars = 0
            foreach ($rune in $page.text.EnumerateRunes()) { $chars++ }
            $pages[$title] = [ordered]@{
                pageid = $page.pageid
                revid = $page.revid
                timestamp = $page.timestamp
                file = $entry.file
                topics = @()
                section_count = $page.sections.Count
                chars = $chars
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
