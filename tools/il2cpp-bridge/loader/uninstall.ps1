# 还原 install.ps1 的改动：结束游戏进程、恢复官方 d3dcompiler_47.dll、删掉桥 DLL 与 state。
[CmdletBinding()]
param(
    [string]$GameDir,
    [string]$ExeName = 'Arknights.exe'
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$stateFile = Join-Path $here 'install.state.json'

if (-not $GameDir -and (Test-Path -LiteralPath $stateFile)) {
    $GameDir = (Get-Content -LiteralPath $stateFile -Raw | ConvertFrom-Json).gameDir
}
if (-not $GameDir) { throw '需要 -GameDir，或先用 install.ps1 装过（有 install.state.json）' }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path

foreach ($name in @([IO.Path]::GetFileNameWithoutExtension($ExeName), 'Arknights')) {
    Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object {
        Write-Host "结束进程 $($_.ProcessName) pid=$($_.Id)"
        Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
    }
}
Start-Sleep -Milliseconds 400

$target = Join-Path $GameDir 'd3dcompiler_47.dll'
$orig = Join-Path $GameDir 'd3dcompiler_47_orig.dll'
$bridgeTarget = Join-Path $GameDir 'il2cpp_bridge.dll'

$restored = $false
for ($i = 0; $i -lt 15; $i++) {
    try {
        if (Test-Path -LiteralPath $orig) {
            Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
            Move-Item -LiteralPath $orig -Destination $target -Force
        }
        if (Test-Path -LiteralPath $bridgeTarget) { Remove-Item -LiteralPath $bridgeTarget -Force }
        $restored = $true
        break
    } catch {
        Start-Sleep -Milliseconds 400
    }
}
if (-not $restored) { throw '还原失败（文件被占用），确认游戏与启动器都已退出后重试。' }
if (Test-Path -LiteralPath $stateFile) { Remove-Item -LiteralPath $stateFile -Force }

if (Test-Path -LiteralPath $target) {
    $sha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "已还原：$target"
    Write-Host "  sha256=$sha"
} else {
    Write-Host '警告：游戏目录里没有 d3dcompiler_47.dll，请从 loader\backup\ 手动恢复。'
}
