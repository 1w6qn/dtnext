# 把官方客户端抓包代理装进游戏目录。
#
# 做什么：
#   1. 把游戏目录里的官方 d3dcompiler_47.dll 改名为 d3dcompiler_47_orig.dll（首次安装时备份一份到 tools\il2cpp\bridge\capture\backup\）；
#   2. 把 build.ps1 编出的 d3dcompiler_47.dll（代理）放进去；
#   3. 在游戏目录写 d3dcompiler_47.capture.ini（上报地址 + 管理面 token）；
#   4. 记录 state.json，供 uninstall.ps1 精确还原。
#
# 风险：这是对客户端的本地改造。ACE 目前未拦 d3dcompiler 代理（已有实测），但官方更新/反作弊策略
# 变化都可能让客户端无法启动或被判定异常。仅在本机协议对照研究用，装完请用 uninstall.ps1 还原。

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$GameDir,
    [string]$ExeName = 'Arknights.exe',
    [string]$ProxyDll,
    [string]$TokenFile,
    [int]$Port = 8444,
    [string]$Source = 'official-pc',
    [int]$MaxBody = 16384,
    [switch]$NoKill,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = [IO.Path]::GetFullPath("$here/../../../..")

$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
$exe = Join-Path $GameDir $ExeName
if (-not (Test-Path -LiteralPath $exe)) { throw "游戏目录里没有 $ExeName：$GameDir" }

if (-not $ProxyDll) { $ProxyDll = Join-Path $here 'dist\d3dcompiler_47.dll' }
if (-not (Test-Path -LiteralPath $ProxyDll)) { throw "找不到代理 DLL：$ProxyDll（先跑 build.ps1）" }
$ProxyDll = (Resolve-Path -LiteralPath $ProxyDll).Path

$target = Join-Path $GameDir 'd3dcompiler_47.dll'
$orig = Join-Path $GameDir 'd3dcompiler_47_orig.dll'
$ini = Join-Path $GameDir 'd3dcompiler_47.capture.ini'
$stateFile = Join-Path $here 'install.state.json'
$backupDir = Join-Path $here 'backup'

$proxySha = (Get-FileHash -LiteralPath $ProxyDll -Algorithm SHA256).Hash.ToLowerInvariant()

# 已经是代理状态？
if ((Test-Path -LiteralPath $target) -and (Test-Path -LiteralPath $orig)) {
    $curSha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($curSha -eq $proxySha -and -not $Force) {
        Write-Host "游戏目录里已经是同一版代理（sha256=$proxySha），只刷新 ini。"
    } elseif ($curSha -ne $proxySha -and -not $Force) {
        throw "游戏目录里已有代理/orig 组合，且当前 d3dcompiler_47.dll 不是这版代理。先跑 uninstall.ps1 还原，再安装。"
    }
} elseif (-not (Test-Path -LiteralPath $target)) {
    throw "游戏目录里没有 d3dcompiler_47.dll，目录结构可能不对：$GameDir"
}

if (-not $NoKill) {
    $procs = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($ExeName)), 'Arknights','Hypergryph Launcher' -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        Write-Host "结束进程 $($p.ProcessName) pid=$($p.Id)"
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    }
}

# 首次安装：备份原始 DLL（名字换成 _orig，并复制一份到 backup/）
if (-not (Test-Path -LiteralPath $orig)) {
    if (-not (Test-Path -LiteralPath $backupDir)) { New-Item -ItemType Directory -Force -Path $backupDir | Out-Null }
    $origSha = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    $backup = Join-Path $backupDir ("d3dcompiler_47.{0}.original.dll" -f $origSha.Substring(0, 12))
    Copy-Item -LiteralPath $target -Destination $backup -Force
    Move-Item -LiteralPath $target -Destination $orig
    Write-Host "已备份官方 DLL：$orig"
    Write-Host "  副本：$backup"
} else {
    Write-Host "已存在 d3dcompiler_47_orig.dll，跳过备份（保持原状）。"
}

# token
if (-not $TokenFile) { $TokenFile = Join-Path $repoRoot 'run\admin-token' }
if (-not (Test-Path -LiteralPath $TokenFile)) {
    throw "找不到管理面 token 文件：$TokenFile（先用 dtnext 启动一次生成，或用 -TokenFile 指定）"
}
$token = (Get-Content -LiteralPath $TokenFile -Raw).Trim()
if (-not $token) { throw "token 文件是空的：$TokenFile" }

$lines = @(
    '# 官方客户端抓包代理配置（install.ps1 生成）',
    "ingest_host=127.0.0.1",
    "ingest_port=$Port",
    "ingest_path=/admin/v1/capture/ingest",
    "token=$token",
    "source=$Source",
    "max_body=$MaxBody",
    "enabled=1",
    "debug=0"
)
Set-Content -LiteralPath $ini -Value $lines -Encoding utf8NoBOM
Write-Host "已写配置：$ini"

$copied = $false
for ($i = 0; $i -lt 15; $i++) {
    try {
        Copy-Item -LiteralPath $ProxyDll -Destination $target -Force
        $copied = $true
        break
    } catch {
        # 刚被结束的进程可能还没释放 DLL 句柄
        Start-Sleep -Milliseconds 400
    }
}
if (-not $copied) { throw "复制代理 DLL 失败（目标被占用）：$target；确认游戏/启动器已退出后重试。" }
$state = [ordered]@{
    gameDir    = $GameDir
    exe        = $exe
    installedAt = (Get-Date).ToString('o')
    proxySha256 = $proxySha
    originalSha256 = if (Test-Path -LiteralPath $orig) { (Get-FileHash -LiteralPath $orig -Algorithm SHA256).Hash.ToLowerInvariant() } else { $null }
    ini        = $ini
}
Set-Content -LiteralPath $stateFile -Value ($state | ConvertTo-Json -Depth 4) -Encoding utf8NoBOM
Write-Host "已安装代理 DLL：$target"

Write-Host ''
Write-Host '接下来：'
Write-Host '  1) 启动 dtnext（管理面在 127.0.0.1:8444，抓包页 http://127.0.0.1:8444/console）'
Write-Host '  2) 启动游戏（建议从官方启动器进，登录后才有网络流量）'
Write-Host '  3) 看日志 %TEMP%\dtnext-client-capture.log；抓包页来源选「官方客户端」'
Write-Host '  4) 用完跑 uninstall.ps1 还原'
