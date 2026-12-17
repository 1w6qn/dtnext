#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$RustVersion,
    [switch]$Offline, [string]$RuntimeZip
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw '本机管理包需要 Windows x64。' }
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$msvc = if ($env:DTNEXT_GPUI_TOOLCHAIN) {
    $env:DTNEXT_GPUI_TOOLCHAIN
} else {
    Join-Path $HOME '.rustup/toolchains/stable-x86_64-pc-windows-msvc/bin'
}
foreach ($file in 'rustc.exe', 'cargo.exe') {
    if (-not [IO.File]::Exists((Join-Path $msvc $file))) {
        throw '缺少 MSVC Rust 工具链，请将 DTNEXT_GPUI_TOOLCHAIN 指向 bin 目录。'
    }
}
$initial = @{}
foreach ($name in 'PATH','CARGO_HOME','RUSTUP_HOME','CARGO_NET_OFFLINE','RUSTC','TEMP','TMP','TMPDIR','GPUI_FXC_PATH') {
    $initial[$name] = [Environment]::GetEnvironmentVariable($name)
}
Push-Location -LiteralPath $repo
try {
    $changes = git status --porcelain=v1 --untracked-files=all
    if ($LASTEXITCODE -ne 0 -or $changes) { throw '请从已提交的干净工作区构建本机管理包。' }
    . (Join-Path $PSScriptRoot '../env.ps1')
    if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
    $env:RUSTC = $null
    $build = Join-Path $PSScriptRoot 'build.ps1'
    & $build -Platform windows-x64-service -Toolchain "$RustVersion-x86_64-pc-windows-gnu" -UseInstalled
    $env:PATH = "$msvc;$env:PATH"
    $env:RUSTC = Join-Path $msvc 'rustc.exe'
    & $build -Platform windows-x64-gpui -Toolchain "$RustVersion-x86_64-pc-windows-msvc" -UseInstalled
    & (Join-Path $PSScriptRoot 'desktop.ps1') -Directory (Join-Path $repo 'target/release-out') -ManagementOnly -Offline:$Offline -RuntimeZip $RuntimeZip
} finally {
    Pop-Location
    foreach ($name in $initial.Keys) { [Environment]::SetEnvironmentVariable($name, $initial[$name]) }
}
