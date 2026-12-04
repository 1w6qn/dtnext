#requires -Version 7.0
[CmdletBinding()]
param([string]$GameDir)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'lib/desktop/client.ps1')

$dir = if ($GameDir) {
    Get-DesktopArknightsDirectory $GameDir
} else {
    (Find-DesktopArknights (Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json')).Path
}
if (-not $dir) { throw '未识别到通过签名检查的游戏目录；请用 -GameDir 指定。' }
$config = Get-DesktopPluginConfig $dir
if ($null -eq $config.Bytes) { throw '没有插件配置文件，未创建或修改文件。' }

# 旧 target/debug 程序仍认识 v1，却不认识后续加入的 historyResources。
# 先确认校验工具认识当前规范，再用它检查真实配置，避免把工具过旧误报成配置损坏。
$validator = $null
foreach ($relative in 'target/client-service-build/debug/il2cpp-bridge.exe', 'target/debug/il2cpp-bridge.exe') {
    $candidate = Join-Path $repo $relative
    $file = Get-Item -LiteralPath $candidate -ErrorAction SilentlyContinue
    if (-not $file -or $file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
    try {
        $result = & $candidate plugin-config 2>&1
        if ($LASTEXITCODE -ne 0) { continue }
        $schema = ($result | Out-String) | ConvertFrom-Json -AsHashtable -NoEnumerate
        if ($schema.version -ne $config.Doc.version -or $schema.plugins['local-service'].historyResources.type -cne 'bool') { continue }
        $validator = $candidate
        break
    } catch { continue }
}
if (-not $validator) { throw '未找到支持当前插件配置规范的本地校验工具；未改动配置。' }

$result = & $validator plugin-config --check $config.Path 2>&1
if ($LASTEXITCODE -ne 0) { throw "插件配置校验未通过；未改动配置。$($result | Out-String)" }
$normalized = ($result | Out-String) | ConvertFrom-Json -AsHashtable -NoEnumerate
[ordered]@{
    status = 'valid'
    validator = $validator
    config = $config.Path
    groups = $normalized.plugins.Count
} | ConvertTo-Json
