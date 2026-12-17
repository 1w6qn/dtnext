# Reload the local UI only; does not change plugin settings, DLL, or game process.
[CmdletBinding()]
param([string]$BridgeExe, [string]$Pipe)
$ErrorActionPreference = 'Stop'
$bridge = Split-Path -Parent $PSScriptRoot
if (-not $BridgeExe) {
    $repo = Split-Path -Parent (Split-Path -Parent $bridge)
    $BridgeExe = Join-Path $repo 'target/debug/il2cpp-bridge.exe'
}
$BridgeExe = (Resolve-Path -LiteralPath $BridgeExe).Path
$transport = @('--quiet')
if ($Pipe) { $transport += @('--pipe', $Pipe) }
$tag = [guid]::NewGuid().ToString('N')
$owned = Join-Path ([IO.Path]::GetTempPath()) "dtnext-ui-reload-$tag.lua"
$names = @(
    'builtin/stronghold-helper/lua/stronghold_dashboard.lua',
    'ui/widgets.lua', 'ui/pages.lua', 'ui/shortcuts.lua', 'ui/hud_layout.lua', 'ui/inline_hud.lua', 'ui/overview.lua',
    'builtin/network-monitor/lua/ui_network.lua', 'builtin/battle/lua/ui_rng.lua',
    'builtin/battle/presentation/stats.lua', 'builtin/battle/lua/ui_battle_buffs.lua',
    'builtin/battle/presentation/timeline.lua', 'builtin/battle/presentation/video.lua',
    'builtin/maa/lua/ui_maa.lua',
    'builtin/stronghold-helper/lua/ui_stronghold.lua', 'ui/local_panels.lua', 'ui/tasks.lua', 'ui/server_console.lua',
    'ui/window.lua', 'ui/overlay.lua'
)
function ConvertTo-LuaBlock([string]$Value) {
    $eq = ''
    while ($Value.Contains("]$eq]")) { $eq += '=' }
    return "[$eq[" + [Environment]::NewLine + $Value + "]$eq]"
}
$source = [Text.StringBuilder]::new()
[void]$source.AppendLine([IO.File]::ReadAllText((Join-Path $bridge 'lua/ui/reload.lua')))
[void]$source.AppendLine('return reportOverlayReload({')
foreach ($name in $names) {
    $body = [IO.File]::ReadAllText((Join-Path $bridge "lua/$name"))
    [void]$source.AppendLine(('  { "' + $name + '", ' + (ConvertTo-LuaBlock $body) + ' },'))
}
[void]$source.AppendLine(('}, "' + $tag + '")'))
# Lua treats CRLF and LF alike. Avoid extra bytes on Windows checkouts.
$payload = $source.ToString().Replace("`r`n", "`n")
if ([Text.Encoding]::UTF8.GetByteCount($payload) -gt 250kb) { throw 'Local UI bundle exceeds 250 KiB.' }
try {
    [IO.File]::WriteAllText($owned, $payload)
    $before = & $BridgeExe @transport lua-status
    if ($LASTEXITCODE -ne 0) { throw 'The client bridge is not reachable.' }
    $baseline = $before | ConvertFrom-Json
    if (-not $baseline.installed -or -not $baseline.luaState) { throw 'The client Lua UI is not ready.' }
    $queued = & $BridgeExe @transport lua-eval --file $owned --chunk "overlay-reload-$tag"
    if ($LASTEXITCODE -ne 0) { throw 'Could not queue the local UI reload.' }
    if (-not (($queued | ConvertFrom-Json).queued)) { throw 'The bridge did not accept the UI reload.' }
    for ($i=0; $i -lt 30; $i++) {
        Start-Sleep -Milliseconds 300
        $events = & $BridgeExe @transport events --plugin lua --limit 40
        if ($LASTEXITCODE -ne 0) { throw 'Could not verify the UI reload result.' }
        $records = $events | ConvertFrom-Json
        $failed = $records.events | Where-Object { $_.message -like "*DTNEXT_UI_ERROR_$tag*" -or $_.text -like "*DTNEXT_UI_ERROR_$tag*" } | Select-Object -First 1
        if ($failed) { throw ($failed.message ?? $failed.text) }
        $raw = $events -join [Environment]::NewLine
        if ($raw -match "DTNEXT_UI_RELOADED_$tag") {
            Write-Output "UI hot reloaded ($tag)"
            return
        }
        if ($raw -match "DTNEXT_UI_ERROR_$tag") { throw ($events | Where-Object { $_ -match "DTNEXT_UI_ERROR_$tag" }) }
    }
    throw 'UI reload was queued but not confirmed. Check the in-game Lua Tick and bridge events before retrying.'
} finally {
    if (Test-Path -LiteralPath $owned) { Remove-Item -LiteralPath $owned }
}
