#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$GameDir,
    [string]$PluginId, [string]$Key, [string]$ValueJson, [string]$Revision,
    [string]$BackupDir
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
$validator = $null
foreach ($relative in 'target/debug/il2cpp-bridge.exe','target/client-service-build/debug/il2cpp-bridge.exe') {
    $candidate = Join-Path $repo $relative
    $item = Get-Item -LiteralPath $candidate -ErrorAction SilentlyContinue
    if (-not $item -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
    $safe = $true
    for ($parent=$item.Directory; $parent; $parent=$parent.Parent) {
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) { $safe = $false; break }
    }
    if (-not $safe) { continue }
    try {
        $schema = Invoke-DesktopPluginValidator $candidate @()
        if ($schema.version -ne 1 -or $schema.plugins['local-service'].historyResources.type -cne 'bool') { continue }
        $validator = $candidate
        break
    } catch { continue }
}
if (-not $validator) { throw '未找到当前格式的客户端桥配置工具，请更新或构建客户端桥工具。' }
if ($null -ne $config.Bytes) { $null = Invoke-DesktopPluginValidator $validator @('--check',$config.Path) }
$change = ''
if ($PluginId -or $Key -or $ValueJson -or $Revision -or $BackupDir) {
    $expectedBackup = Join-Path $repo 'run\native-gpui\plugin-backups'
    if (-not $PluginId -or -not $Key -or -not $ValueJson -or
        $Revision -cnotmatch '^(default|[a-f0-9]{64})$' -or $BackupDir -ine $expectedBackup) { throw '插件配置请求无效。' }
    $value = ConvertFrom-Json -InputObject $ValueJson -AsHashtable -NoEnumerate
    $didChange = Set-DesktopPluginSetting $dir $PluginId $Key $value $Revision $BackupDir $validator $schema
    $config = Get-DesktopPluginConfig $dir
    $change = if ($didChange) { '已保存，下次启动游戏时生效。' } else { '配置没有变化。' }
}
Get-DesktopPluginSettingsView $schema $config $dir ([bool](Get-Process Arknights -ErrorAction SilentlyContinue)) $change |
    ConvertTo-Json -Depth 12
