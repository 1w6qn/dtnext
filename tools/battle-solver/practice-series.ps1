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
    [ValidateRange(60,18000)][int]$Ticks = 18000,
    [string]$Solver = (Join-Path $PSScriptRoot '../../target/debug/battle-solver.exe'),
    [switch]$SkipStory,
    [ValidateRange(0,20)][int]$RetryLimit = 0,
    [switch]$ContinueOnDefeat,
    [Parameter(ParameterSetName='Sealed')][switch]$PredictedOnly,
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
        Start-Sleep -Milliseconds 200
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
        $seen = @()
        do {
            # 低练提示和普通失败页可能连续出现。同一原生页面只确认一次。
            $previous = ($seen | ForEach-Object { "[$_]=true" }) -join ','
            $page = Invoke-PracticePage @"
local panel,page=x.failurePanel,x.failurePage
if x.screen=='battle_ending' and x.battleId=='$id' then
  local B=DTNEXT_BATTLE
  local node=n:find('battleFailed',CS.Torappu.Battle.UI.UIBattleFailedState,false,true)
  local p=B.get(node,'_failedPanel')
  local current=B.get(p,'m_currentPage')
  local button=B.get(p,'_raycastBtn')
  if B.get(node,'isActiveNode')==true and B.get(current,'name')=='page_ps_not_enough'
    and p.gameObject.activeInHierarchy and current.gameObject.activeInHierarchy
    and button and button.gameObject.activeInHierarchy and button.interactable
    and B.get(p,'m_isPageSwitching')==false then
    panel,page=p,current
  end
end
if panel and page then
  assert(x.battleId=='$id')
  local seen={$previous}
  local key=page:GetInstanceID()
  if not seen[key] then
    panel:OnPanelClicked()
    return DTNEXT_BATTLE.json({clicked=key})
  end
end
"@
            if ($null -ne $page.clicked) { $seen += [int]$page.clicked }
            if ($page.screen -eq 'result') { break }
            Start-Sleep -Milliseconds 200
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
        Start-Sleep -Milliseconds 250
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
        Start-Sleep -Milliseconds 350
        $page = Wait-PracticePage stage
    }
    if ($page.stage -cne $stage -or $page.difficulty -ne $difficulty) { throw "未进入指定关卡 $stage" }
    $part = if ($difficulty -eq 2) { 'hard_part' } else { 'normal_part' }
    $path = "UIPageController/PageContainer/stage_page(Clone)/stage_state_engine/panel_stage_content/state_proxy/stage_preview_state/$part/container/preview_${part}(Clone)/down_part/panel_btn_practise/img_btn_enable/btn_practise"
    $null = Invoke-PracticeCommand ui_click @{path=$path;max_nodes=5000}
    $page = Wait-PracticePage squad
    if ($page.stage -cne $stage -or $page.difficulty -ne $difficulty) { throw '演习编队页与题面不符' }
}

function Invoke-PracticeSolve($Directory, $Options) {
    # 原生试跑候选与程序错误都返回 2，须结合封存摘要判定。
    $PSNativeCommandUseErrorActionPreference = $false
    & $Solver @Options | Out-Host
    $code = $LASTEXITCODE
    $summary = Join-Path $Directory 'solution.json'
    if ((Test-Path -LiteralPath (Join-Path $Directory 'error.json')) -or !(Test-Path -LiteralPath $summary)) {
        throw "求解失败，退出码 $code，记录目录 $Directory"
    }
    $solution = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
    $file = Join-Path $Directory 'plan.json'
    if ($code -eq 1 -and $solution.status -ceq 'not-found' -and !$solution.planId -and !(Test-Path -LiteralPath $file)) {
        return $null
    }
    $predicted = $code -eq 0 -and $solution.status -ceq 'predicted'
    $trial = $code -eq 2 -and $solution.status -ceq 'candidate' -and $Options -contains '--native-trial'
    if (!($predicted -or $trial) -or !$solution.planId -or (Get-FileHash -LiteralPath $file).Hash -ne $solution.planId) {
        throw "未封存可执行方案，退出码 $code，记录目录 $Directory"
    }
    return $Directory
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
    if ($request.nativeTrial -and !$PredictedOnly) { $options += '--native-trial' }
    if ($null -ne $request.searchSeed) { $options += @('--search-seed', $request.searchSeed) }
    $retry = Invoke-PracticeSolve $next $options
    if (!$retry -and !$ContinueOnDefeat) { throw "重搜没有产生可执行方案 $next" }
    return $retry
}

function Read-PracticeReceipt($Attempt, $Name, $Digest, $Result, $Plan) {
    $file = Join-Path $Attempt "$Name.json"
    if (!$Digest -or (Get-FileHash -LiteralPath $file).Hash -ne $Digest) { throw "$Name 回执摘要不匹配" }
    $state = (Get-Content -LiteralPath $file -Raw | ConvertFrom-Json).state
    if ($state.attemptId -cne $Result.attemptId -or $state.planId -cne $Result.planId -or
        $state.source -cne 'plan' -or $state.stage -cne $Plan.stageId -or $state.difficulty -ne $Plan.difficulty -or
        $state.goal -cne $Plan.goal -or $state.battleId -notmatch '^[a-zA-Z0-9_-]+$') {
        throw "$Name 回执与演习场次不符"
    }
    return $state
}

