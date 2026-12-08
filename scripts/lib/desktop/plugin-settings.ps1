# An options map allows offline edits. Other entries direct the player to their owner.
$inGame = '请在游戏内插件面板调整。'
$script:desktopPluginSettings = [ordered]@{
    'friend-login-time' = @{ label='好友登录时间'; options=@{ showSeconds='显示秒数'; dateFormat='日期格式'; scanIntervalMs='扫描间隔（毫秒）' } }
    'frame-rate' = @{ label='帧率设置'; options=@{ targetFps='目标帧率'; disableVSync='关闭垂直同步' } }
    'postprocess' = @{ label='泛光后处理'; options=@{ intensity='泛光强度'; thresholdTenths='阈值 × 10' } }
    'maa' = @{ label='MAA 集成'; options=@{
        copilotEnabled='启用作业模块'; recruitOverlay='显示公招建议'; fightTimes='代理重复次数'
        maaIntervalMs='作业观察间隔（毫秒）'; maaWaitTimeoutSeconds='单步等待上限（秒，0 为不限）'
        maaAutoSquad='自动开刷时按作业编队'; maaSquadIndex='自动编队使用的队伍'; maaRunCount='自动开刷次数'
        fontSize='公招字号'; maxRows='公招推荐组数'; showCandidates='显示候选干员'
    } }
    'stronghold-helper' = @{ label='卫戍协议辅助'; options=@{ autoRefresh='看板自动刷新'; refreshMs='刷新间隔（毫秒）'; horizonSeconds='推演时间上限（秒）' } }
    'battle' = @{ label='战斗辅助'; options=@{} }
    'enemy-hp' = @{ label='敌方血量'; options=@{ fontSize='字号'; scanIntervalMs='扫描间隔（毫秒）' } }
    'enemy-inspector' = @{ label='敌方详情'; options=@{ showRoute='显示路线'; highlight='高亮敌人'; refreshMs='刷新间隔（毫秒）'; position='面板位置' } }
    'battle-camera' = @{ label='自由相机'; options=@{ cameraSpeedPercent='相机速度（%）' } }
    'battle-stats' = @{ label='战斗统计'; options=@{} }
    'battle-buffs' = @{ label='入场增益'; options=@{} }
    'battle-timeline' = @{ label='帧存档'; options=@{} }
    'battle-tools' = @{ label='战斗快捷键'; explanation=$inGame }
    'battle-truth' = @{ label='战斗记录'; explanation=$inGame }
    'battle-rng' = @{ label='随机序列'; explanation=$inGame }
    'battle-training' = @{ label='战斗训练'; explanation=$inGame }
    'local-service' = @{ label='本地游戏服务'; section='diagnostics'; explanation='请在「设置 → 服务器」修改连接配置。' }
    'unity-log' = @{ label='游戏日志'; section='diagnostics'; options=@{ level='收集级别' } }
    'network-monitor' = @{ label='网络监控'; section='diagnostics'; explanation=$inGame }
}
function Get-DesktopPluginFingerprint($Config) {
    if ($null -eq $Config.Bytes) { return 'default' }
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Config.Bytes)).ToLowerInvariant()
}

function Invoke-DesktopPluginValidator([string]$Validator, [string[]]$Arguments = @()) {
    try {
        $message = & $Validator plugin-config @Arguments 2>$null
        if ($LASTEXITCODE -eq 0) {
            $result = $message | Out-String | ConvertFrom-Json -AsHashtable -NoEnumerate -ErrorAction Stop
            if ($result.plugins -is [System.Collections.IDictionary]) { return $result }
        }
    } catch {}
    throw '插件配置未通过客户端桥的校验；未改写配置。'
}

