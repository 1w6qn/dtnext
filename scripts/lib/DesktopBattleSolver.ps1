function Get-DeskBattleRunArguments($Release,[string]$Stage,[string]$Roster,[string]$Levels,
    [string]$Worker,[string]$Goal,[int]$Budget,[int]$Seed,[string]$Evidence) {
    if (-not $Stage -or $Stage.Length -gt 120 -or $Stage -match '[\r\n]') { throw '请填写关卡编号或 stageId。' }
    if (-not [IO.File]::Exists($Roster)) { throw '请选择存档或干员名单 JSON。' }
    if (-not ([IO.Directory]::Exists($Levels) -or [IO.File]::Exists($Levels))) { throw '请选择同版本的 LevelData 目录或文件。' }
    $manifestPath = Join-Path $Worker 'stage-manifest.json'
    if (-not [IO.File]::Exists((Join-Path $Worker 'worker.exe')) -or -not [IO.File]::Exists($manifestPath) -or
        (Get-Item -LiteralPath $manifestPath).Length -gt 16MB) { throw '请选择已准备好的独立原生 Worker，不是游戏安装目录。' }
    try { $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json }
    catch { throw '无法读取原生 Worker 的 stage-manifest.json。' }
    if (-not $manifest.localResources.streamingVersionId -or
        $manifest.localResources.streamingVersionId -cne $Release.Assets) {
        throw "原生 Worker 的资源版本（$($manifest.localResources.streamingVersionId)）与所选发布（$($Release.Assets)）不匹配。"
    }
    if ($Goal -notin 'clear','perfect' -or $Budget -notin 1..24) { throw '请选择有效的求解目标和候选预算。' }
    return @('--stage',$Stage,'--roster',$Roster,'--levels',$Levels,'--package',$Release.Package,
        '--verify-with',$Worker,'--goal',$Goal,'--seed',"$Seed",'--max-evaluations',"$Budget",
        '--native-candidates',"$Budget",'--native-output',$Evidence,'--json')
}

function Format-DeskBattleSolution($Report) {
    $result = switch ($Report.status) {
        'verified' { '原生独立回放已达标'; break }
        'not-found' { '候选预算内未达标，不代表无解'; break }
        default { '未能完成原生验证，不计为战败' }
    }
    $rows = [Collections.Generic.List[string]]::new()
    $rows.Add("$($Report.code) $($Report.stageName) · $result")
    $rows.Add("关卡 $($Report.stageId)  /  目标 $($Report.goal)  /  种子 $($Report.seed)  /  原生运行 $($Report.nativeRuns) 次")
    if ($null -ne $Report.elapsedMs) { $rows.Add(('耗时 {0:N1} 秒' -f ($Report.elapsedMs/1000))) }
    if ($Report.native -and $null -ne $Report.native.gameResult) {
        $rows.Add("原生结算：星级 $($Report.native.battleRank) · 生命 $($Report.native.remainingLife)/$($Report.native.maxLife) · 击杀 $($Report.native.killedEnemies) · 漏敌 $($Report.native.missedEnemies)")
    }
    if ($Report.native.error) { $rows.Add("原生错误：$($Report.native.error)") }
    foreach ($warning in $Report.warnings) { if ($warning) { $rows.Add("提示：$warning") } }
    if ($Report.squad) {
        $rows.Add('')
        $rows.Add('编队' + $(if ($Report.status -ne 'verified') { '（候选）' }))
        foreach ($member in $Report.squad) { $rows.Add("  $($member.name) [$($member.charId)] · $($member.skillName)") }
    }
    if ($Report.actions) {
        $rows.Add('')
        $rows.Add('操作时间线（秒；格子从左下角起算）')
        foreach ($action in $Report.actions) {
            $detail = switch ($action.type) {
                'deploy' { "部署 $($action.name) ($($action.row), $($action.col)) $($action.facing)" }
                'skill' { "开技 $($action.name) $($action.skillName)" }
                'retreat' { "撤退 $($action.name)" }
                default { "$($action.type) $($action.name)" }
            }
            $rows.Add(('  {0,8:0.000}  {1}' -f $action.at,$detail))
        }
    }
    return $rows -join [Environment]::NewLine
}

