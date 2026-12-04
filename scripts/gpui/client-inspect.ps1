#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
. (Join-Path $scriptsRoot 'lib/desktop/runtime-checks.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/client.ps1')
$install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
if ($GameDir) {
    $path = Get-DesktopArknightsDirectory $GameDir
    if (-not $path) { throw '路径不完整、位于 C 盘或没有通过签名检查。' }
    $source = '手动选择'
} else {
    $found = Find-DesktopArknights $install
    $path = $found.Path
    $source = $found.Source
    if (-not $path) {
        [ordered]@{ found=$false; candidates=$found.Candidates; message='未唯一识别游戏；请选择目录。' } | ConvertTo-Json
        return
    }
}
$version = Get-DesktopClientVersion $path
$bridge = @(Get-DesktopBridgeInventory $path $install $repo)
$plugins = $null
$pluginMessage = $null
try {
    $p = Get-DesktopPluginConfig $path
    $plugins = @($p.Doc.plugins.GetEnumerator() | Sort-Object Key | ForEach-Object {
        $enabled = if ($_.Value -is [bool]) { $_.Value }
            elseif ($_.Value -is [System.Collections.IDictionary]) { $_.Value.enabled }
        [ordered]@{ id=$_.Key; enabled=$enabled }
    })
} catch { $pluginMessage = $_.Exception.Message }
[ordered]@{ found=$true; path=$path; version=$version; source=$source; bridge=$bridge;
    configuredPlugins=$plugins; pluginMessage=$pluginMessage } | ConvertTo-Json -Depth 8
