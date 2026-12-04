#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('private','configure-private','official','configure-official','enable-plugin','disable-plugin')][string]$Action,
    [string]$GameDir, [string]$Plugin, [int]$ServiceId, [int]$Port,
    [string]$ServiceWork, [string]$ClientVersion, [string]$ResourceVersion,
    [switch]$CheckOnly
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
. (Join-Path $scriptsRoot 'lib/desktop/client.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/runtime-checks.ps1')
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
    do {
        $ready = $false
        if (Test-DesktopListener $Port $ServiceId) {
            try {
                $v = Invoke-RestMethod "http://127.0.0.1:${Port}/config/prod/official/Windows/version" -TimeoutSec 2 -NoProxy -MaximumRedirection 0
                $ready = $v.clientVersion -ceq $ClientVersion -and $v.resVersion -ceq $ResourceVersion
                if (-not $ready) { throw '版本不匹配' }
            } catch { throw "本机服务的 Windows 版本与所选发布不匹配：$($_.Exception.Message)" }
        }
        if (-not $ready) { Start-Sleep -Milliseconds 250 }
    } until ($ready -or [DateTime]::UtcNow -ge $deadline)
    if (-not $ready -or -not (Test-DesktopListener $Port $ServiceId)) { throw '本机服务未就绪，未改动客户端。' }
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
$notes = @(& (Join-Path $scriptsRoot 'start-client.ps1') @argsForStart)
@{action=$Action; gameLaunchRequested=(-not $configure); messages=$notes} | ConvertTo-Json -Depth 5
