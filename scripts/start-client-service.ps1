#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateRange(1024, 65535)][int]$Port = 8443,
    [ValidateRange(1024, 65535)][int]$ManagePort = 8444,
    [ValidateSet('single', 'dev')][string]$AuthMode = 'single',
    [switch]$ServiceOnly,
    [switch]$EnableSaveImport,
    [string]$GameDir,
    [string]$SeedSave = 'D:/develop/DoctorateTs/data/user/databases/1.json',
    [string]$Package,
    [string]$VoucherPath,
    [string]$AutoChessRegulationPath,
    [string]$WorkDir,
    [string]$InstallStatePath,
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
$AuthMode = $AuthMode.ToLowerInvariant()
$repo = Split-Path -Parent $PSScriptRoot
$loader = Join-Path $repo 'tools/il2cpp-bridge/loader'
if ($Port -eq $ManagePort) { throw '游戏端口与管理端口必须不同。' }
if (-not $WorkDir) { $WorkDir = Join-Path $repo 'run/client-service' }
if (-not $BuildTargetDir) { $BuildTargetDir = Join-Path $repo 'target/client-service-build' }
if (-not $InstallStatePath) { $InstallStatePath = Join-Path $loader 'install.state.json' }
$BuildTargetDir = [IO.Path]::GetFullPath($BuildTargetDir)

