#requires -Version 7.0
[CmdletBinding()]
param([switch]$BuildOnly, [switch]$Offline, [switch]$Check, [switch]$Test, [switch]$History)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $IsWindows -or $repo -notmatch '^[D-Zd-z]:[\\/]') {
    throw 'GPUI 桌面版需要 Windows 和非 C 盘的仓库。'
}
$tc = if ($env:DTNEXT_GPUI_TOOLCHAIN) { $env:DTNEXT_GPUI_TOOLCHAIN } else {
    Join-Path $HOME '.rustup/toolchains/stable-x86_64-pc-windows-msvc/bin'
}
$cargo = Join-Path $tc 'cargo.exe'
$rustc = Join-Path $tc 'rustc.exe'
if (-not [IO.File]::Exists($cargo) -or -not [IO.File]::Exists($rustc)) {
    throw '缺少 x64 MSVC Rust 工具链。请用 DTNEXT_GPUI_TOOLCHAIN 指向已有工具链的 bin 目录。'
}
$env:CARGO_HOME = Join-Path $repo 'tmp/rust/cargo'
$env:CARGO_TARGET_DIR = Join-Path $repo 'target/gpui'
$env:RUSTC = $rustc
$env:TEMP = Join-Path $repo 'tmp/gpui-build'
$env:TMP = $env:TMPDIR = $env:TEMP
$env:CARGO_HTTP_MULTIPLEXING = 'false'
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '4' }
$null = New-Item -ItemType Directory -Force -Path $env:TEMP
$manifest = Join-Path $repo 'tools/dtnext-gpui/Cargo.toml'
$bin = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/debug/dtnext-gpui.exe'
Push-Location -LiteralPath $repo
try {
    if ($BuildOnly -or $Check -or $Test -or -not [IO.File]::Exists($bin)) {
        $mode = if ($Check) { 'check' } elseif ($Test) { 'test' } else { 'build' }
        $opts = @($mode, '--manifest-path', $manifest, '--target', 'x86_64-pc-windows-msvc')
        if ([IO.File]::Exists((Join-Path $repo 'tools/dtnext-gpui/Cargo.lock'))) { $opts += '--locked' }
        if ($Offline) { $opts += '--offline' }
        & $cargo @opts
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    if (-not $BuildOnly -and -not $Check -and -not $Test) {
        if ($History) { & $bin --history } else { & $bin }
        exit $LASTEXITCODE
    }
} finally { Pop-Location }
