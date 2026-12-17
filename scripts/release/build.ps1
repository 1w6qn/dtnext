#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-service','windows-x64-gpui','linux-x64')][string]$Platform,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+-x86_64-(pc-windows-(gnu|msvc)|unknown-linux-gnu)$')][string]$Toolchain,
    [switch]$UseInstalled,
    [switch]$Check
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'archive.ps1')
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if ($IsWindows -and $repo -notmatch '^[D-Zd-z]:[\\/]') { throw 'Windows 发布构建需要非 C 盘工作区。' }
$target = switch ($Platform) {
    'windows-x64-core' { 'x86_64-pc-windows-gnu' }
    'windows-x64-service' { 'x86_64-pc-windows-gnu' }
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
if ($Platform -ceq 'windows-x64-gpui') {
    . (Join-Path $PSScriptRoot '../lib/gpui-fxc.ps1')
    Initialize-GpuiShaderCompiler
}
Push-Location -LiteralPath $repo
try {
    $cargoArgs = @("+$Toolchain")
    if ($UseInstalled) {
        if ($env:GITHUB_ACTIONS -ceq 'true') { throw 'CI requires the pinned rustup toolchain.' }
        $cargoArgs = @()
        $versionInfo = & rustc -Vv
        Assert-Exit 'Read installed Rust toolchain'
        if ($versionInfo -cnotcontains "host: $target" -or $versionInfo -cnotcontains "release: $($Toolchain.Split('-')[0])") {
            throw "The installed compiler does not match $Toolchain."
        }
        if ($env:RUSTC -and (Get-Command $env:RUSTC).Source -ne (Get-Command rustc).Source) {
            throw 'RUSTC and PATH select different compilers.'
        }
    }
    $manifest = if ($Platform -ceq 'windows-x64-gpui') { 'tools/dtnext-gpui/Cargo.toml' } else { 'Cargo.toml' }
    $lockfile = if ($Platform -ceq 'windows-x64-gpui') { 'tools/dtnext-gpui/Cargo.lock' } else { 'Cargo.lock' }
    if (-not (Test-Path -LiteralPath $lockfile -PathType Leaf)) {
        throw "Missing Cargo.lock for $manifest."
    }
    $buildDir = Get-ReleaseBuildDirectory $repo $Platform
    $env:TEMP = $env:TMP = $env:TMPDIR = Join-Path $buildDir 'tmp'
    [void][IO.Directory]::CreateDirectory($env:TEMP)
    $packages = @($matrix | ForEach-Object Package | Select-Object -Unique)
    $options = @('--locked','--manifest-path',$manifest,'--target',$target,'--target-dir',$buildDir)
    foreach ($package in $packages) { $options += @('-p',$package) }
    $features = @(foreach ($row in $matrix) {
        foreach ($feature in $row.Features) { "$($row.Package)/$feature" }
    }) | Select-Object -Unique
    if ($features) { $options += @('--features',($features -join ',')) }
    if ($Check) {
        & cargo @cargoArgs check @options
        Assert-Exit 'Cargo check'
        return
    }

    $commit = (git rev-parse HEAD).Trim()
    Assert-Exit 'Read Git commit'
    if ($commit -cnotmatch '^[a-f0-9]{40}$') { throw 'Invalid Git commit ID.' }
    $dirty = @(git status --porcelain=v1 --untracked-files=all).Count -ne 0
    Assert-Exit 'Check checkout cleanliness'
    if ($env:GITHUB_ACTIONS -ceq 'true' -and $dirty) { throw 'CI checkout is not clean.' }
    $label = Get-ReleaseLabel $commit
    $rustc = (& rustc @cargoArgs --version).Trim()
    Assert-Exit 'Read Rust compiler version'
    $metaJson = (& cargo @cargoArgs metadata --manifest-path $manifest --format-version 1 --no-deps --locked) -join [Environment]::NewLine
    Assert-Exit 'Read Cargo metadata'
    $metadata = $metaJson | ConvertFrom-Json -AsHashtable
    $profile = if ($Platform -ceq 'windows-x64-gpui') { 'release' } else { 'production' }
    & cargo @cargoArgs build @options --profile $profile
    Assert-Exit 'Cargo build'
    if ($Platform -ceq 'windows-x64-gpui') {
        # Independent native bootstrap: display recovery instructions even if
        # the app's dynamic C++ runtime or the script engine is absent.
        $launcher = Join-Path $buildDir "$target/$profile/DoctorateNext.exe"
        & rustc @cargoArgs --edition 2024 --target $target -C opt-level=s -C target-feature=+crt-static -C panic=abort -C strip=symbols -C link-arg=/Brepro -o $launcher scripts/release/desktop/launcher.rs
        Assert-Exit 'Native desktop launcher'
    }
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
    if ((git rev-parse HEAD) -cne $commit) { throw 'Checkout changed during build. Rebuild before packaging.' }
    if (-not $dirty) {
        $dirty = @(git status --porcelain=v1 --untracked-files=all).Count -ne 0
        Assert-Exit 'Recheck checkout cleanliness'
        if ($dirty) { throw 'Working tree changed during build. Rebuild before packaging.' }
    }
    & (Join-Path $PSScriptRoot 'pack.ps1') -Platform $Platform -Label $label -Commit $commit -Rustc $rustc -Target $target -Profile $profile -Artifacts $artifacts -Dirty:$dirty
} finally {
    Pop-Location
}
