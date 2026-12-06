#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('private','configure-private','official','configure-official','enable-plugin','disable-plugin')][string]$Action,
    [string]$GameDir, [string]$Plugin, [int]$ServiceId, [int]$Port,
    [string]$ServiceWork, [string]$ClientVersion, [string]$ResourceVersion,
    [switch]$CheckOnly, [switch]$RequireInstalledResourceMatch
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
. (Join-Path $scriptsRoot 'lib/desktop/client.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/runtime-checks.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/resource-version.ps1')
$install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
$dir = if ($GameDir) { Get-DesktopArknightsDirectory $GameDir } else { (Find-DesktopArknights $install).Path }
if (-not $dir) { throw '未唯一识别到签名通过的非 C 盘国服游戏，请选择目录。' }
$registered = Get-DesktopBridgeStatus $dir $install
$isPrivate = $Action -in 'private','configure-private'
$isPlugin = $Action -in 'enable-plugin','disable-plugin'
$configure = $Action.StartsWith('configure-')
if ($registered -eq 'unverified' -or (($isPrivate -or $isPlugin) -and $registered -ne 'registered')) {
    throw '客户端桥未安装或签名/安装记录不匹配；没有改动。'
}
if ($isPrivate) {
    if ($ClientVersion -cne (Get-DesktopClientVersion $dir)) { throw "当前游戏版本不匹配所选发布 $ClientVersion。" }
    if ($Port -notin 1024..65535 -or $ServiceId -le 0 -or
        -not $ServiceWork.StartsWith((Join-Path $repo 'run/native-gpui/service') + '\',[StringComparison]::OrdinalIgnoreCase)) {
        throw '需要由当前 GPUI 启动的本机服务。'
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(45)
    [Console]::Error.WriteLine('DTNEXT-PHASE 正在等待本机服务就绪并核对资源版本…')
    $lastIssue = "游戏端口 $Port 尚未由本窗口的服务监听"
    do {
        $ready = $false
        if (Test-DesktopListener $Port $ServiceId) {
            $v = $null
            try {
                $v = Invoke-RestMethod "http://127.0.0.1:${Port}/config/prod/official/Windows/version" -TimeoutSec 2 -NoProxy -MaximumRedirection 0
            } catch { $lastIssue = $_.Exception.Message }
            if ($null -ne $v) {
                $ready = $v.clientVersion -ceq $ClientVersion -and $v.resVersion -ceq $ResourceVersion
                if (-not $ready) { throw "本机服务返回 PC $($v.clientVersion) / $($v.resVersion)，所选发布要求 PC $ClientVersion / $ResourceVersion。" }
            }
        }
        if (-not $ready) { Start-Sleep -Milliseconds 250 }
    } until ($ready -or [DateTime]::UtcNow -ge $deadline)
    if (-not $ready) { throw "本机服务未就绪：$lastIssue。" }
    if (-not (Test-DesktopListener $Port $ServiceId)) { throw '本窗口的服务已停止监听，未改动客户端。' }
    if ($RequireInstalledResourceMatch) {
        $installedResource = Get-InstalledResourceVersion $dir
        if (-not $installedResource -or $ResourceVersion -cne $installedResource) {
            throw '已安装的游戏资源与所选发布不匹配。请重新检测游戏安装；未改动客户端。'
        }
    }
}
if ($isPlugin -and $Plugin -cnotin @('frame-rate','postprocess','unity-log','battle','maa','stronghold-helper','friend-login-time')) {
    throw '此插件不允许由桌面切换。'
}
if ($CheckOnly) {
    @{ action=$Action; bridge=$registered; version=(Get-DesktopClientVersion $dir); checkOnly=$true } | ConvertTo-Json
    return
}
if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先退出游戏；未结束任何进程或改文件。' }
if ($isPlugin) {
    $enabled = $Action -eq 'enable-plugin'
    $changed = Save-DesktopPlugin $dir $Plugin $enabled (Join-Path $repo 'run/native-gpui/plugin-backups')
    @{plugin=$Plugin; enabled=$enabled; changed=$changed} | ConvertTo-Json
    return
}
if ($registered -eq 'clean') {
    if (-not $configure) {
        [Console]::Error.WriteLine('DTNEXT-PHASE 正在启动官服客户端…')
        $game = Start-Process -FilePath (Join-Path $dir 'Arknights.exe') -WorkingDirectory $dir -PassThru
        try { @{action=$Action; gamePid=$game.Id} | ConvertTo-Json } finally { $game.Dispose() }
    } else {
        @{action=$Action; changed=$false} | ConvertTo-Json
    }
    return
}
$argsForStart = @{ Mode=$(if ($isPrivate) {'Private'} else {'Official'}); GameDir=$dir; InstallStatePath=$install }
if ($isPrivate) { $argsForStart.Port=$Port; $argsForStart.WorkDir=$ServiceWork }
else { $argsForStart.WorkDir=Join-Path $repo 'run/native-gpui/client-switch' }
if ($configure) { $argsForStart.ConfigureOnly=$true }
elseif ($isPrivate) { $argsForStart.UseRunningService=$true }
$gameProcessId = $null
$notes = @(& (Join-Path $scriptsRoot 'start-client.ps1') @argsForStart -Verbose 4>&1 | ForEach-Object {
    if ($_ -is [Management.Automation.VerboseRecord]) {
        if ($_.Message.StartsWith('DTNEXT-PHASE ')) { [Console]::Error.WriteLine($_.Message) }
        elseif ($_.Message -match '^DTNEXT-GAME-PID ([1-9][0-9]*)$') { $gameProcessId = [int]$Matches[1] }
    } else { $_ }
})
@{action=$Action; gamePid=$gameProcessId; gameLaunchRequested=(-not $configure); messages=$notes} | ConvertTo-Json -Depth 5