function Start-DeskBattleSolve {
    if ($script:worker) { throw '有操作正在运行，请等它结束。' }
    $release = Selected-Release
    $stage = $solverStage.Text.Trim()
    $roster = Get-LocalPath $solverRoster.Text.Trim()
    $levels = Get-LocalPath $solverLevels.Text.Trim()
    $workerDir = Get-LocalPath $solverWorker.Text.Trim()
    $scratch = Get-LocalPath $solverScratch.Text.Trim()
    if (-not [IO.Directory]::Exists($scratch) -or $scratch -eq [IO.Path]::GetPathRoot($scratch)) {
        throw '请选择为 Worker 准备的独立非 C 盘临时目录。'
    }
    if (-not (Get-Command python -CommandType Application -ErrorAction SilentlyContinue)) {
        throw '现有求解器的原生复验适配器需要 Python；未找到 python。桌面控制台本身不依赖 Python。'
    }
    $exe = Join-Path $repo 'target/release/battle-solver.exe'
    if (-not [IO.File]::Exists($exe)) { throw '请先在「工具 → 项目维护」构建战斗求解器。' }
    $goal = if ($solverGoal.SelectedIndex -eq 0) { 'clear' } else { 'perfect' }
    $root = Join-Path (Join-Path $desktopHome 'reports') ('battle-solver-' + [guid]::NewGuid().ToString('N'))
    $evidence = Join-Path $root 'native'
    $nativeArgs = Get-DeskBattleRunArguments $release $stage $roster $levels $workerDir $goal $solverBudget.Value $solverSeed.Value $evidence
    $null = New-Item -ItemType Directory -Path $root -Force
    $reportPath = Join-Path $root 'report.json'
    $script:solverReportDir = $root
    $script:solverResult = $null
    Start-Task '原生战斗求解' $exe $nativeArgs $reportPath @{
        DTNEXT_WORKER_SCRATCH = $scratch; TEMP = $scratch; TMP = $scratch; TMPDIR = $scratch; PYTHONDONTWRITEBYTECODE = '1'; PYTHONUTF8 = '1'
    }
    $script:worker.Battle = @{ File = $reportPath; Stage = $stage; Cancelled = $false }
    $solverOutput.Text = "$stage · 正在生成候选并运行原生 Worker。报告与证据保存在：$root"
    $solverCard.Parent.Visible = $false
    $solverInputs.Text = '显示参数'
}

function Complete-DeskBattleSolve($Run,[int]$Code) {
    if ($Run.Cancelled) { $solverOutput.Text = '已取消原生求解。已写入的证据保留。'; return '原生求解已取消。' }
    try {
        if ((Get-Item -LiteralPath $Run.File).Length -gt 24MB) { throw '报告超出显示上限。' }
        $report = Get-Content -LiteralPath $Run.File -Encoding UTF8 -Raw | ConvertFrom-Json
        if (-not $report.stageId -or $report.status -notin 'verified','not-found','unverified') {
            throw '未收到可显示的原生求解结果。'
        }
        $script:solverResult = $report
        $solverOutput.Text = Format-DeskBattleSolution $report
        if ($report.status -eq 'verified' -and $Code -eq 0) { return '原生独立回放已达标。' }
        if ($report.status -eq 'not-found') { return '预算内未达标，不代表无解。' }
        return '尚未完成原生验证，请检查结果与工具日志。'
    } catch {
        Add-Line $taskOutput ("[求解报告] " + $_.Exception.Message)
        $solverOutput.Text = "未得到可显示的原生结果（退出码 $Code）。请查看「工具日志」，并检查关卡、同版本地图和 Worker 场景。"
        return '求解未产生可显示的结果，详见工具日志。'
    }
}

function Stop-DeskBattleSolve {
    $child = $script:worker
    if (-not $child -or -not $child.Battle -or $child.Process.HasExited) { return }
    $child.Process.Kill($true)
    $child.Battle.Cancelled = $true
    $statusText.Text = '正在结束本窗口启动的求解任务…'
}
