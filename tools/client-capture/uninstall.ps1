# 从游戏目录卸载抓包代理，还原官方 d3dcompiler_47.dll。
#
# 用法：pwsh -File tools\client-capture\uninstall.ps1 -GameDir "D:\Game\Hypergryph Launcher\games\Arknights"

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$GameDir,
    [switch]$NoKill,
    [switch]$KeepIni
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$stateFile = Join-Path $here 'install.state.json'
$backupDir = Join-Path $here 'backup'

$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
$target = Join-Path $GameDir 'd3dcompiler_47.dll'
$orig = Join-Path $GameDir 'd3dcompiler_47_orig.dll'
$ini = Join-Path $GameDir 'd3dcompiler_47.capture.ini'

if (-not $NoKill) {
    foreach ($name in @('Arknights', 'Hypergryph Launcher')) {
        Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object {
            Write-Host "结束进程 $($_.ProcessName) pid=$($_.Id)"
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
        }
    }
}

$restored = $false
if (Test-Path -LiteralPath $orig) {
    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Force }
    Move-Item -LiteralPath $orig -Destination $target
    $restored = $true
    Write-Host "已用 d3dcompiler_47_orig.dll 还原官方 DLL。"
} elseif (Test-Path -LiteralPath $stateFile -and (Test-Path -LiteralPath $backupDir)) {
    # _orig 丢了：从 backup/ 里按 state 记录的 sha 找副本
    $state = Get-Content -LiteralPath $stateFile -Raw | ConvertFrom-Json
    $sha = $state.originalSha256
    $candidate = Get-ChildItem -LiteralPath $backupDir -Filter 'd3dcompiler_47.*.original.dll' -ErrorAction SilentlyContinue |
        Where-Object { -not $sha -or $_.Name -like "*$($sha.Substring(0,12))*" } |
        Select-Object -First 1
    if ($candidate) {
        Copy-Item -LiteralPath $candidate.FullName -Destination $target -Force
        $restored = $true
        Write-Host "已从备份还原官方 DLL：$($candidate.FullName)"
    }
}

if (-not $restored) {
    Write-Warning "没找到可还原的官方 d3dcompiler_47.dll（既无 d3dcompiler_47_orig.dll，也无 backup/ 副本）。当前 $target 可能是代理 DLL，请用官方安装包修复客户端。"
} else {
    $sha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "当前 d3dcompiler_47.dll sha256=$sha"
}

if (-not $KeepIni -and (Test-Path -LiteralPath $ini)) {
    Remove-Item -LiteralPath $ini -Force
    Write-Host "已删除 $ini"
}
if (Test-Path -LiteralPath $stateFile) {
    Remove-Item -LiteralPath $stateFile -Force
}
Write-Host '卸载完成。'
