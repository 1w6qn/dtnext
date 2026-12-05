#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
. (Join-Path $scriptsRoot 'lib/desktop/runtime-checks.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/client.ps1')
$install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
if ($GameDir) {
    $path = Get-DesktopArknightsDirectory $GameDir
    if (-not $path) {
        @{ found=$false; message='请选择非 C 盘的完整国服安装目录。游戏主程序须通过鹰角签名检查。' } | ConvertTo-Json
        return
    }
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
$version = $null
$versionMessage = $null
try { $version = Get-DesktopClientVersion $path } catch { $versionMessage = $_.Exception.Message }
$bridgeStatus = Get-DesktopBridgeStatus $path $install
$bridge = @(Get-DesktopBridgeInventory $path $install $repo $bridgeStatus)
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
[ordered]@{ found=$true; path=$path; version=$version; versionMessage=$versionMessage; source=$source;
    bridgeStatus=$bridgeStatus; bridge=$bridge; running=[bool](Get-Process Arknights -ErrorAction SilentlyContinue);
    configuredPlugins=$plugins; pluginMessage=$pluginMessage } | ConvertTo-Json -Depth 8
