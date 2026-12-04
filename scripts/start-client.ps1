#requires -Version 7.0
<#
.SYNOPSIS
选择官服或本机私服后启动 PC 客户端；切换前必须正常退出游戏。
.DESCRIPTION
Private 复用 start-client-service.ps1 的构建、独立存档和服务就绪检查。
Official 只关闭 local-service，保留其它插件与官方 SDK 配置，不启动本机服务。
ConfigureOnly 仅保存所选模式，不构建、不启动服务或游戏。
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)][ValidateSet('Official', 'Private', 'History')][string]$Mode = 'Private',
    [switch]$ConfigureOnly,
    [switch]$HistoryResources,
    [switch]$UseRunningService,
    [switch]$PassThru,
    [string]$GameDir,
    [string]$InstallStatePath,
    [string]$WorkDir,
    [ValidateRange(1024, 65535)][int]$Port = 8443,
    [ValidateRange(1024, 65535)][int]$ManagePort = 8444,
    [ValidateSet('single', 'dev')][string]$AuthMode = 'single',
    [switch]$ServiceOnly,
    [switch]$EnableSaveImport,
    [string]$SeedSave,
    [string]$Package,
    [string]$VoucherPath,
    [string]$BuildTargetDir,
    [string]$ServerExe,
    [string]$BridgeDll,
    [string]$BridgeExe,
    [switch]$SkipBuild,
    [ValidateRange(5, 180)][int]$StartupTimeoutSeconds = 45,
    [long]$FrozenTime,
    [string]$CustomContent
)
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'lib/ClientLaunch.psm1') -Scope Local
$gameRunningMessage = '游戏正在运行。请正常退出客户端后切换官服／私服；未结束任何进程。'
$repo = Split-Path -Parent $PSScriptRoot
$loader = Join-Path $repo 'tools/il2cpp-bridge/loader'

if ($Mode -eq 'History') {
    $forward = @{}
    foreach ($key in $PSBoundParameters.Keys) {
        if ($key -notin @('Mode', 'GameDir', 'InstallStatePath', 'Package', 'ServerExe', 'StartupTimeoutSeconds')) {
            throw "历史活动入口不接受参数 $key；请在窗口中选择期次和存档。"
        }
        if ($key -ne 'Mode') { $forward[$key] = $PSBoundParameters[$key] }
    }
    & (Join-Path $PSScriptRoot 'start-history.ps1') @forward
    return
}
if ($HistoryResources -and $Mode -ne 'Private') {
    throw '历史资源只可用于本机私服。'
}
if ($PassThru -and (-not $HistoryResources -or $ConfigureOnly)) {
    throw 'PassThru 仅用于通过漫游启动器实际启动客户端。'
}
if ($UseRunningService -and ($Mode -ne 'Private' -or $ConfigureOnly -or $HistoryResources)) {
    throw 'UseRunningService 仅用于启动已运行的常规本机私服客户端。'
}
Assert-ClientGameClosed $gameRunningMessage
if ($Mode -eq 'Official' -or $ConfigureOnly -or $UseRunningService) {
    $privateOnly = @('ManagePort', 'AuthMode', 'ServiceOnly', 'EnableSaveImport', 'SeedSave', 'Package', 'CustomContent', 'VoucherPath', 'BuildTargetDir', 'ServerExe',
        'BridgeDll', 'BridgeExe', 'SkipBuild', 'StartupTimeoutSeconds', 'FrozenTime')
    if ($Mode -eq 'Official') { $privateOnly += 'Port' }
    foreach ($key in $privateOnly) {
        if ($PSBoundParameters.ContainsKey($key)) {
            throw ("参数 $key 仅适用于启动私服；当前模式不会使用该参数。")
        }
    }
}
if (-not $InstallStatePath) { $InstallStatePath = Join-Path $loader 'install.state.json' }
$InstallStatePath = (Resolve-Path -LiteralPath $InstallStatePath).Path
$install = Get-Content -LiteralPath $InstallStatePath -Raw | ConvertFrom-Json -AsHashtable
if (-not $GameDir) { $GameDir = $install.gameDir }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
if ($GameDir -ne (Resolve-Path -LiteralPath $install.gameDir).Path) {
    throw '游戏目录与桥安装状态不匹配；自定义目录须同时提供对应的 InstallStatePath。'
}
$gameExe = Join-Path $GameDir 'Arknights.exe'
if (-not (Test-Path -LiteralPath $gameExe -PathType Leaf)) { throw ('找不到客户端：' + $gameExe) }
$pluginPath = Join-Path $GameDir 'dtnext-plugins.json'
if ($env:DTNEXT_PLUGIN_CONFIG -and [IO.Path]::GetFullPath($env:DTNEXT_PLUGIN_CONFIG) -ne $pluginPath) {
    throw 'DTNEXT_PLUGIN_CONFIG 指向其它配置文件，请先清除该环境变量后切换。'
}

