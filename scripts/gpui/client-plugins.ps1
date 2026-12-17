#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$GameDir,
    [string]$PluginId, [string]$Key, [string]$ValueJson, [string]$Revision,
    [string]$BackupDir, [ValidateSet("pause","restore")][string]$Recovery
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $root
. (Join-Path $root 'lib/desktop/client.ps1')
. (Join-Path $root 'lib/desktop/plugin-settings.ps1')
$dir = Get-DesktopArknightsDirectory $GameDir
if (-not $dir) { throw '请先在「设置 → 游戏安装」选择可验证的本机游戏目录。' }
if ((Get-DesktopBridgeStatus $dir (Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json')) -ne 'registered') {
    throw '当前游戏没有通过校验的客户端桥，不能读取或修改插件配置。'
}
$config = Get-DesktopPluginConfig $dir
$validator = Find-DesktopPluginValidator $repo $config.Doc.version -RequireBattleChildren -GameDir $dir
if (-not $validator) { throw '未找到当前格式的客户端桥配置工具，请更新或构建客户端桥工具。' }
if ($null -ne $config.Bytes) { $null = Invoke-DesktopPluginValidator $validator.Path @('--check',$config.Path) }
$change = ''
$undo = $null
$expectedBackup = Join-Path $repo 'run\native-gpui\plugin-backups'
if ($PluginId -or $Key -or $ValueJson -or $Revision -or $BackupDir -or $Recovery) {
    if (-not $ValueJson -or $Revision -cnotmatch '^(default|[a-f0-9]{64})$' -or $BackupDir -ine $expectedBackup) {
        throw '插件配置请求无效。'
    }
    $value = ConvertFrom-Json -InputObject $ValueJson -AsHashtable -NoEnumerate
    if ($Recovery) {
        if ($PluginId -or $Key) { throw '安全模式不能混合其他配置修改。' }
        $null = Set-DesktopPluginRecovery $dir $Recovery $value $Revision $BackupDir $validator.Path $validator.Schema
        $change = if ($Recovery -ceq 'pause') { '已停用所列可选模块；下次启动生效，可在此恢复。' } else { '已恢复此前暂停的模块；下次启动生效。' }
    } else {
        if (-not $PluginId -or -not $Key) { throw '未指定插件选项。' }
        $didChange = Set-DesktopPluginSetting $dir $PluginId $Key $value $Revision $BackupDir $validator.Path $validator.Schema
        if ($didChange) {
            $old = Get-DesktopPluginValue $config.Doc.plugins[$PluginId] $Key $validator.Schema.plugins[$PluginId][$Key]
            $undo = @{id=$PluginId;key=$Key;value=$old}
        }
        $change = if ($didChange) { '已保存，下次启动游戏时生效。' } else { '配置没有变化。' }
    }
    $config = Get-DesktopPluginConfig $dir
}
$view = Get-DesktopPluginSettingsView $validator.Schema $config $dir ([bool](Get-Process Arknights -ErrorAction SilentlyContinue)) $change
$view.recovery = Get-DesktopPluginRecovery $validator.Schema $config $dir $expectedBackup
$view.undo = $undo
$view | ConvertTo-Json -Depth 12
