#requires -Version 7.0
param(
    [Parameter(Mandatory)][int]$ServiceId,
    [Parameter(Mandatory)][int]$ManagePort,
    [Parameter(Mandatory)][string]$ServiceWork,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]{1,10}$')][string]$SquadId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]{1,20}$')][string]$RequestId,
    [string]$RequestJson,
    [switch]$Verify
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/management.ps1')
$hasWrite = -not [string]::IsNullOrWhiteSpace($RequestJson)
if (($Verify -and $hasWrite) -or (-not $Verify -and -not $hasWrite)) {
    throw '编队操作必须为提交或只读核对之一。'
}
function Test-SquadReceiptSlots($Slots, [switch]$Full) {
    if ($Slots -isnot [array] -or $Slots.Count -gt 12 -or ($Full -and $Slots.Count -ne 12)) { return $false }
    foreach ($slot in $Slots) {
        if ($null -eq $slot) { continue }
        $id = $slot.charInstId
        if ($slot -isnot [pscustomobject] -or ($id -isnot [int] -and $id -isnot [long]) -or
            $id -le 0 -or $id -gt [int]::MaxValue) { return $false }
    }
    return $true
}

$result = [ordered]@{ requestId = $RequestId; squadId = $SquadId; outcome = 'uncertain'; data = $null }
$session = $null
try {
    $session = Open-DesktopManageSession $ServiceWork $ManagePort $ServiceId
    if ($Verify) {
        $row = Invoke-DesktopManageRequest $session 'players/1/partitions/troop' -StrictEnvelope
        if ($row -isnot [pscustomobject] -or $row.uid -isnot [string] -or $row.uid -cne '1' -or
            $row.key -isnot [string] -or $row.key -cne 'troop' -or
            $row.json -isnot [pscustomobject] -or $row.json.squads -isnot [pscustomobject]) {
            throw '核对结果不属于此存档。'
        }
        $slot = $row.json.squads.PSObject.Properties[$SquadId]
        if ($null -eq $slot -or $slot.Value -isnot [pscustomobject] -or
            -not (Test-SquadReceiptSlots $slot.Value.slots)) { throw '未找到可读的编队成员。' }
        $result.data = $slot.Value.slots
        $result.outcome = 'read'
    } else {
        $payload = ConvertFrom-Json -InputObject $RequestJson -AsHashtable
        if ($payload.slots -isnot [array] -or $payload.slots.Count -ne 12 -or
            $payload.expectedMemberIds -isnot [array] -or $payload.expectedMemberIds.Count -ne 12) {
            throw '提交缺少完整的原编队或目标编队。'
        }
        $receipt = Invoke-DesktopManageRequest $session ("players/1/squads/" + $SquadId) -Payload $payload -StrictEnvelope
        if ($receipt -isnot [pscustomobject] -or ($receipt.squadId -isnot [int] -and $receipt.squadId -isnot [long]) -or
            [string]$receipt.squadId -cne $SquadId -or $receipt.changed -isnot [bool] -or -not $receipt.changed -or
            -not (Test-SquadReceiptSlots $receipt.slots -Full)) {
            throw '编队回执结构不正确。'
        }
        $result.data = $receipt
        $result.outcome = 'saved'
    }
} catch {
    if ($Verify) {
        $result.outcome = 'read-failed'
    } elseif ($_.Exception.Message -ceq '管理查询失败：HTTP 409') {
        $result.outcome = 'conflict'
    }
    # A transport error does not prove whether a POST committed.
} finally {
    if ($session) { $session.Client.Dispose() }
}
$result | ConvertTo-Json -Compress -Depth 12