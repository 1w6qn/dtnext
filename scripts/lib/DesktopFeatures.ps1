function New-DeskReportPath([string]$Stem,[string]$Extension) {
    $dir = Join-Path $desktopHome 'reports'
    $null = New-Item -ItemType Directory -Path $dir -Force
    return Join-Path $dir ("$Stem-" + [guid]::NewGuid().ToString('N') + $Extension)
}

function Show-DeskTask {
    $logTabs.SelectedTab = $taskLogPage
    Select-DesktopPage $logPage
}

function Start-HistoryCatalog {
    $r = Selected-Release
    $output = New-DeskReportPath 'history' '.json'
    Start-Task '导出历史活动目录' $serverExe @('--package',$r.Package,'--history-list','--history-list-json') $output
    Add-Line $taskOutput "完整历史活动目录：$output"
    Show-DeskTask
}

function Start-AssetProfileAudit([string]$Path) {
    if ($script:worker) { throw '请等待当前工具结束。' }
    if ($Path) { $profile = Get-LocalPath $Path }
    else {
        $choice = [Windows.Forms.OpenFileDialog]::new()
        $choice.InitialDirectory = $repo
        $choice.Filter = 'TOML 配置 (*.toml)|*.toml'
        $choice.RestoreDirectory = $true
        try {
            if ($choice.ShowDialog($form) -ne 'OK') { return }
            $profile = Get-LocalPath $choice.FileName
        } finally { $choice.Dispose() }
    }
    if (-not [IO.File]::Exists($profile)) { throw '请选择已有的资源分发 TOML。' }
    $r = Selected-Release
    $auditHome = Join-Path $desktopHome 'asset-audit'
    $conf = Write-DesktopProfile $r $auditHome 18443 18444 $false
    $output = New-DeskReportPath 'asset-conflicts' '.json'
    Start-Task '离线检查资源分发配置' $serverExe @('--config',$conf.Config,'--resource-release',$r.Id,
        '--asset-profile',$profile,'--check-asset-distribution','--asset-conflicts') $output
    Add-Line $taskOutput "冲突与实际来源报告：$output"
    Show-DeskTask
}

function Read-DeskBattleDocument([string]$Path) {
    $full = Get-LocalPath $Path.Trim()
    $item = Get-Item -LiteralPath $full
    if ($item.PSIsContainer -or $item.Length -le 0 -or $item.Length -gt 16MB) {
        throw '请选择大小在 1 字节到 16 MiB 之间的 JSON 文件。'
    }
    $doc = [IO.File]::ReadAllText($full) | ConvertFrom-Json -AsHashtable -Depth 100 -NoEnumerate
    if ($doc -isnot [System.Collections.IDictionary]) { throw '需要 Journal 或原生回放结果的 JSON 对象。' }
    return $doc
}

function Show-DeskBattleDocument {
    $doc = Read-DeskBattleDocument $battleFile.Text
    if ($doc.source -ceq 'native-il2cpp') {
        $summary = [ordered]@{ source=$doc.source; status=$doc.status; completed=$doc.completed; battleStatsProduced=$doc.battleStatsProduced }
        foreach ($key in 'stageId','levelId','battleRank','completeProgress','completeTime','lifePoint','maxLifePoint','error','probeReport') {
            if ($doc.Contains($key)) { $summary[$key] = $doc[$key] }
        }
        if ($doc.stats -is [System.Collections.IDictionary]) {
            $summary['击杀数'] = $doc.stats.killedEnemiesCnt
            $summary['漏怪数'] = $doc.stats.missedEnemiesCnt
        }
        foreach ($key in 'observation','prediction','checkpointProof') {
            if ($doc.Contains($key)) { $summary[$key] = '见原始结果文件' }
        }
        $replayOutput.Text = ConvertTo-Json -InputObject $summary -Depth 12
        $statusText.Text = '已读取原生结果；没有启动模拟或结算。'
        return
    }
    $journal = if ($doc.journal -is [System.Collections.IDictionary]) { $doc.journal } else { $doc }
    if ($journal.logs -isnot [System.Array] -or $journal.squad -isnot [System.Array]) {
        throw '没有识别到 Journal 的 squad 和 logs，也不是原生结果报告。'
    }
    $overview = [ordered]@{
        stageId = if ($doc.stageId) { $doc.stageId } else { $journal.metadata.stageId }
        randomSeed = $journal.randomSeed
        squadSize = $journal.squad.Count
        operations = $journal.logs.Count
        shown = [Math]::Min($journal.logs.Count,200)
    }
    $table = [Text.StringBuilder]::new()
    [void]$table.AppendLine((ConvertTo-Json -InputObject $overview -Depth 4))
    [void]$table.AppendLine('编号   时间（秒）   操作码   干员 ID   坐标 (row,col)')
    $index = 0
    foreach ($op in ($journal.logs | Select-Object -First 200)) {
        $index++
        if ($op -isnot [System.Collections.IDictionary]) { continue }
        $charId = [string]$op.signiture.charId
        if ($charId -cnotmatch '^[A-Za-z0-9_@#-]{1,100}$') { $charId = '—' }
        $row = if ($op.pos) { "($($op.pos.row),$($op.pos.col))" } else { '—' }
        [void]$table.AppendLine(('{0,4}   {1,-12} {2,-7} {3,-24} {4}' -f $index,$op.timestamp,$op.op,$charId,$row))
    }
    $replayOutput.Text = $table.ToString()
    $statusText.Text = '已读取 Journal；操作码与时间取自原始记录。'
}

function Start-StrongholdRead([switch]$Next) {
    $mode = $strongholdMode.SelectedIndex
    $key = $strongholdKey.Text.Trim()
    if ($Next) {
        if (-not $script:roomCursor -or $mode -ne 0) { return }
        $key = $script:roomCursor
    }
    if (($mode -ne 0 -or $Next) -and $key -cnotmatch '^[A-Za-z0-9_-]{1,80}$') { throw '请输入有效的房间号或 UID。' }
    $uri = switch ($mode) {
        0 { 'stronghold/rooms?limit=20' + $(if ($Next) { '&after=' + $key }) }
        1 { "stronghold/rooms/$key" }
        2 { "stronghold/players/$key" }
        default { throw '请选择查询类型。' }
    }
    $script:roomCursor = $null
    Start-DeskRead $uri $strongholdOutput -RoomList:($mode -eq 0)
}
