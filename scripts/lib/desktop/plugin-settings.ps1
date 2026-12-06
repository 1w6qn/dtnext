# Desktop editor exposes only plugin-owned options. Connection, packet capture,
# diagnostics and live-only controls are managed in their respective panels.
$script:desktopPluginSettings = [ordered]@{
    'unity-log' = @('游戏日志'; @{ level='收集级别' })
    'friend-login-time' = @('好友登录时间'; @{ showSeconds='显示秒数'; dateFormat='日期格式'; scanIntervalMs='扫描间隔（毫秒）' })
    'frame-rate' = @('帧率设置'; @{ targetFps='目标帧率'; disableVSync='关闭垂直同步' })
    'postprocess' = @('泛光后处理'; @{ intensity='泛光强度'; thresholdTenths='阈值 × 10' })
    'battle' = @('战斗辅助'; @{})
    'enemy-hp' = @('敌方血量'; @{ fontSize='字号'; scanIntervalMs='扫描间隔（毫秒）' })
    'enemy-inspector' = @('敌方详情'; @{ showRoute='显示路线'; highlight='高亮敌人'; refreshMs='刷新间隔（毫秒）'; position='面板位置' })
    'battle-camera' = @('自由相机'; @{ cameraSpeedPercent='相机速度（%）' })
    'battle-stats' = @('战斗统计'; @{})
    'battle-buffs' = @('入场增益'; @{})
    'battle-timeline' = @('战斗时间线'; @{})
    'maa' = @('MAA 集成'; @{
        copilotEnabled='启用作业模块'; recruitOverlay='显示公招建议'; fightTimes='代理重复次数'
        maaIntervalMs='作业观察间隔（毫秒）'; maaWaitTimeoutSeconds='单步等待上限（秒，0 为不限）'
        maaAutoSquad='自动开刷时按作业编队'; maaSquadIndex='自动编队使用的队伍'; maaRunCount='自动开刷次数'
        fontSize='公招字号'; maxRows='公招推荐组数'; showCandidates='显示候选干员'
    })
    'stronghold-helper' = @('卫戍协议辅助'; @{ autoRefresh='看板自动刷新'; refreshMs='刷新间隔（毫秒）'; horizonSeconds='推演时间上限（秒）' })
}

# These groups are visible, but not editable via this offline page.
$script:desktopPluginReadOnly = [ordered]@{
    'local-service' = @('本地游戏服务'; '请在「设置 → 服务器」修改连接配置。')
    'battle-tools' = @('战斗快捷键'; '请在游戏内插件面板调整。')
    'battle-truth' = @('战斗记录'; '请在游戏内插件面板调整。')
    'battle-rng' = @('随机序列'; '请在游戏内插件面板调整。')
    'battle-training' = @('战斗训练'; '请在游戏内插件面板调整。')
    'network-monitor' = @('网络监控'; '请在游戏内插件面板调整。')
}
function Get-DesktopPluginFingerprint($Config) {
    if ($null -eq $Config.Bytes) { return 'default' }
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Config.Bytes)).ToLowerInvariant()
}

function Invoke-DesktopPluginValidator([string]$Validator, [string[]]$Arguments) {
    $message = & $Validator plugin-config @Arguments 2>$null
    if ($LASTEXITCODE -ne 0) { throw '插件配置未通过客户端桥的校验；未改写配置。' }
    return ($message | Out-String | ConvertFrom-Json -AsHashtable -NoEnumerate)
}

function Get-DesktopPluginSettingsView($Schema, $Config, [string]$Dir, [bool]$Running, [string]$Change) {
    $rows = @(
        foreach ($id in $script:desktopPluginSettings.Keys) {
            $label, $options = $script:desktopPluginSettings[$id]
            $group = $Schema.plugins[$id]
            if ($group.enabled.type -cne 'bool') { continue }
            $values = $Config.Doc.plugins[$id]
            $fields = @(
                foreach ($key in $group.Keys) {
                    if ($key -cne 'enabled' -and -not $options.ContainsKey($key)) { continue }
                    $field = $group[$key]
                    if ($field.type -cnotin @('bool','int','enum')) { continue }
                    $value = if ($null -ne $values -and $values.Contains($key)) { $values[$key] } else { $field.default }
                    @{ key=$key; label=$options[$key]; value=$value; rule=$field }
                }
            )
            @{ id=$id; label=$label; fields=$fields; explanation='' }
        }
        foreach ($id in $script:desktopPluginReadOnly.Keys) {
            $label, $reason = $script:desktopPluginReadOnly[$id]
            $field = $Schema.plugins[$id].enabled
            if ($field.type -cne 'bool') { continue }
            $values = $Config.Doc.plugins[$id]
            $value = if ($null -ne $values -and $values.Contains('enabled')) { $values.enabled } else { $field.default }
            @{ id=$id; label=$label; fields=@(@{ key='enabled'; label=$null; value=$value; rule=$field }); explanation=$reason }
        }
    )
    return @{ path=$Dir; running=$Running; rows=$rows; revision=(Get-DesktopPluginFingerprint $Config); change=$Change }
}

