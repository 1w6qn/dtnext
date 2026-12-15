#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$LaunchPath,
    [Parameter(Mandatory, ParameterSetName='Sealed')][string[]]$RunDir,
    [Parameter(Mandatory, ParameterSetName='Solve')][string[]]$Stage,
    [Parameter(Mandatory, ParameterSetName='Solve')][string]$Levels,
    [Parameter(Mandatory, ParameterSetName='Solve')][string]$OutputDir,
    [Parameter(ParameterSetName='Solve')][string]$Constraints,
    [Parameter(ParameterSetName='Solve')][switch]$EstimateFragments,
    [Parameter(ParameterSetName='Solve')][switch]$NativeTrial,
    [Parameter(ParameterSetName='Solve')][ValidateRange(1,2000)][int]$MaxEvaluations,
    [Parameter(Mandatory)][ValidateRange(1,4)][int]$Team,
    [ValidateSet(2,4,8,16,32)][int]$Speed = 4,
    [string]$Solver = (Join-Path $PSScriptRoot '../../target/debug/battle-solver.exe'),
    [switch]$SkipStory,
    [ValidateRange(0,20)][int]$RetryLimit = 0,
    [Parameter(Mandatory, ParameterSetName='Solve')]
    [Parameter(ParameterSetName='Sealed')][string]$Roster
)
$ErrorActionPreference = 'Stop'
if ($RetryLimit -and !$Roster) { throw '启用失败重搜时须提供原名单 -Roster' }
Import-Module (Join-Path $PSScriptRoot '../../scripts/lib/ClientAudit.psm1')
Import-Module (Join-Path $PSScriptRoot '../../scripts/lib/ClientRuntimeAudit.psm1')
$launch = Get-Content -LiteralPath $LaunchPath -Raw | ConvertFrom-Json
$game = Get-Process -Id $launch.gamePid
if ($game.Path -ne $launch.gameExe -or $launch.gameUrl -notmatch '^http://127\.0\.0\.1:\d+$') {
    throw '需要指定本机隔离私服启动的游戏进程'
}
$bridge = $launch.bridgeExe
function Invoke-PracticeCommand($Name, $Parameters) {
    $reply = Invoke-ClientAuditAutomation -BridgeExe $bridge -Command $Name -Params $Parameters
    if ($reply.state -ne 'completed') { throw "客户端未确认 $Name" }
    return $reply.result
}
function Invoke-PracticePage([string]$Action = '') {
    $code = @"
local solver=DTNEXT_CLIENT_SOLVER
assert(solver.localSession()=='$($launch.gameUrl)' and not solver.active(),'private session changed or busy')
local n=DTNEXT_MAA_NAVIGATION.new()
local x=n:snapshot()
assert(x,'no native screen')
$Action
return DTNEXT_BATTLE.json({screen=x.screen,stage=x.stageId,difficulty=x.difficulty,ready=x.resultToken~=nil})
"@
    return Invoke-ClientAuditLua -BridgeExe $bridge -Code $code
}
function Wait-PracticePage([string]$Screen) {
    $until = (Get-Date).AddSeconds(18)
    do {
        Start-Sleep -Milliseconds 450
        $page = Invoke-PracticePage
        if ($page.screen -eq $Screen -and ($Screen -ne 'result' -or $page.ready)) { return $page }
        if ($page.screen -eq 'blocked') { break }
    } while ((Get-Date) -lt $until)
    throw "等待 $Screen 时停在 $($page.screen)"
}
function Exit-PracticeResult($Receipt) {
    $id = $Receipt.battleId
    if ($id -notmatch '^[a-zA-Z0-9_-]+$') { throw '结算场次不明' }
    $outcome = if ($Receipt.replayOutcome) { $Receipt.replayOutcome.result } else { $Receipt.nativeResult }
    if ($outcome -ne 1) {
        $until = (Get-Date).AddSeconds(30)
        do {
            $page = Invoke-PracticePage
            if ($page.screen -eq 'failure_prompt') {
                $null = Invoke-PracticePage "assert(x.screen=='failure_prompt' and x.battleId=='$id'); x.failurePanel:OnPanelClicked()"
                break
            }
            if ($page.screen -eq 'result') { break }
            Start-Sleep -Milliseconds 450
        } while ((Get-Date) -lt $until)
    }
    $null = Wait-PracticePage result
    $until = (Get-Date).AddSeconds(24)
    do {
        $step = Invoke-PracticePage @"
assert(x.screen=='result' and x.resultToken and x.battleId=='$id')
local ticket={}
local status=n:_perform('settle',nil,x,ticket)
assert(status~='error')
do return DTNEXT_BATTLE.json({sent=ticket.homeSent==true}) end
"@
        if ($step.sent) { $null = Wait-PracticePage menu; return }
        Start-Sleep -Milliseconds 500
    } while ((Get-Date) -lt $until)
    throw '等待原生结算动画超时'
}
function Open-PracticeSquad($Plan) {
    $stage = $Plan.stageId
    $difficulty = $Plan.difficulty
    if ($stage -notmatch '^[a-zA-Z0-9_#-]+$' -or $difficulty -notin 1,2) { throw '不支持的关卡或难度' }
    $null = Invoke-PracticePage @"
assert(x.screen=='menu')
local s=n:resolveStage({stage_name='$stage',exactStage=true,difficulty=$difficulty})
assert(s.stage.canPractice==true and s.stageId=='$stage')
local u=CS.Torappu.UI.UIRouteUtil
assert(u.IsRouteToStageSupported())
u.RouteToStage(s.zoneId,s.stageId)
"@
    $page = Wait-PracticePage stage
    if ($difficulty -eq 2 -and $page.difficulty -eq 1) {
        $null = Invoke-PracticePage "assert(x.screen=='stage' and x.model.hardStageId=='$stage'); x.owner:OnBeSpecial()"
        Start-Sleep -Milliseconds 800
        $page = Wait-PracticePage stage
    }
    if ($page.stage -cne $stage -or $page.difficulty -ne $difficulty) { throw "未进入指定关卡 $stage" }
    $part = if ($difficulty -eq 2) { 'hard_part' } else { 'normal_part' }
    $path = "UIPageController/PageContainer/stage_page(Clone)/stage_state_engine/panel_stage_content/state_proxy/stage_preview_state/$part/container/preview_${part}(Clone)/down_part/panel_btn_practise/img_btn_enable/btn_practise"
    $null = Invoke-PracticeCommand ui_click @{path=$path;max_nodes=5000}
    $page = Wait-PracticePage squad
    if ($page.stage -cne $stage -or $page.difficulty -ne $difficulty) { throw '演习编队页与题面不符' }
}

