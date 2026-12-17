#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/desktop/client.ps1')
. (Join-Path $PSScriptRoot 'lib/desktop/plugin-settings.ps1')

$dir = if ($GameDir) {
    Get-DesktopArknightsDirectory $GameDir
} else {
    (Find-DesktopArknights (Join-Path $repo 'tools/il2cpp/bridge/loader/install.state.json')).Path
}
if (-not $dir) { throw '未识别到通过签名检查的游戏目录；请用 -GameDir 指定。' }
$config = Get-DesktopPluginConfig $dir
if ($null -eq $config.Bytes) { throw '没有插件配置文件，未创建或修改文件。' }

$validator = Find-DesktopPluginValidator $repo $config.Doc.version -GameDir $dir
if (-not $validator) { throw '未找到支持当前插件配置规范的本地校验工具，请更新或构建客户端桥工具。' }

$normalized = Invoke-DesktopPluginValidator $validator.Path @('--check',$config.Path)
[ordered]@{
    status = 'valid'
    validator = $validator.Path
    config = $config.Path
    groups = $normalized.plugins.Count
} | ConvertTo-Json