function Invoke-PracticeEntry($item, [int]$Remaining) {
    $dir = (Resolve-Path -LiteralPath $item).Path
    if ($PredictedOnly) {
        $solution = Get-Content -LiteralPath (Join-Path $dir 'solution.json') -Raw | ConvertFrom-Json
        if ($solution.status -cne 'predicted') { throw "本批次只执行预测达标方案 $dir" }
    }
    $planFile = Join-Path $dir 'plan.json'
    $plan = Get-Content -LiteralPath $planFile -Raw | ConvertFrom-Json
    $hash = (Get-FileHash -LiteralPath $planFile).Hash
    $old = @(Get-ChildItem -LiteralPath $dir -Filter 'attempt-*' -Directory -Name)
    Open-PracticeSquad $plan
    $arguments = @('practice','--run-dir', ('"{0}"' -f $dir), '--bridge', ('"{0}"' -f $bridge),
        '--expected-pid', $game.Id, '--team', $Team, '--speed', $Speed, '--ticks', $Ticks)
    if ($SkipStory) { $arguments += '--skip-story' }
    $proc = Start-Process -FilePath $Solver -ArgumentList $arguments -PassThru -WindowStyle Hidden
    $until = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 250
        $fresh = @(Get-ChildItem -LiteralPath $dir -Filter 'attempt-*' -Directory | Where-Object Name -NotIn $old)
        if ($proc.HasExited -or $game.HasExited -or $fresh.Count -gt 1) {
            if ($proc.HasExited -and $fresh.Count -eq 1) {
                $file = Join-Path $fresh[0].FullName 'result.json'
                if (Test-Path -LiteralPath $file) { Get-Content -LiteralPath $file -Raw | ConvertFrom-Json }
            }
            throw "未能布置 $dir，请检查场次回执"
        }
    } until (($fresh.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $fresh[0] 'armed.json'))) -or (Get-Date) -gt $until)
    if ($fresh.Count -ne 1) { throw '未找到唯一的新场次' }
    $attempt = $fresh[0].FullName
    if (!(Test-Path -LiteralPath (Join-Path $attempt 'armed.json'))) { throw "等待布置回执超时 $attempt" }
    $request = Get-Content -LiteralPath (Join-Path $attempt 'attempt.json') -Raw | ConvertFrom-Json
    $s = Invoke-PracticeCommand client_solver_probe @{action='status';expectedPid=$game.Id}
    if ($s.status -ne 'armed' -or $s.source -ne 'plan' -or $s.stage -cne $plan.stageId -or
        $s.difficulty -ne $plan.difficulty -or $s.planId -ne $hash -or $request.planId -ne $hash -or
        !$s.attemptId -or $s.attemptId -cne $request.attemptId -or
        $request.team -ne $Team -or $request.expectedPid -ne $game.Id -or $proc.HasExited) { throw '布置回执不匹配' }
    $null = Invoke-PracticeCommand ui_click @{name='hotspot_startbtn';exact=$true;max_nodes=5000}
    if (!$proc.WaitForExit(1500000)) { throw "等待演习超时 $attempt" }
    $result = Get-Content -LiteralPath (Join-Path $attempt 'result.json') -Raw | ConvertFrom-Json
    $result
    if ($result.attemptId -cne $s.attemptId -or $result.planId -ne $hash) { throw '执行场次不一致' }
    $won = $proc.ExitCode -eq 0 -and $result.status -ceq 'replayed_match'
    if (!$won -and ($proc.ExitCode -ne 2 -or $result.status -cne 'failed' -or (!$Remaining -and !$ContinueOnDefeat))) {
        throw "演习未通过，退出码 $($proc.ExitCode)，保留当前画面和记录 $attempt"
    }
    $first = Read-PracticeReceipt $attempt initial $result.initialSha256 $result $plan
    if ($won -or $result.replayDefeat -eq $true) {
        $receipt = Read-PracticeReceipt $attempt replay $result.replaySha256 $result $plan
        if ($receipt.battleId -cne $first.battleId) { throw '复验场次不一致' }
        if ($won) {
            if (!$receipt.verified -or $receipt.status -cne 'replayed_match') { throw '缺少复验成功回执' }
            Exit-PracticeResult $receipt
            return
        }
        if ($receipt.status -cne 'recheck_blocked' -or $receipt.replayOutcome.result -ne 2) { throw '复验失败回执不匹配' }
    } else {
        # 客户端会把倍率恢复异常追加到原因中，此时即使已经战败也应保留现场。
        $earlyDefeat = $first.status -ceq 'unconfirmed' -and $first.firstDivergence.phase -ceq 'operation' -and
            $first.reason -ceq 'practice ended before all planned actions were logged' -and
            $first.nativeResult -eq 2 -and $first.life -eq 0 -and $first.firstLeak.leaks -gt 0
        $missedGoal = $first.status -ceq 'observed_finish' -and $first.firstDivergence.phase -ceq 'settlement' -and
            $first.reason -ceq 'native result did not meet plan goal' -and
            $first.goalMet -eq $false -and $first.nativeResult -in 1,2
        if ($result.replaySha256 -or !($earlyDefeat -or $missedGoal)) { throw "演习异常，保留当前画面和记录 $attempt" }
        $receipt = $first
    }
    $retry = if ($Remaining -gt 0) { New-PracticeRetry $dir $attempt }
    Exit-PracticeResult $receipt
    if ($retry) { Invoke-PracticeEntry $retry ($Remaining - 1) }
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
        if (!(Invoke-PracticeSolve $item $options)) { throw "未封存可执行方案 $item" }
        Invoke-PracticeEntry $item $RetryLimit
    }
} else {
    foreach ($item in $RunDir) {
        Invoke-PracticeEntry $item $RetryLimit
    }
}