if ($Mode -eq 'Private' -and -not $ConfigureOnly -and -not $HistoryResources -and -not $UseRunningService) {
    $forward = @{}
    foreach ($key in $PSBoundParameters.Keys) {
        if ($key -notin @('Mode', 'ConfigureOnly', 'HistoryResources')) { $forward[$key] = $PSBoundParameters[$key] }
    }
    & (Join-Path $PSScriptRoot 'start-client-service.ps1') @forward
    return
}

Assert-ClientUpdateComplete $loader
if ($HistoryResources -or $UseRunningService) {
    try {
        $assetVersion = Invoke-RestMethod -Uri "http://127.0.0.1:${Port}/config/prod/official/Windows/version" -TimeoutSec 5 -MaximumRedirection 0 -NoProxy
        if ($assetVersion.clientVersion -notmatch '^\d+(\.\d+)+$' -or
            $assetVersion.resVersion -notmatch '^[A-Za-z0-9_-]{1,80}$') { throw '版本响应无效' }
    } catch {
        throw "本机 $Port 没有可用的 Windows 资源版本；未改客户端配置。"
    }
}
# A switched profile still loads the installed bridge. Verify the proxy pair
# before editing configuration or launching, just as the private entry does.
foreach ($file in @(
    @{ name = 'd3dcompiler_47.dll'; hash = $install.proxySha256 },
    @{ name = 'd3dcompiler_47_orig.dll'; hash = $install.originalSha256 }
)) {
    $path = Join-Path $GameDir $file.name
    if (-not $file.hash -or -not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-ClientFileHash $path) -ne $file.hash) {
        throw ('客户端 DLL 与桥安装记录不匹配：' + $file.name)
    }
}
$bridgePath = Join-Path $GameDir 'il2cpp_bridge.dll'
if (-not (Test-Path -LiteralPath $bridgePath -PathType Leaf)) {
    throw '缺少已安装的 il2cpp_bridge.dll。'
}
if ($HistoryResources -and (-not $install.bridgeSha256 -or (Get-ClientFileHash $bridgePath) -ne $install.bridgeSha256 -or
    (Get-Item -LiteralPath $bridgePath).Length -gt 64MB -or
    -not [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($bridgePath)).Contains('historyResources'))) {
    throw '已安装的桥与记录不符，或不支持历史资源；未改客户端配置。'
}
if (-not $WorkDir) { $WorkDir = Join-Path $repo 'run/client-service' }
$WorkDir = [IO.Path]::GetFullPath($WorkDir)
$configExisted = Test-Path -LiteralPath $pluginPath
$beforeHash = if ($configExisted) { Get-ClientFileHash $pluginPath } else { $null }
$config = if ($configExisted) {
    try { Get-Content -LiteralPath $pluginPath -Raw | ConvertFrom-Json -AsHashtable -NoEnumerate }
    catch { throw '现有插件配置无法解析，原文件保留，未启动游戏。' }
} else { @{ version = 1; plugins = @{} } }
if ($config -isnot [System.Collections.IDictionary] -or
    ($config.version -isnot [int] -and $config.version -isnot [long]) -or $config.version -ne 1 -or
    $config.plugins -isnot [System.Collections.IDictionary]) {
    throw '现有插件配置结构不兼容，原文件保留，未启动游戏。'
}
$local = $config.plugins['local-service']
if ($config.plugins.Contains('local-service') -and $local -isnot [System.Collections.IDictionary]) {
    throw 'local-service 插件配置分组无效，原文件保留，未启动游戏。'
}
$enabled = $Mode -eq 'Private'
$changed = if ($enabled) {
    -not $local -or $local.enabled -isnot [bool] -or -not $local.enabled -or
        ($local.port -isnot [int] -and $local.port -isnot [long]) -or $local.port -ne $Port -or
        ($local.historyResources -eq $true) -ne [bool]$HistoryResources
} else {
    $null -ne $local -and $local.Contains('enabled') -and
        ($local.enabled -isnot [bool] -or $local.enabled)
}
if ($changed) {
    if ($null -eq $local) { $local = @{}; $config.plugins['local-service'] = $local }
    $local.enabled = $enabled
    if ($enabled) { $local.port = $Port; $local.historyResources = [bool]$HistoryResources }
}
$state = [ordered]@{
    mode = $Mode; status = 'prepared'; gameExe = $gameExe; pluginConfigPath = $pluginPath
    configChanged = [bool]$changed; configBackup = $null; gamePid = $null
}
New-Item -ItemType Directory -Force -Path (Join-Path $WorkDir 'backups') | Out-Null
$appliedHash = $null
try {
    if ($changed) {
        if ($configExisted) {
            $state.configBackup = Join-Path $WorkDir ('backups/dtnext-plugins.' + $beforeHash + '.json')
            if (-not (Test-Path -LiteralPath $state.configBackup)) {
                Copy-Item -LiteralPath $pluginPath -Destination $state.configBackup
            }
            if ((Get-ClientFileHash $state.configBackup) -ne $beforeHash) { throw '原插件配置备份校验失败。' }
        }
        Assert-ClientGameClosed $gameRunningMessage
        Assert-ClientUpdateComplete $loader
        if ((Test-Path -LiteralPath $pluginPath) -ne $configExisted -or
            ($configExisted -and (Get-ClientFileHash $pluginPath) -ne $beforeHash)) {
            throw '插件配置已被其它来源修改，取消切换，请核对后重试。'
        }
        Write-ClientAtomicText $pluginPath ($config | ConvertTo-Json -Depth 100)
        $appliedHash = Get-ClientFileHash $pluginPath
    }
    $state.pluginConfigSha256 = if (Test-Path -LiteralPath $pluginPath) { Get-ClientFileHash $pluginPath } else { $null }
    if ($ConfigureOnly) {
        $state.status = 'configured'
    } else {
        Assert-ClientGameClosed $gameRunningMessage
        Assert-ClientUpdateComplete $loader
        $game = Start-Process -FilePath $gameExe -WorkingDirectory $GameDir -PassThru
        $state.gamePid = $game.Id
        $state.status = 'game-started-awaiting-client-verification'
    }
} catch {
    if ($appliedHash -and -not (Test-ClientGameRunning) -and
        (Test-Path -LiteralPath $pluginPath) -and (Get-ClientFileHash $pluginPath) -eq $appliedHash) {
        if ($configExisted) { Write-ClientAtomicText $pluginPath ([IO.File]::ReadAllText($state.configBackup)) }
        else { Remove-Item -LiteralPath $pluginPath }
    }
    throw
}
$state.updatedAt = (Get-Date).ToString('o')
$statePath = Join-Path $WorkDir 'switch.state.json'
try { Write-ClientAtomicText $statePath ($state | ConvertTo-Json -Depth 8) }
catch {
    if (-not $PassThru) { throw }
    Write-Warning "客户端已启动，但未写入切换状态：$($_.Exception.Message)"
}
if ($PassThru) {
    return [pscustomobject]@{ Game = $game; Switch = $state; ConfigExisted = $configExisted }
}
$label = if ($enabled) { '私服（本机 DoctorateNext）' } else { '官服（原生登录与服务地址）' }
Write-Output ('已选择' + $label + $(if ($ConfigureOnly) { '；未启动游戏。' } else { '；客户端已启动。' }))
Write-Output ('切换状态：' + $statePath)
