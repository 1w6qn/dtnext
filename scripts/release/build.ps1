#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-gpui','linux-x64')][string]$Platform,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+-x86_64-(pc-windows-(gnu|msvc)|unknown-linux-gnu)$')][string]$Toolchain
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if ($IsWindows -and $repo -notmatch '^[D-Zd-z]:[\\/]') { throw 'Windows 发布构建需要非 C 盘工作区。' }
$target = switch ($Platform) {
    'windows-x64-core' { 'x86_64-pc-windows-gnu' }
    'windows-x64-gpui' { 'x86_64-pc-windows-msvc' }
    'linux-x64' { 'x86_64-unknown-linux-gnu' }
}
if (-not $Toolchain.EndsWith("-$target",[StringComparison]::Ordinal) -or ($IsWindows -ne $Platform.StartsWith('windows-'))) {
    throw "Toolchain or host OS does not match $Platform."
}
function Assert-Exit([string]$Phase) {
    if ($LASTEXITCODE -ne 0) { throw "$Phase failed (exit $LASTEXITCODE)." }
}
$matrix = & (Join-Path $PSScriptRoot 'components.ps1') $Platform
Push-Location -LiteralPath $repo
try {
    $commit = (git rev-parse HEAD).Trim()
    Assert-Exit 'Read Git commit'
    if ($commit -cnotmatch '^[a-f0-9]{40}$') { throw 'Invalid Git commit ID.' }
    $dirty = @(git status --porcelain=v1 --untracked-files=all).Count -ne 0
    Assert-Exit 'Check checkout cleanliness'
    if ($env:GITHUB_ACTIONS -ceq 'true' -and $dirty) { throw 'CI checkout is not clean.' }
    $label = "git-$($commit.Substring(0,12))"
    if ($env:GITHUB_ACTIONS -ceq 'true' -and $env:GITHUB_REF_TYPE -ceq 'tag') {
        $label = $env:GITHUB_REF_NAME
        if ($label -cnotmatch '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
            throw 'Release tags must be stable vMAJOR.MINOR.PATCH.'
        }
    }
    $cargoArgs = @("+$Toolchain")
    $rustc = (& rustc @cargoArgs --version).Trim()
    Assert-Exit 'Read Rust compiler version'
    $manifest = if ($Platform -ceq 'windows-x64-gpui') { 'tools/dtnext-gpui/Cargo.toml' } else { 'Cargo.toml' }
    $lockfile = if ($Platform -ceq 'windows-x64-gpui') { 'tools/dtnext-gpui/Cargo.lock' } else { 'Cargo.lock' }
    if (-not (Test-Path -LiteralPath $lockfile -PathType Leaf)) {
        throw "Missing Cargo.lock for $manifest."
    }
    $metaJson = (& cargo @cargoArgs metadata --manifest-path $manifest --format-version 1 --no-deps --locked) -join [Environment]::NewLine
    Assert-Exit 'Read Cargo metadata'
    $metadata = $metaJson | ConvertFrom-Json -AsHashtable
    $buildDir = Join-Path $repo "target/release-ci/$Platform"
    $env:TEMP = $env:TMP = $env:TMPDIR = Join-Path $buildDir 'tmp'
    [void][IO.Directory]::CreateDirectory($env:TEMP)
    $profile = if ($Platform -ceq 'windows-x64-gpui') { 'release' } else { 'production' }
    $packages = @($matrix | ForEach-Object Package | Select-Object -Unique)
    $argsForBuild = @('build','--locked','--manifest-path',$manifest,'--target',$target,
        '--target-dir',$buildDir,'--profile',$profile)
    foreach ($package in $packages) { $argsForBuild += @('-p',$package) }
    $features = @(foreach ($row in $matrix) {
        foreach ($feature in $row.Features) { "$($row.Package)/$feature" }
    }) | Select-Object -Unique
    if ($features) { $argsForBuild += @('--features',($features -join ',')) }
    & cargo @cargoArgs @argsForBuild
    Assert-Exit 'Cargo build'
    $artifacts = foreach ($row in $matrix) {
        $packageMeta = @($metadata['packages'] | Where-Object { $_['name'] -ceq $row.Package })
        if ($packageMeta.Count -ne 1) { throw "Missing or ambiguous Cargo package $($row.Package)." }
        $source = Join-Path $buildDir "$target/$profile/$($row.File)"
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing compiled artifact: $source" }
        if ($row.CheckHelp) {
            & $source --help | Out-Null
            Assert-Exit "Run $($row.File) --help"
        }
        [ordered]@{ id=$row.Id; source=$source; destination=$row.Path; version=$packageMeta[0]['version'] }
    }
    & (Join-Path $PSScriptRoot 'pack.ps1') -Platform $Platform -Label $label -Commit $commit -Rustc $rustc -Target $target -Profile $profile -Artifacts $artifacts -Dirty:$dirty
} finally {
    Pop-Location
}