function Assert-GameClosed {
    if (Get-Process Arknights -ErrorAction SilentlyContinue) {
        throw '游戏正在运行。请正常退出后重试；本脚本不会结束游戏进程。'
    }
}
function Hash([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Write-Atomic([string]$Path, [string]$Text) {
    $temp = $Path + '.' + $PID + '.tmp'
    try {
        [IO.File]::WriteAllText($temp, $Text, [Text.UTF8Encoding]::new($false))
        if (Test-Path -LiteralPath $Path) {
            for ($attempt = 0; ; $attempt++) {
                try {
                    [IO.File]::Replace($temp, $Path, [System.Management.Automation.Language.NullString]::Value)
                    break
                } catch [IO.IOException] {
                    # These Windows errors leave both file names intact for another attempt.
                    $hresult = $_.Exception.GetBaseException().HResult
                    if (-not $IsWindows -or $attempt -ge 5 -or $hresult -notin @(0x80070020, 0x80070497)) { throw }
                    Start-Sleep -Milliseconds 100
                }
            }
        } else {
            [IO.File]::Move($temp, $Path)
        }
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}
function Toml-String([string]$Value) { ConvertTo-Json -InputObject $Value -Compress }
function Assert-NoDeferredUpdate {
    $path = Join-Path $loader 'dist/hgsdk-delivery.json'
    if (Test-Path -LiteralPath $path) {
        try { $pending = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -AsHashtable }
        catch { throw '上一次 HGSDK 更新状态无法读取，请先核对该更新的结果。' }
        if ($pending.status -notin @('installed', 'superseded')) {
            throw ('上一次 HGSDK 更新尚未确认结束（' + $pending.status + '），请先完成或明确取消它。')
        }
    }
    $updaters = @(Get-CimInstance Win32_Process | Where-Object {
        $_.Name -in @('pwsh.exe', 'powershell.exe') -and
        $_.CommandLine -like '*hgsdk-update-after-exit.*.ps1*'
    })
    if ($updaters.Count -gt 0) { throw '仍有延后更新任务运行；请等待其结束后重试。' }
}
function Listeners([int]$Value) {
    @(Get-NetTCPConnection -State Listen -LocalPort $Value -ErrorAction SilentlyContinue |
        Where-Object { $_.LocalAddress -in @('127.0.0.1', '0.0.0.0', '::', '::1') })
}
function Stage-Binary([string]$Source, [string]$Prefix, [string]$Suffix) {
    $Source = (Resolve-Path -LiteralPath $Source).Path
    $sha = Hash $Source
    $dest = Join-Path $WorkDir ('bin/' + $Prefix + '.' + $sha.Substring(0, 12) + $Suffix)
    if (-not (Test-Path -LiteralPath $dest)) { Copy-Item -LiteralPath $Source -Destination $dest }
    if ((Hash $dest) -ne $sha) { throw ('固定构建副本校验失败：' + $dest) }
    @{ path = $dest; sha256 = $sha }
}

Assert-GameClosed
Assert-NoDeferredUpdate
$InstallStatePath = (Resolve-Path -LiteralPath $InstallStatePath).Path
$install = Get-Content -LiteralPath $InstallStatePath -Raw | ConvertFrom-Json -AsHashtable
if (-not $GameDir) { $GameDir = $install.gameDir }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
if ($GameDir -ne (Resolve-Path -LiteralPath $install.gameDir).Path) {
    throw '游戏目录与桥安装状态不匹配；自定义目录须同时提供对应的 InstallStatePath。'
}
$gameExe = Join-Path $GameDir 'Arknights.exe'
foreach ($path in @($gameExe, (Join-Path $GameDir 'il2cpp_bridge.dll'),
    (Join-Path $GameDir 'd3dcompiler_47.dll'), (Join-Path $GameDir 'd3dcompiler_47_orig.dll'))) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw ('缺少已安装的客户端桥文件：' + $path) }
}
if (-not $install.proxySha256 -or
    (Hash (Join-Path $GameDir 'd3dcompiler_47.dll')) -ne $install.proxySha256) {
    throw '客户端代理 DLL 与安装记录不符，拒绝启动未确认的客户端。'
}
if (-not $install.originalSha256 -or
    (Hash (Join-Path $GameDir 'd3dcompiler_47_orig.dll')) -ne $install.originalSha256) {
    throw '客户端原始转发 DLL 与安装记录不符，拒绝启动未确认的客户端。'
}
if ($EnableSaveImport -and -not $PSBoundParameters.ContainsKey('SeedSave')) { $SeedSave = $null }
$seedConfig = if ($SeedSave) { 'seed_save = ' + (Toml-String (Resolve-Path -LiteralPath $SeedSave).Path) }
$customContentConfig = if ($CustomContent) {
    'custom_content_path = ' + (Toml-String (Resolve-Path -LiteralPath $CustomContent).Path)
}
$regulationConfig = if ($AutoChessRegulationPath) {
    'autochess_regulation_path = ' + (Toml-String (Resolve-Path -LiteralPath $AutoChessRegulationPath).Path)
}
$voucherSource = if ($VoucherPath) {
    $file = (Resolve-Path -LiteralPath $VoucherPath).Path
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw 'VoucherPath 必须指向凭证配置文件。' }
    $file
} else { Join-Path $repo 'data/depot/voucher.json' }
$resourceRoot = Join-Path $repo 'data/resources'
$useResourceRelease = -not $Package -and (Test-Path -LiteralPath (Join-Path $resourceRoot 'current.json') -PathType Leaf)
if (-not $Package -and -not $useResourceRelease) {
    $packages = @(Get-ChildItem -LiteralPath (Join-Path $repo 'data/pkg') -Directory |
        Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'manifest.json') } |
        Sort-Object LastWriteTime -Descending)
    if ($packages.Count -eq 0) { throw '没有可用内容包，请指定 Package。' }
    $Package = $packages[0].FullName
}
$packageConfig = if ($Package) {
    $Package = (Resolve-Path -LiteralPath $Package).Path
    if (-not (Test-Path -LiteralPath (Join-Path $Package 'manifest.json') -PathType Leaf)) {
        throw '所选目录不是内容包。'
    }
    'package = ' + (Toml-String $Package)
}
$releaseConfig = if ($useResourceRelease) {
    @"
[resource_update]
root = $(Toml-String $resourceRoot)
on_start = false
required = true
"@
}
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
$WorkDir = (Resolve-Path -LiteralPath $WorkDir).Path
foreach ($child in @('bin', 'state', 'state/logs', 'logs', 'backups', 'data')) {
    New-Item -ItemType Directory -Force -Path (Join-Path $WorkDir $child) | Out-Null
}
if (-not $SkipBuild) {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        . (Join-Path $repo 'scripts/env.ps1')
        $cargo = Get-Command cargo -ErrorAction Stop
    }
    Push-Location $repo
    try {
        & $cargo.Source build -p dtnext-bin -p il2cpp-bridge --target-dir $BuildTargetDir
        if ($LASTEXITCODE -ne 0) { throw '服务或客户端桥构建失败，未启动游戏。' }
    } finally { Pop-Location }
}
if (-not $ServerExe) { $ServerExe = Join-Path $BuildTargetDir 'debug/dtnext.exe' }
if (-not $BridgeDll) { $BridgeDll = Join-Path $BuildTargetDir 'debug/il2cpp_bridge.dll' }
if (-not $BridgeExe) { $BridgeExe = Join-Path $BuildTargetDir 'debug/il2cpp-bridge.exe' }
$server = Stage-Binary $ServerExe 'dtnext' '.exe'
$bridge = Stage-Binary $BridgeDll 'il2cpp_bridge' '.dll'
$cli = Stage-Binary $BridgeExe 'il2cpp-bridge' '.exe'
$statePath = Join-Path $WorkDir 'launch.state.json'
$previous = if (Test-Path -LiteralPath $statePath) {
    Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json -AsHashtable
} else { @{} }
$configPath = Join-Path $WorkDir 'dtnext.client.toml'
$clockDescription = 'real wall clock'
$clockConfig = ''
if ($PSBoundParameters.ContainsKey('FrozenTime')) {
    $clockDescription = 'frozen server clock'
    $clockConfig = "`nfrozen_time = " + $FrozenTime.ToString([Globalization.CultureInfo]::InvariantCulture)
}
$configText = @"
# This profile uses isolated local test state and the $clockDescription.
listen = "127.0.0.1:$Port"
shards = 1
auth_mode = "$AuthMode"
server_uid = "1"
dev_secret = "1"
client_lua_console = true
major_version = "446"$clockConfig
$seedConfig
$packageConfig
$customContentConfig
$regulationConfig
log_dir = "state/logs"
config_path = "state/config.redb"
social_path = "state/social.redb"
pay_orders_path = "state/pay-orders.json"
mail_path = "state/mails.json"
max_players_per_shard = 16
snapshot_interval_ms = 30000
shop_path = $(Toml-String (Join-Path $repo 'data/shop'))
voucher_path = $(Toml-String $voucherSource)
crisis_v1_path = $(Toml-String (Join-Path $repo 'data/crisis'))
crisis_v2_path = $(Toml-String (Join-Path $repo 'data/crisisV2'))
gacha_detail_path = $(Toml-String (Join-Path $repo 'data/gacha/gacha_detail_table.json'))
[log]
filter = "info"
[manage]
listen = "127.0.0.1:$ManagePort"
readonly = $((-not $EnableSaveImport).ToString().ToLowerInvariant())
token_file = "state/admin-token"
health_public = true
enable_console = true
max_body_bytes = 65536
$releaseConfig
"@
$state = [ordered]@{
    startedAt = (Get-Date).ToString('o')
    status = 'prepared'
    authMode = $AuthMode
    gameUrl = "http://127.0.0.1:$Port"
    manageUrl = "http://127.0.0.1:$ManagePort"
    configPath = $configPath
    workDir = $WorkDir
    serverExe = $server.path
    serverSha256 = $server.sha256
    bridgeDll = $bridge.path
    bridgeSha256 = $bridge.sha256
    bridgeExe = $cli.path
    gameExe = $gameExe
    stdoutLog = Join-Path $WorkDir 'logs/server.stdout.log'
    stderrLog = Join-Path $WorkDir 'logs/server.stderr.log'
    serverPid = $null
    gamePid = $null
    configBackup = $null
}
function Save-State {
    $state.updatedAt = (Get-Date).ToString('o')
    Write-Atomic $statePath ($state | ConvertTo-Json -Depth 8)
}
$pluginPath = Join-Path $GameDir 'dtnext-plugins.json'
$appliedPluginHash = $null
$configExisted = Test-Path -LiteralPath $pluginPath
try {
    Assert-GameClosed
    Assert-NoDeferredUpdate
    $listening = @(
        Listeners $Port
        Listeners $ManagePort
    )
    if ($listening.Count -gt 0) {
        $owned = if ($previous.serverPid) { Get-Process -Id $previous.serverPid -ErrorAction SilentlyContinue }
        if (-not $owned -or $owned.Path -ne $server.path -or
            [string]$owned.StartTime.ToUniversalTime().Ticks -ne [string]$previous.serverStartUtcTicks -or
            $previous.gameUrl -ne $state.gameUrl -or $previous.manageUrl -ne $state.manageUrl -or
            @($listening | Where-Object { $_.OwningProcess -ne $owned.Id }).Count -gt 0 -or
            -not (Test-Path -LiteralPath $configPath) -or
            (Get-Content -LiteralPath $configPath -Raw) -ne $configText) {
            throw '目标端口已有其它服务或不同配置占用；未结束任何进程，请更换端口或正常关闭原服务。'
        }
        $serverProcess = $owned
        $state.reusedServer = $true
    } else {
        Write-Atomic $configPath $configText
        $serverProcess = Start-Process -FilePath $server.path -WorkingDirectory $WorkDir -WindowStyle Hidden -ArgumentList @('--config', ('"' + $configPath + '"')) -RedirectStandardOutput $state.stdoutLog -RedirectStandardError $state.stderrLog -PassThru
        $state.reusedServer = $false
    }
    $state.serverPid = $serverProcess.Id
    $state.serverStartUtcTicks = $serverProcess.StartTime.ToUniversalTime().Ticks
    $state.status = 'waiting-for-service'
    Save-State
    $deadline = [DateTime]::UtcNow.AddSeconds($StartupTimeoutSeconds)
    $ready = $false
    do {
        $serverProcess.Refresh()
        if ($serverProcess.HasExited) { throw ('服务启动失败，详见日志：' + $state.stderrLog) }
        try {
            $time = Invoke-RestMethod -Uri ($state.gameUrl + '/general/v1/server_time') -TimeoutSec 2 -NoProxy
            $health = Invoke-RestMethod -Uri ($state.manageUrl + '/admin/v1/health') -TimeoutSec 2 -NoProxy
            $ready = $time.status -eq 0 -and $time.data.serverTime -gt 0 -and
                $health.ok -eq $true -and $health.data.status -eq 'ok'
        } catch { $ready = $false }
        if (-not $ready) { Start-Sleep -Milliseconds 300 }
    } until ($ready -or [DateTime]::UtcNow -ge $deadline)
    if (-not $ready) { throw '服务或管理面未通过就绪检查，未启动游戏。' }
    if ($ServiceOnly) {
        $state.status = 'service-ready'
        Save-State
        Write-Output ('已启动隔离服务：' + $state.gameUrl)
        Write-Output ('状态与日志：' + $statePath)
        return
    }
    Assert-GameClosed
    Assert-NoDeferredUpdate
    & (Join-Path $loader 'update-bridge.ps1') -GameDir $GameDir -BridgeDll $bridge.path -StatePath $InstallStatePath
    $state.status = 'service-ready'
    Save-State
    $pluginConfig = if ($configExisted) {
        try { Get-Content -LiteralPath $pluginPath -Raw | ConvertFrom-Json -AsHashtable }
        catch { throw '现有插件配置无法解析，原文件保留，未启动游戏。' }
    } else { @{ version = 1; plugins = @{} } }
    if ($pluginConfig.version -ne 1 -or $pluginConfig.plugins -isnot [System.Collections.IDictionary]) {
        throw '现有插件配置结构不兼容，原文件保留，未启动游戏。'
    }
    if ($configExisted) {
        $beforeHash = Hash $pluginPath
        $state.configBackup = Join-Path $WorkDir ('backups/dtnext-plugins.' + $beforeHash + '.json')
        if (-not (Test-Path -LiteralPath $state.configBackup)) {
            Copy-Item -LiteralPath $pluginPath -Destination $state.configBackup
        }
        if ((Hash $state.configBackup) -ne $beforeHash) { throw '原插件配置备份校验失败。' }
    }
    foreach ($id in @('local-service', 'network-monitor')) {
        if (-not $pluginConfig.plugins.Contains($id)) { $pluginConfig.plugins[$id] = @{} }
        if ($pluginConfig.plugins[$id] -isnot [System.Collections.IDictionary]) { throw ('插件配置分组无效：' + $id) }
    }
    $pluginConfig.plugins['local-service'].enabled = $true
    $pluginConfig.plugins['local-service'].port = $Port
    $pluginConfig.plugins['local-service'].historyResources = $false
    $pluginConfig.plugins['network-monitor'].enabled = $true
    $pluginConfig.plugins['network-monitor'].captureBodies = $false
    Assert-GameClosed
    Write-Atomic $pluginPath ($pluginConfig | ConvertTo-Json -Depth 32)
    $appliedPluginHash = Hash $pluginPath
    $state.pluginConfigSha256 = $appliedPluginHash
    Save-State
    Assert-GameClosed
    $serverProcess.Refresh()
    if ($serverProcess.HasExited) { throw '服务在启动游戏前退出，未启动游戏。' }
    $game = Start-Process -FilePath $gameExe -WorkingDirectory $GameDir -PassThru
    $state.gamePid = $game.Id
    $state.status = 'game-started-awaiting-client-verification'
    Save-State
    Write-Output ('客户端已启动；本机服务：' + $state.gameUrl)
    Write-Output ('管理控制台：' + $state.manageUrl + '/console')
    Write-Output ('状态与日志：' + $statePath)
} catch {
    $failure = $_
    # Restore only this invocation's exact write, and never touch a running client.
    if ($appliedPluginHash -and -not (Get-Process Arknights -ErrorAction SilentlyContinue) -and
        (Test-Path -LiteralPath $pluginPath) -and (Hash $pluginPath) -eq $appliedPluginHash) {
        if ($configExisted -and $state.configBackup) {
            Write-Atomic $pluginPath ([IO.File]::ReadAllText($state.configBackup))
        } elseif (-not $configExisted) {
            Remove-Item -LiteralPath $pluginPath
        }
    }
    $state.status = 'failed'
    $state.error = $failure.Exception.Message
    Save-State
    throw $failure
}
