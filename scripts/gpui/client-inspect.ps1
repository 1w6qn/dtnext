#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir, [string]$InstallStatePath)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$scriptsRoot = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $scriptsRoot
. (Join-Path $scriptsRoot 'lib/desktop/runtime-checks.ps1')
. (Join-Path $scriptsRoot 'lib/desktop/client.ps1')
$install = if ($InstallStatePath) { $InstallStatePath } else {
    Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
}
if ($GameDir) {
    $path = Get-DesktopArknightsDirectory $GameDir
    if (-not $path) {
        @{ found=$false; message='请选择本机完整国服安装目录。游戏主程序须通过鹰角签名检查。' } | ConvertTo-Json
        return
    }
    $source = '手动选择'
} else {
    $found = Find-DesktopArknights $install
    $path = $found.Path
    $source = $found.Source
    if (-not $path) {
        $message = if ($found.Candidates.Count -gt 1) { '找到多个安装，请选择要使用的游戏。' } else {
            '未找到国服 PC 客户端，请选择游戏目录。'
        }
        $candidates = @(foreach ($candidate in $found.Candidates) {
            $version = try { Get-DesktopClientVersion $candidate } catch { $null }
            [ordered]@{ path=$candidate; version=$version }
        })
        [ordered]@{ found=$false; candidates=$candidates; message=$message } | ConvertTo-Json -Depth 4
        return
    }
}
$version = $null
$versionMessage = $null
try { $version = Get-DesktopClientVersion $path } catch { $versionMessage = $_.Exception.Message }
$resourceVersion = $null
$resourceVersionMessage = $null
$resourceToolsMissing = $false
. (Join-Path $scriptsRoot 'lib/desktop/content-package.ps1')
try { $resourceVersion = Get-InstalledResourceVersion $repo $path }
catch [IO.FileNotFoundException] {
    $resourceToolsMissing = $true
    $resourceVersionMessage = $_.Exception.Message
}
catch { $resourceVersionMessage = $_.Exception.Message }
$bridgeStatus = Get-DesktopBridgeStatus $path $install
$bridgeVersionMismatch = $false
$bridgeCompatibility = Get-DesktopBridgeCompatibility $bridgeStatus $version $install ([ref]$bridgeVersionMismatch)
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
$instances = @(Get-Process Arknights -ErrorAction SilentlyContinue | Where-Object { $_.Path -ieq (Join-Path $path 'Arknights.exe') })
[ordered]@{ found=$true; path=$path; version=$version; versionMessage=$versionMessage; resourceVersion=$resourceVersion; resourceVersionMessage=$resourceVersionMessage; source=$source;
    sampledAtMs=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    resourceToolsMissing=$resourceToolsMissing; bridgeStatus=$bridgeStatus; bridgeCompatibility=$bridgeCompatibility; bridgeVersionMismatch=$bridgeVersionMismatch; bridge=$bridge; running=($instances.Count -gt 0);
    pid=if ($instances.Count -eq 1) { $instances[0].Id } else { $null };
    configuredPlugins=$plugins; pluginMessage=$pluginMessage } | ConvertTo-Json -Depth 8
