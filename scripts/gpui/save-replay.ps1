#requires -Version 7.0
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [Parameter(Mandatory)][string]$ServerExe,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_#-]{1,120}$')][string]$StageId,
    [Parameter(Mandatory)][string]$OutputPath
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $receipt = Invoke-DesktopManageRequest $session ('players/1/replays/' + [uri]::EscapeDataString($StageId))
    if ($receipt.stageId -cne $StageId -or $receipt.battleReplay -isnot [string] -or -not $receipt.battleReplay) {
        throw '服务端没有返回可用的录像'
    }
    $receipt.battleReplay | & $ServerExe --decode-save-replay --replay-out $OutputPath
    exit $LASTEXITCODE
} finally { $session.Client.Dispose() }
