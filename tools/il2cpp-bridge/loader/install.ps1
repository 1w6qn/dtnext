# 把 il2cpp-bridge 的 d3dcompiler_47 代理加载器装进游戏目录。
#
# 做什么：官方 d3dcompiler_47.dll 改名为 d3dcompiler_47_orig.dll（首次备份到 loader\backup\），
# 代理放到 d3dcompiler_47.dll，桥 DLL 复制到游戏目录（il2cpp_bridge.dll）。
# 启动游戏后代理会把桥 DLL 载入同一进程，桥的 DllMain 起线程 attach 并监听命名管道。
#
# 风险：对客户端做本地改造。ACE 之前实测未拦 d3dcompiler 代理，但官方更新可能改变策略。
# 只在本机测试环境使用；用完务必跑 uninstall.ps1 还原。

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$GameDir,
    [string]$BridgeDll,
    [string]$ProxyDll,
    [string]$ExeName = 'Arknights.exe',
    [switch]$NoKill,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $here))

$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
$exe = Join-Path $GameDir $ExeName
if (-not (Test-Path -LiteralPath $exe)) { throw "游戏目录里没有 $ExeName：$GameDir" }

if (-not $ProxyDll) { $ProxyDll = Join-Path $here 'dist\d3dcompiler_47.dll' }
if (-not $BridgeDll) { $BridgeDll = Join-Path $repoRoot 'target\debug\il2cpp_bridge.dll' }
foreach ($path in @($ProxyDll, $BridgeDll)) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "找不到文件：$path（先跑 loader\build.ps1 和 cargo build -p il2cpp-bridge）"
    }
}
$ProxyDll = (Resolve-Path -LiteralPath $ProxyDll).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path

$target = Join-Path $GameDir 'd3dcompiler_47.dll'
$orig = Join-Path $GameDir 'd3dcompiler_47_orig.dll'
$bridgeTarget = Join-Path $GameDir 'il2cpp_bridge.dll'
$stateFile = Join-Path $here 'install.state.json'
$backupDir = Join-Path $here 'backup'

$proxySha = (Get-FileHash -LiteralPath $ProxyDll -Algorithm SHA256).Hash.ToLowerInvariant()

if ((Test-Path -LiteralPath $target) -and (Test-Path -LiteralPath $orig)) {
    $curSha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($curSha -ne $proxySha -and -not $Force) {
        throw '游戏目录里已有别的代理/orig 组合，先跑 uninstall.ps1 还原。'
    }
} elseif (-not (Test-Path -LiteralPath $target)) {
    throw "游戏目录里没有 d3dcompiler_47.dll，目录结构可能不对：$GameDir"
}

if (-not $NoKill) {
    foreach ($name in @([IO.Path]::GetFileNameWithoutExtension($ExeName), 'Arknights')) {
        Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object {
            Write-Host "结束进程 $($_.ProcessName) pid=$($_.Id)"
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
        }
    }
    Start-Sleep -Milliseconds 300
}

if (-not (Test-Path -LiteralPath $orig)) {
    if (-not (Test-Path -LiteralPath $backupDir)) { New-Item -ItemType Directory -Force -Path $backupDir | Out-Null }
    $origSha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    $backup = Join-Path $backupDir ("d3dcompiler_47.{0}.original.dll" -f $origSha.Substring(0, 12))
    Copy-Item -LiteralPath $target -Destination $backup -Force
    Move-Item -LiteralPath $target -Destination $orig
    Write-Host "已备份官方 DLL：$backup"
} else {
    Write-Host '已存在 d3dcompiler_47_orig.dll，跳过备份。'
}

$copied = $false
for ($i = 0; $i -lt 15; $i++) {
    try {
        Copy-Item -LiteralPath $ProxyDll -Destination $target -Force
        Copy-Item -LiteralPath $BridgeDll -Destination $bridgeTarget -Force
        $copied = $true
        break
    } catch {
        Start-Sleep -Milliseconds 400
    }
}
if (-not $copied) { throw "复制失败（目标被占用）：$target / $bridgeTarget" }

$state = [ordered]@{
    gameDir        = $GameDir
    exe            = $exe
    installedAt    = (Get-Date).ToString('o')
    proxySha256    = $proxySha
    bridgeSha256   = (Get-FileHash -LiteralPath $bridgeTarget -Algorithm SHA256).Hash.ToLowerInvariant()
    originalSha256 = (Get-FileHash -LiteralPath $orig -Algorithm SHA256).Hash.ToLowerInvariant()
}
Set-Content -LiteralPath $stateFile -Value ($state | ConvertTo-Json -Depth 4) -Encoding utf8NoBOM
Write-Host "已安装代理：$target"
Write-Host "已复制桥 DLL：$bridgeTarget"
Write-Host '启动游戏后看 %TEMP%\dtnext-il2cpp-loader.log 与游戏目录 dtnext-recordings/logs/bridge-<pid>.log；用完跑 uninstall.ps1。'
