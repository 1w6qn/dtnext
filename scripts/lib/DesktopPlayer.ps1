function Get-DeskPlayerUid {
    $uid = $saveUid.Text.Trim()
    if ($uid -cnotmatch '^[A-Za-z0-9_-]{1,64}$') { throw '请输入有效的目标 UID。' }
    return $uid
}

function New-DeskAdminJson($Value) {
    return ,([Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject $Value -Compress -Depth 16)))
}

function Start-DeskPlayerPreview {
    if ($script:api) { throw '等当前请求结束后重新预览。' }
    $script:playerPlan = $null
    $uid = Get-DeskPlayerUid
    $mode = $saveMode.SelectedIndex
    $root = "players/$uid"
    if ($mode -eq 0) { Start-DeskRead "$root/backups" $saveOutput; return }
    if (-not $script:runtime.AdminWrite -or -not $script:ready) { throw '请以允许写入的管理模式重新启动这个本机服务。' }
    if ($mode -in 1,2) {
        $file = Get-Item -LiteralPath (Get-LocalPath $saveFile.Text.Trim())
        if ($file.PSIsContainer -or $file.Length -le 0 -or $file.Length -gt 8MB) { throw '请选择不超过 8 MiB 的存档 JSON。' }
        $body = [IO.File]::ReadAllBytes($file.FullName)
        $plan = @{ Mode=$mode; Uid=$uid; Args=$body; Runtime=$script:runtime; Name=$file.Name; Revision=$script:playerFormRevision }
        Start-DeskRead "$root/import-save?mode=preview" $saveOutput -Body $body -Context $plan -Complete {
            param($result,$plan)
            if ($result.existed -ne ($plan.Mode -eq 2)) { throw '目标存在状态与操作不匹配；请改选创建或覆盖。' }
            if (-not (Test-DeskPlayerForm $plan)) { return }
            $script:playerPlan = $plan
            $verb = if ($plan.Mode -eq 1) { '创建新存档' } else { '先备份现有存档，再覆盖整档' }
            $saveReview.Text = "UID $($plan.Uid) · $verb · $($plan.Name)"
        }
        return
    }
    $id = $saveBackupId.Text.Trim()
    if ($mode -in 4,5 -and $id -cnotmatch '^[0-9a-f]{32}$') { throw '请输入备份列表中的 32 位备份 ID。' }
    if ($mode -eq 3) { $id = [guid]::NewGuid().ToString('N') }
    $plan = @{ Mode=$mode; Uid=$uid; Id=$id; Runtime=$script:runtime; Revision=$script:playerFormRevision }
    if ($mode -eq 4) {
        Start-DeskRead "$root/backups" $saveOutput -Body (New-DeskAdminJson @{action='preview';id=$id}) -Context $plan -Complete {
            param($result,$plan)
            if (-not (Test-DeskPlayerForm $plan)) { return }
            $plan.Guard = $result.guard
            $script:playerPlan = $plan
            $saveReview.Text = "UID $($plan.Uid) · 从 $($plan.Id) 恢复，服务器会保留恢复前的救援备份。"
        }
    } else {
        Start-DeskRead "$root/backups" $saveOutput -Context $plan -Complete {
            param($result,$plan)
            if (-not (Test-DeskPlayerForm $plan)) { return }
            if ($plan.Mode -eq 5 -and -not @($result.entries | Where-Object id -CEQ $plan.Id).Count) { throw '备份已不存在。' }
            $script:playerPlan = $plan
            $saveReview.Text = if ($plan.Mode -eq 3) { "UID $($plan.Uid) · 创建手动备份，不改存档。" }
                else { "UID $($plan.Uid) · 删除备份 $($plan.Id)，不删除现有玩家或存档。" }
        }
    }
}

function Test-DeskPlayerForm($Plan) {
    return $script:ready -and [object]::ReferenceEquals($script:runtime,$Plan.Runtime) -and
        $saveMode.SelectedIndex -eq $Plan.Mode -and $saveUid.Text.Trim() -ceq $Plan.Uid -and
        $Plan.Revision -eq $script:playerFormRevision
}

function Reset-DeskPlayerPlan {
    $script:playerFormRevision++
    $script:playerPlan = $null
    $saveReview.Text = '先预览目标与影响，再提交。'
}

function Submit-DeskPlayerPlan {
    $plan = $script:playerPlan
    if ($script:api -or -not $plan -or -not (Test-DeskPlayerForm $plan) -or -not $script:runtime.AdminWrite) {
        throw '没有可提交的预览，请重新预览。'
    }
    if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先正常退出游戏，再写入本机存档。' }
    Reset-DeskPlayerPlan
    $root = "players/$($plan.Uid)"
    switch ($plan.Mode) {
        1 { Start-DeskRead "$root/import-save?mode=create" $saveOutput -Body $plan.Args }
        2 {
            $backup = [guid]::NewGuid().ToString('N')
            Start-DeskRead "$root/backups" $saveOutput -Body (New-DeskAdminJson @{action='create';id=$backup;label='桌面覆盖前备份'}) -Context $plan -Complete {
                param($result,$plan)
                if (-not $script:ready -or -not [object]::ReferenceEquals($script:runtime,$plan.Runtime) -or
                    (Get-Process Arknights -ErrorAction SilentlyContinue)) {
                    throw '已备份，但客户端或服务状态改变，未覆盖。'
                }
                $saveReview.Text = "覆盖前备份：$($result.backup.id)"
                Start-DeskRead "players/$($plan.Uid)/import-save?mode=replace" $saveOutput -Body $plan.Args
            }
        }
        3 { Start-DeskRead "$root/backups" $saveOutput -Body (New-DeskAdminJson @{action='create';id=$plan.Id;label='桌面手动备份'}) }
        4 { Start-DeskRead "$root/backups" $saveOutput -Body (New-DeskAdminJson @{action='restore';id=$plan.Id;guard=$plan.Guard}) }
        5 { Start-DeskRead "$root/backups" $saveOutput -Body (New-DeskAdminJson @{action='delete';id=$plan.Id}) }
    }
}