function Find-DesktopPluginValidator([string]$Repo, [int]$Version, [switch]$RequireBattleChildren) {
    :candidate foreach ($relative in 'target/client-service-build/debug/il2cpp-bridge.exe','target/debug/il2cpp-bridge.exe') {
        $file = Get-Item -LiteralPath (Join-Path $Repo $relative) -ErrorAction SilentlyContinue
        if ($file -isnot [IO.FileInfo] -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        for ($parent = $file.Directory; $parent; $parent = $parent.Parent) {
            if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue candidate }
        }
        try {
            $schema = Invoke-DesktopPluginValidator $file.FullName
            # v1 版本号不随新增字段变化；只有管理页需要战斗子模块的分组信息。
            if ($schema.version -ne $Version -or $schema.plugins['local-service'].historyResources.type -cne 'bool') { continue }
            if ($RequireBattleChildren) {
                if ($schema.battleChildren -isnot [array] -or $schema.battleChildren.Count -eq 0) { continue }
                foreach ($child in $schema.battleChildren) {
                    if ($child.id -isnot [string] -or -not $child.id -or
                        $child.enabledKey -isnot [string] -or -not $child.enabledKey) { continue candidate }
                }
            }
            return [pscustomobject]@{ Path=$file.FullName; Schema=$schema }
        } catch { continue }
    }
}

function Get-DesktopPluginValue($Values, [string]$Key, $Rule) {
    if ($null -ne $Values -and $Values.Contains($Key)) { return $Values[$Key] }
    return $Rule.default
}

function Get-DesktopPluginSettingsView($Schema, $Config, [string]$Dir, [bool]$Running, [string]$Change) {
    $battleChildren = @($Schema.battleChildren | ForEach-Object { $_.id })
    $rows = @(
        foreach ($id in $script:desktopPluginSettings.Keys) {
            $plugin = $script:desktopPluginSettings[$id]
            $group = $Schema.plugins[$id]
            if ($group.enabled.type -cne 'bool') { continue }
            $section = if ($id -ceq 'battle' -or $id -cin $battleChildren) { 'battle' }
                elseif ($plugin.section) { $plugin.section } else { 'general' }
            $values = $Config.Doc.plugins[$id]
            $fields = @(
                foreach ($key in $group.Keys) {
                    if ($key -cne 'enabled' -and $key -cnotin $plugin.options.Keys) { continue }
                    $field = $group[$key]
                    if ($field.type -cnotin @('bool','int','enum')) { continue }
                    $label = if ($key -cne 'enabled') { $plugin.options[$key] }
                    @{ key=$key; label=$label; value=(Get-DesktopPluginValue $values $key $field); rule=$field }
                }
            )
            @{ id=$id; label=$plugin.label; section=$section; fields=$fields; explanation=[string]$plugin.explanation }
        }
    )
    return @{ path=$Dir; running=$Running; rows=$rows; revision=(Get-DesktopPluginFingerprint $Config); change=$Change }
}

function Set-DesktopPluginSetting(
    [string]$Dir, [string]$Id, [string]$Key, $Value, [string]$Revision,
    [string]$BackupDir, [string]$Validator, $Schema
) {
    $plugin = $script:desktopPluginSettings[$Id]
    if ($Id -cnotin $script:desktopPluginSettings.Keys -or $null -eq $plugin.options -or
        ($Key -cne 'enabled' -and $Key -cnotin $plugin.options.Keys)) {
        throw '只能修改本页列出的插件选项。'
    }
    $group = $Schema.plugins[$Id]
    if ($group.enabled.type -cne 'bool') { throw '当前客户端桥不支持此插件。' }
    $rule = $group[$Key]
    if (-not $rule -or $rule.type -cnotin @('bool','int','enum')) { throw '当前客户端桥不支持此选项。' }
    if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先退出游戏；未改动插件配置。' }
    $before = Get-DesktopPluginConfig $Dir
    if ((Get-DesktopPluginFingerprint $before) -cne $Revision) { throw '配置已变化。请重新读取插件列表再修改。' }
    $values = $before.Doc.plugins[$Id]
    $original = Get-DesktopPluginValue $values $Key $rule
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