function New-PracticeRetry($Directory, $Attempt) {
    $inputData = Get-Content -LiteralPath (Join-Path $Directory 'input.json') -Raw | ConvertFrom-Json
    $request = Get-Content -LiteralPath (Join-Path $Directory 'request.json') -Raw | ConvertFrom-Json
    if ($request.revision) { throw '派生方案需明确指定下一次操作，停止自动重搜' }
    if ((Get-FileHash -LiteralPath $Roster).Hash -ne $inputData.rosterSha256) { throw '账号快照已变化' }
    $next = Join-Path (Split-Path -Parent $Directory) ("retry-" + [guid]::NewGuid().ToString('N'))
    $constraints = Join-Path $Attempt 'retry-constraints.json'
    $inputData.constraints | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $constraints -Encoding utf8
    $options = @('--stage', $inputData.stageId, '--levels', $inputData.levels, '--roster', $Roster,
        '--run-dir', $next, '--feedback', $Attempt, '--constraints', $constraints, '--goal', $request.goal,
        '--max-squad', $request.maxSquad, '--max-actions', $request.maxActions, '--max-seconds', $request.maxSeconds,
        '--window-ticks', $request.windowTicks, '--max-evaluations', $request.maxEvaluations, '--seed', $request.seed)
    if ($request.estimateFragments) { $options += '--estimate-fragments' }
    if ($request.nativeTrial) { $options += '--native-trial' }
    if ($null -ne $request.searchSeed) { $options += @('--search-seed', $request.searchSeed) }
    & $Solver @options | Out-Host
    if (!(Test-Path -LiteralPath (Join-Path $next 'plan.json'))) { throw "重搜没有产生可执行方案 $next" }
    return $next
}

