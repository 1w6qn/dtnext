#requires -Version 7.0
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [Parameter(Mandatory)][string]$ServerExe,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_#-]{1,120}$')][string]$StageId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$RecordId,
    [Parameter(Mandatory)][string]$OutputPath
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
try {
    $receipt = Invoke-DesktopManageRequest $session ('players/1/replays/' + [uri]::EscapeDataString($StageId) + '~' + $RecordId)
    if ($receipt.recordId -cne $RecordId -or $receipt.stageId -cne $StageId -or $receipt.battleReplay -isnot [string] -or -not $receipt.battleReplay) {
        throw '服务端没有返回可用的录像'
    }
    $reply = $receipt.battleReplay | & $ServerExe --decode-save-replay --replay-stage $StageId --replay-out $OutputPath
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $result = $reply | ConvertFrom-Json -AsHashtable
    if ($result.stageId -cne $StageId -or $result.status -cne 'exported') {
        throw '提取工具的关卡或回执状态不匹配'
    }
    $result.recordId = $RecordId
    $result.uid = '1'
    $result.source = 'live'
    $result | ConvertTo-Json -Depth 10 -Compress
} finally { $session.Client.Dispose() }