function Set-DesktopPluginSetting(
    [string]$Dir, [string]$Id, [string]$Key, $Value, [string]$Revision,
    [string]$BackupDir, [string]$Validator, $Schema
) {
    if ($Id -cnotin $script:desktopPluginSettings.Keys -or
        ($Key -cne 'enabled' -and $Key -cnotin $script:desktopPluginSettings[$Id][1].Keys)) {
        throw '只能修改本页列出的插件选项。'
    }
    $rule = $Schema.plugins[$Id][$Key]
    if (-not $rule -or $rule.type -cnotin @('bool','int','enum')) { throw '当前客户端桥不支持此选项。' }
    if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先退出游戏；未改动插件配置。' }
    $before = Get-DesktopPluginConfig $Dir
    if ((Get-DesktopPluginFingerprint $before) -cne $Revision) { throw '配置已变化。请重新读取插件列表再修改。' }
    $values = $before.Doc.plugins[$Id]
    $original = if ($null -ne $values -and $values.Contains($Key)) { $values[$Key] } else { $rule.default }
    if ((ConvertTo-Json -InputObject $Value -Compress) -ceq (ConvertTo-Json -InputObject $original -Compress)) { return $false }
    if ($null -eq $values) { $values = @{}; $before.Doc.plugins[$Id] = $values }
    $values[$Key] = $Value

    $temp = $before.Path + '.' + [guid]::NewGuid().ToString('N') + '.tmp'
    try {
        $json = ConvertTo-Json -InputObject $before.Doc -Depth 100 -WarningAction Stop
        if ([Text.Encoding]::UTF8.GetByteCount($json) -gt 512KB) { throw '插件配置超过大小上限。' }
        $bytes = [Text.Encoding]::UTF8.GetBytes($json)
        $writer = [IO.File]::Open($temp,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $writer.Write($bytes,0,$bytes.Length); $writer.Flush($true) } finally { $writer.Dispose() }
        $null = Invoke-DesktopPluginValidator $Validator @('--check',$temp)
        if ($null -ne $before.Bytes) {
            $backupDirectory = Get-Item -LiteralPath $BackupDir
            for ($parent=$backupDirectory; $parent; $parent=$parent.Parent) {
                if (($parent -isnot [IO.DirectoryInfo]) -or ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                    throw '插件配置备份目录不安全；未改写。'
                }
            }
            $backup = Join-Path $BackupDir "plugins-$Revision.json"
            if (-not (Test-Path -LiteralPath $backup)) {
                $writer = [IO.File]::Open($backup,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                try { $writer.Write($before.Bytes,0,$before.Bytes.Length); $writer.Flush($true) } finally { $writer.Dispose() }
            }
            $item = Get-Item -LiteralPath $backup
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                $item.Length -ne $before.Bytes.Length -or (Get-FileHash -LiteralPath $backup).Hash -ine $Revision) {
                throw '备份与原配置不符；未改写。'
            }
        }
        if ((Get-Process Arknights -ErrorAction SilentlyContinue) -or
            (Get-DesktopPluginFingerprint (Get-DesktopPluginConfig $Dir)) -cne $Revision) {
            throw '配置或客户端状态已变化；未改写。'
        }
        if ($null -ne $before.Bytes) {
            [IO.File]::Replace($temp,$before.Path,[System.Management.Automation.Language.NullString]::Value)
        } else {
            [IO.File]::Move($temp,$before.Path)
        }
        return $true
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
    }
}