function Invoke-PracticeEntry($item, [int]$Remaining) {
    $dir = (Resolve-Path -LiteralPath $item).Path
    $planFile = Join-Path $dir 'plan.json'
    $plan = Get-Content -LiteralPath $planFile -Raw | ConvertFrom-Json
    $hash = (Get-FileHash -LiteralPath $planFile).Hash
    $old = @(Get-ChildItem -LiteralPath $dir -Filter 'attempt-*' -Directory -Name)
    Open-PracticeSquad $plan
    $arguments = @('practice','--run-dir', ('"{0}"' -f $dir), '--bridge', ('"{0}"' -f $bridge),
        '--expected-pid', $game.Id, '--team', $Team, '--speed', $Speed)
    if ($SkipStory) { $arguments += '--skip-story' }
    $proc = Start-Process -FilePath $Solver -ArgumentList $arguments -PassThru -WindowStyle Hidden
    $until = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 500
        $fresh = @(Get-ChildItem -LiteralPath $dir -Filter 'attempt-*' -Directory | Where-Object Name -NotIn $old)
        if ($proc.HasExited -or $game.HasExited -or $fresh.Count -gt 1) { throw "未能布置 $dir，请检查场次回执" }
    } until (($fresh.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $fresh[0] 'armed.json'))) -or (Get-Date) -gt $until)
    if ($fresh.Count -ne 1) { throw '未找到唯一的新场次' }
    $attempt = $fresh[0].FullName
    $request = Get-Content -LiteralPath (Join-Path $attempt 'attempt.json') -Raw | ConvertFrom-Json
    $s = Invoke-PracticeCommand client_solver_probe @{action='status';expectedPid=$game.Id}
    if ($s.status -ne 'armed' -or $s.source -ne 'plan' -or $s.stage -cne $plan.stageId -or
        $s.difficulty -ne $plan.difficulty -or $s.planId -ne $hash -or $s.attemptId -ne $request.attemptId -or
        $request.team -ne $Team -or $request.expectedPid -ne $game.Id -or $proc.HasExited) { throw '布置回执不匹配' }
    $null = Invoke-PracticeCommand ui_click @{name='hotspot_startbtn';exact=$true;max_nodes=5000}
    if (!$proc.WaitForExit(1500000)) { throw "等待演习超时 $attempt" }
    $result = Get-Content -LiteralPath (Join-Path $attempt 'result.json') -Raw | ConvertFrom-Json
    $result
    if ($result.attemptId -ne $s.attemptId) { throw '执行场次不一致' }
    if ($proc.ExitCode -ne 0 -or $result.status -ne 'replayed_match') {
        $initial = Join-Path $attempt 'initial.json'
        if ($Remaining -gt 0 -and (Test-Path -LiteralPath $initial)) {
            $first = (Get-Content -LiteralPath $initial -Raw | ConvertFrom-Json).state
            $earlyDefeat = $first.status -eq 'unconfirmed' -and $first.nativeResult -eq 2 -and
                $first.life -eq 0 -and $null -ne $first.firstLeak
            if ($result.replayDefeat -eq $true) {
                $last = (Get-Content -LiteralPath (Join-Path $attempt 'replay.json') -Raw | ConvertFrom-Json).state
                if ($last.attemptId -ne $s.attemptId -or $last.battleId -ne $first.battleId -or
                    $last.replayOutcome.result -ne 2) { throw '复验失败回执不匹配' }
                $retry = New-PracticeRetry $dir $attempt
                Exit-PracticeResult $last
                Invoke-PracticeEntry $retry ($Remaining - 1)
                return
            }
            if ($first.attemptId -eq $s.attemptId -and ($earlyDefeat -or
                ($first.status -eq 'observed_finish' -and $first.goalMet -eq $false))) {
                $retry = New-PracticeRetry $dir $attempt
                Exit-PracticeResult $first
                Invoke-PracticeEntry $retry ($Remaining - 1)
                return
            }
        }
        throw "演习未通过，保留当前画面和记录 $attempt"
    }
    $receipt = (Get-Content -LiteralPath (Join-Path $attempt 'replay.json') -Raw | ConvertFrom-Json).state
    if (!$receipt.verified -or $receipt.attemptId -ne $s.attemptId) { throw '复验场次不一致' }
    Exit-PracticeResult $receipt
}

if ($PSCmdlet.ParameterSetName -eq 'Solve') {
    $null = [IO.Directory]::CreateDirectory($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir))
    foreach ($key in $Stage) {
        if ($key -notmatch '^[a-zA-Z0-9_#-]+$') { throw "需要完整关卡 ID $key" }
        $item = Join-Path $OutputDir ("$key-" + [guid]::NewGuid().ToString('N'))
        $options = @('--stage', $key, '--levels', $Levels, '--roster', $Roster, '--run-dir', $item)
        if ($EstimateFragments) { $options += '--estimate-fragments' }
        if ($NativeTrial) { $options += '--native-trial' }
        if ($MaxEvaluations) { $options += @('--max-evaluations', $MaxEvaluations) }
        if ($Constraints) { $options += @('--constraints', $Constraints) }
        & $Solver @options | Out-Host
        if (!(Test-Path -LiteralPath (Join-Path $item 'plan.json'))) { throw "未封存可执行方案 $item" }
        Invoke-PracticeEntry $item $RetryLimit
    }
} else {
    foreach ($item in $RunDir) {
        Invoke-PracticeEntry $item $RetryLimit
    }
}
