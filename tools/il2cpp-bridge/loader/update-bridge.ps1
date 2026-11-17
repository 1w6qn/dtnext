# Update only the bridge after the game exits; never terminate the client.
[CmdletBinding()]
param([string]$GameDir, [string]$BridgeDll, [string]$StatePath)
$ErrorActionPreference = 'Stop'
if (-not $StatePath) { $StatePath = Join-Path $PSScriptRoot 'install.state.json' }
$state = Get-Content -Raw -LiteralPath $statePath | ConvertFrom-Json
if (-not $GameDir) { $GameDir = $state.gameDir }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
if (-not $BridgeDll) {
    $repoRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
    $BridgeDll = Join-Path $repoRoot 'target/debug/il2cpp_bridge.dll'
}
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
if (Get-Process Arknights -ErrorAction SilentlyContinue) {
    throw 'Arknights is running. Exit the game before updating; no process was stopped.'
}
$target = Join-Path $GameDir 'il2cpp_bridge.dll'
$oldHash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
$newHash = (Get-FileHash -LiteralPath $BridgeDll -Algorithm SHA256).Hash.ToLowerInvariant()
if ($oldHash -ne $newHash) {
    $backup = Join-Path $GameDir ('il2cpp_bridge.before-combat-ui.' + $oldHash.Substring(0, 12) + '.dll')
    if (-not (Test-Path -LiteralPath $backup)) { Copy-Item -LiteralPath $target -Destination $backup }
    $temp = Join-Path $GameDir ('il2cpp_bridge.update.' + $PID + '.tmp')
    try {
        Copy-Item -LiteralPath $BridgeDll -Destination $temp -Force
        if ((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash.ToLowerInvariant() -ne $newHash) { throw 'Staged DLL hash mismatch' }
        # A client started after the first guard must also prevent replacement.
        if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw 'Arknights started during update; replacement cancelled.' }
        [System.IO.File]::Replace($temp, $target, [System.Management.Automation.Language.NullString]::Value)
    } finally { if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp } }
}
if ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant() -ne $newHash) { throw 'Installed DLL hash mismatch' }
$state | Add-Member -NotePropertyName bridgeSha256 -NotePropertyValue $newHash -Force
$state | Add-Member -NotePropertyName updatedAt -NotePropertyValue (Get-Date).ToString('o') -Force
$stateTemp = $StatePath + '.' + $PID + '.tmp'
try {
    $state | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $stateTemp -Encoding utf8
    [System.IO.File]::Replace($stateTemp, $StatePath, [System.Management.Automation.Language.NullString]::Value)
} finally { if (Test-Path -LiteralPath $stateTemp) { Remove-Item -LiteralPath $stateTemp } }
Write-Output ('Updated bridge SHA256=' + $newHash)
