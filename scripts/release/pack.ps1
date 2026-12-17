#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-service','windows-x64-gpui','linux-x64')][string]$Platform,
    [Parameter(Mandatory)][ValidatePattern('^(git-[a-f0-9]{12}|v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*))$')][string]$Label,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit,
    [Parameter(Mandatory)][ValidatePattern('^rustc [0-9]+\.[0-9]+\.[0-9]+.*$')][string]$Rustc,
    [Parameter(Mandatory)][ValidateSet('x86_64-pc-windows-gnu','x86_64-pc-windows-msvc','x86_64-unknown-linux-gnu')][string]$Target,
    [Parameter(Mandatory)][ValidateSet('production','release','ci')][string]$Profile,
    [Parameter(Mandatory)][System.Collections.IDictionary[]]$Artifacts,
    [switch]$Dirty
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if ($IsWindows -and $repo -notmatch '^[D-Zd-z]:[\\/]') { throw 'Windows 发布打包需要非 C 盘工作区。' }
$matrix = @(& (Join-Path $PSScriptRoot 'components.ps1') $Platform)
. (Join-Path $PSScriptRoot 'archive.ps1')
$targetRoot = Join-Path (Get-ReleaseBuildDirectory $repo $Platform) "$Target/$Profile"
$expectedIds = @($matrix | ForEach-Object Id)
if ($Artifacts.Count -ne $expectedIds.Count) { throw 'Missing or extra package components.' }
$components = [Collections.Generic.List[object]]::new()
$builtAt = [DateTimeOffset]::UtcNow.ToString('o',[Globalization.CultureInfo]::InvariantCulture)
$manifest = [ordered]@{
    schema=1; release=$Label; commit=$Commit; dirty=[bool]$Dirty; platform=$Platform
    target=$Target; profile=$Profile; rustc=$Rustc; builtAt=$builtAt; components=$components
}
Write-ReleasePackage $manifest {
    param($stage)
    foreach ($rule in $matrix) {
        $matched = @($Artifacts | Where-Object { $_['id'] -ceq $rule.Id })
        if ($matched.Count -ne 1 -or $matched[0]['destination'] -cne $rule.Path) { throw "Invalid component mapping: $($rule.Id)" }
        $item = $matched[0]
        $want = [IO.Path]::GetFullPath((Join-Path $targetRoot $rule.File))
        if ([IO.Path]::GetFullPath($item['source']) -cne $want) { throw "Artifact must come from the build target: $want" }
        $file = Get-Item -LiteralPath $want
        if ($file.PSIsContainer -or $file.Length -lt 4 -or $file.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            throw "Invalid build artifact: $want"
        }
        $magic = [byte[]]::new(4)
        $reader = [IO.File]::OpenRead($want)
        try { if ($reader.Read($magic,0,4) -ne 4) { throw "Unreadable binary header: $want" } }
        finally { $reader.Dispose() }
        $wantedMagic = if ($Platform.StartsWith('windows-')) { '4D5A' } else { '7F454C46' }
        if (-not [Convert]::ToHexString($magic).StartsWith($wantedMagic,[StringComparison]::Ordinal)) {
            throw "Unexpected binary format: $want"
        }
        $version = $item['version']
        if ($version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+([+-][A-Za-z0-9.+-]+)?$') { throw "Invalid version on $($rule.Id)" }
        $dest = Join-Path $stage $rule.Path
        [void][IO.Directory]::CreateDirectory((Split-Path $dest -Parent))
        Copy-Item -LiteralPath $want -Destination $dest
        if (-not $IsWindows -and -not $Platform.StartsWith('windows-')) {
            chmod a+rx $dest
            if ($LASTEXITCODE -ne 0) { throw "Could not set executable permissions on $($rule.Path)" }
        }
        $hash = (Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash.ToLowerInvariant()
        $stamp = [ordered]@{
            schema=1; id=$rule.Id; sha256=$hash; size=(Get-Item -LiteralPath $dest).Length
            version=$version; commit=$Commit; dirty=[bool]$Dirty; builtAt=$builtAt
            release=$Label; target=$Target; profile=$Profile
        }
        $sidecar = "$dest.version.json"
        $stamp | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $sidecar -Encoding utf8
        $stampInfo = [ordered]@{ file=$rule.Path }
        foreach ($key in $stamp.Keys) { $stampInfo[$key] = $stamp[$key] }
        $components.Add($stampInfo)
    }
    foreach ($legal in @('LICENSE','NOTICE.md','THIRD_PARTY.md')) {
        Copy-Item -LiteralPath (Join-Path $repo $legal) -Destination (Join-Path $stage $legal)
    }
}
