#requires -Version 7.0
[CmdletBinding()]
param(
    [switch]$BuildOnly, [switch]$Offline, [switch]$Check, [switch]$History,
    [string]$GameDir, [string]$InstallStatePath, [string]$Package, [string]$ServerExe,
    [string]$AssetRoot, [string]$HistoryRoot, [string]$MainWorkDir,
    [ValidateRange(5,180)][int]$StartupTimeoutSeconds = 45,
    [string]$ReleaseRoot, [switch]$Maxed, [string]$RegulationPath,
    [ValidateRange(1024,65535)][int]$GamePort = 18443,
    [ValidateRange(1024,65535)][int]$ManagePort = 18444
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/desktop/volume.ps1')
if (-not (Test-DesktopLocalVolume $repo)) { throw 'GPUI 桌面版需要 Windows 本机磁盘。' }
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
foreach ($key in @('GameDir','InstallStatePath','Package','ServerExe','AssetRoot','HistoryRoot','MainWorkDir','ReleaseRoot','RegulationPath')) {
    $value = Get-Variable -Name $key -ValueOnly
    if ($value) {
        $resolved = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($value)
        if (-not (Test-DesktopLocalVolume $resolved)) { throw "$key 需要本机磁盘路径。" }
        $resolved = (Resolve-Path -LiteralPath $resolved).Path
        [Environment]::SetEnvironmentVariable("DTNEXT_GUI_$($key.ToUpperInvariant())", $resolved)
    } else {
        [Environment]::SetEnvironmentVariable("DTNEXT_GUI_$($key.ToUpperInvariant())", $null)
    }
}
$env:DTNEXT_GUI_STARTUPTIMEOUTSECONDS = [string]$StartupTimeoutSeconds
$env:DTNEXT_GUI_MAXED = [string][int][bool]$Maxed
$env:DTNEXT_GUI_GAMEPORT = [string]$GamePort
$env:DTNEXT_GUI_MANAGEPORT = [string]$ManagePort
Push-Location -LiteralPath $repo
try {
    if ($BuildOnly -or $Check -or -not [IO.File]::Exists($bin)) {
        . (Join-Path $PSScriptRoot 'lib/gpui-fxc.ps1')
        Initialize-GpuiShaderCompiler
        $mode = if ($Check) { 'check' } else { 'build' }
        $opts = @($mode, '--manifest-path', $manifest, '--target', 'x86_64-pc-windows-msvc')
        if ([IO.File]::Exists((Join-Path $repo 'tools/dtnext-gpui/Cargo.lock'))) { $opts += '--locked' }
        if ($Offline) { $opts += '--offline' }
        if ($Check) {
            & $cargo @opts
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } else {
            . (Join-Path $PSScriptRoot 'lib/desktop/tool-build.ps1')
            $code = Invoke-VersionedCargo -Repo $repo -Cargo $cargo -CargoArguments $opts
            if ($code -ne 0) { exit $code }
        }
    }
    if (-not $BuildOnly -and -not $Check) {
        $options = @{ FilePath = $bin; WorkingDirectory = $repo; PassThru = $true }
        if ($History) { $options.ArgumentList = '--history' }
        $process = Start-Process @options
        $process.WaitForExit()
        exit $process.ExitCode
    }
} finally { Pop-Location }
