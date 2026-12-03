#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$GameDir, [string]$InstallStatePath, [string]$Package, [string]$ServerExe,
    [string]$AssetRoot, [string]$HistoryRoot, [string]$MainWorkDir,
    [ValidateRange(5,180)][int]$StartupTimeoutSeconds = 45,
    [switch]$List, [string]$CheckActivity, [string]$EnterActivity, [string]$VerifyActivityService,
    [switch]$UseStartingRoster, [string]$ExpectedResourceVersion, [long]$ExpectedHistoryTime,
    [ValidatePattern('^[A-Za-z0-9_-]{1,96}$')][string]$Slot = 'default',
    [ValidateRange(0,366)][int]$Day, [switch]$Rewards
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $AssetRoot) { $AssetRoot = Join-Path $repo 'data/resource-cache/resource-history' }
if (-not $HistoryRoot) { $HistoryRoot = Join-Path $repo 'run/activity-history' }
if (-not $MainWorkDir) { $MainWorkDir = Join-Path $repo 'run/client-service' }
$AssetRoot = [IO.Path]::GetFullPath($AssetRoot)
$HistoryRoot = [IO.Path]::GetFullPath($HistoryRoot)
if (-not $ServerExe) {
    $ServerExe = @((Join-Path $repo 'target/client-service-build/debug/dtnext.exe'),
                  (Join-Path $repo 'target/debug/dtnext.exe')) |
        Where-Object { [IO.File]::Exists($_) } | Select-Object -First 1
}
if (-not $ServerExe) { throw '找不到 dtnext.exe，请先构建 dtnext-bin。' }
$ServerExe = (Resolve-Path -LiteralPath $ServerExe).Path
if (-not $Package) {
    $releaseRoot = Join-Path $repo 'data/resources'
    $pointer = Join-Path $releaseRoot 'current.json'
    if ([IO.File]::Exists($pointer)) {
        $release = ([IO.File]::ReadAllText($pointer) | ConvertFrom-Json).release
        if ($release -cnotmatch '^[0-9a-f]{64}$') { throw '发布 ID 无效；可用 -Package 指定内容包。' }
        $folder = Join-Path $releaseRoot "releases/$release"
        $manifest = Join-Path $folder 'release.json'
        if ((Get-FileHash -LiteralPath $manifest).Hash -ne $release) { throw '发布描述摘要不匹配。' }
        $relative = ([IO.File]::ReadAllText($manifest) | ConvertFrom-Json).package
        if ($relative -cmatch '^pkg/[0-9a-f]{64}$') { $Package = Join-Path $folder $relative }
    }
    if (-not $Package) {
        $Package = Get-ChildItem -LiteralPath (Join-Path $repo 'data/pkg') -Directory -ErrorAction SilentlyContinue |
            Where-Object { [IO.File]::Exists((Join-Path $_.FullName 'manifest.json')) } |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
}
if (-not $Package) { throw '找不到内容包，请先准备资源或用 -Package 指定内容包。' }
$Package = (Resolve-Path -LiteralPath $Package).Path

function Start-HistoryProcess([string[]]$Command, [switch]$Service) {
    $info = [Diagnostics.ProcessStartInfo]::new($ServerExe)
    $info.WorkingDirectory = $repo
    $info.UseShellExecute = $false
    $info.CreateNoWindow = -not $Service
    $info.RedirectStandardInput = [bool]$Service
    $info.RedirectStandardOutput = -not $Service -or [bool]($EnterActivity -or $VerifyActivityService)
    $info.RedirectStandardError = -not $Service
    if (-not $Service) {
        $info.StandardOutputEncoding = [Text.Encoding]::UTF8
        $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    }
    foreach ($arg in $Command) { $info.ArgumentList.Add($arg) }
    [Diagnostics.Process]::Start($info)
}

function Invoke-HistoryQuery([string[]]$Command) {
    $child = Start-HistoryProcess $Command
    try {
        $out = $child.StandardOutput.ReadToEndAsync()
        $err = $child.StandardError.ReadToEndAsync()
        $until = [DateTime]::UtcNow.AddMinutes(3)
        while (-not $child.WaitForExit(80)) {
            if ($script:form) { [Windows.Forms.Application]::DoEvents() }
            if ([DateTime]::UtcNow -ge $until) {
                $child.Kill()
                throw '历史活动检查超时；未启动服务。'
            }
        }
        if ($child.ExitCode -ne 0) { throw $err.GetAwaiter().GetResult().Trim() }
        $out.GetAwaiter().GetResult() | ConvertFrom-Json -AsHashtable
    } finally { $child.Dispose() }
}

function Get-HistoryCheck([string]$Id, [string]$Name, [int]$AtDay, [bool]$InRewards) {
    if ($Id -cnotmatch '^[A-Za-z0-9_-]{1,96}$' -or $Name -cnotmatch '^[A-Za-z0-9_-]{1,96}$') {
        throw '活动 ID 或槽名无效。'
    }
    if ($InRewards -and $AtDay) { throw '只可选择漫游日或领奖期之一。' }
    $cmd = @('--package', $Package, '--history-activity', $Id, '--history-assets', 'windows',
             '--history-asset-root', $AssetRoot, '--history-root', $HistoryRoot, '--history-slot', $Name, '--history-check')
    if ($EnterActivity -or $VerifyActivityService) { $cmd += '--history-cache-only' }
    if ($InRewards) { $cmd += '--history-rewards' }
    if ($AtDay) { $cmd += @('--history-day', [string]$AtDay) }
    Invoke-HistoryQuery $cmd
}

$script:form = $null
$catalogArgs = @('--package', $Package, '--history-list', '--history-list-json')
if ($List) {
    Invoke-HistoryQuery $catalogArgs | ConvertTo-Json -Depth 8
    return
}
if ($CheckActivity) {
    Get-HistoryCheck $CheckActivity $Slot $Day ([bool]$Rewards) | ConvertTo-Json -Depth 8
    return
}

if (-not $IsWindows) { throw '历史活动图形启动器仅支持 Windows。' }
if (-not ($EnterActivity -or $VerifyActivityService)) {
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -AssemblyName System.Drawing
}
if (-not $VerifyActivityService) {
if (-not $InstallStatePath) { $InstallStatePath = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json' }
$InstallStatePath = (Resolve-Path -LiteralPath $InstallStatePath).Path
$install = [IO.File]::ReadAllText($InstallStatePath) | ConvertFrom-Json
if (-not $GameDir) { $GameDir = $install.gameDir }
$GameDir = (Resolve-Path -LiteralPath $GameDir).Path
if ($GameDir -ne (Resolve-Path -LiteralPath $install.gameDir).Path) { throw '游戏目录和桥安装状态不匹配。' }
}

function Assert-Client($Plan) {
    # PE ProductVersion 是 Unity 版本。仅识别已知 PC PlayerSettings 布局，未知布局拒绝猜测。
    $path = Join-Path $GameDir 'Arknights_Data/globalgamemanagers'
    if ((Get-Item -LiteralPath $path).Length -gt 16MB) { throw '无法识别客户端版本。' }
    $raw = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($path))
    $versions = @([regex]::Matches($raw,
        '\x01\x00\x01\x01\x01\x00\x00\x00(?<len>[\x05-\x10])\x00\x00\x00(?<ver>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00') |
        Where-Object { $_.Groups['ver'].Length -eq [int][char]$_.Groups['len'].Value } |
        ForEach-Object { $_.Groups['ver'].Value } | Sort-Object -Unique)
    if ($versions.Count -ne 1) { throw '无法从此客户端识别唯一版本；未切换。' }
    if ($versions[0] -cne $Plan.assets.clientVersion) {
        throw "此期需要客户端 $($Plan.assets.clientVersion)，当前为 $($versions[0])。不会自动更新或降级。"
    }
}

function Get-MainRoster {
    $launch = [IO.File]::ReadAllText((Join-Path $MainWorkDir 'launch.state.json')) | ConvertFrom-Json
    $base = [uri]$launch.manageUrl
    if ($launch.authMode -ne 'single' -or $base.Scheme -ne 'http' -or $base.Host -ne '127.0.0.1' -or
        $base.UserInfo -or $base.PathAndQuery -ne '/' -or $base.Fragment) { throw '常规本机服务不可用。' }
    $owner = Get-Process -Id ([int]$launch.serverPid)
    try {
        if ($owner.Path -ne $launch.serverExe -or $owner.StartTime.ToUniversalTime().Ticks -ne [long]$launch.serverStartUtcTicks -or
            -not (Get-NetTCPConnection -State Listen -LocalAddress 127.0.0.1 -LocalPort $base.Port -OwningProcess $owner.Id -ErrorAction SilentlyContinue)) {
            throw '没有找到原常规私服的监听进程。'
        }
        $token = [IO.File]::ReadAllText((Join-Path $MainWorkDir 'state/admin-token')).Trim()
        $url = [uri]::new($base, '/admin/v1/players/1/partitions/troop')
        $reply = Invoke-RestMethod -Uri $url -Headers @{ Authorization = "Bearer $token" } -TimeoutSec 3 -NoProxy -MaximumRedirection 0
        if (-not $reply.ok -or $null -eq $reply.data.json.chars) { throw '未读取到主档拥有干员。' }
        foreach ($char in $reply.data.json.chars.PSObject.Properties.Value) {
            if ($char.charId -cmatch '^char_[a-zA-Z0-9_]{1,99}$') { [string]$char.charId }
        }
    } finally { $owner.Dispose() }
}

function Stop-RoamServer($Process) {
    try {
        if (-not $Process.HasExited) {
            $Process.StandardInput.Close()
            if (-not $Process.WaitForExit(30000)) { throw '漫游服务还在保存；没有强制结束进程。' }
        }
        if ($Process.ExitCode -ne 0) { throw "漫游服务退出码：$($Process.ExitCode)，请检查控制台。" }
    } finally { $Process.Dispose() }
}

function Restore-Client($Launch) {
    $switch = $Launch.Switch
    if (-not $switch.configChanged) { return }
    $path = $switch.pluginConfigPath
    if (-not [IO.File]::Exists($path) -or (Get-FileHash -LiteralPath $path).Hash -ne $switch.pluginConfigSha256) {
        throw '插件配置已由外部修改，未覆盖。'
    }
    if ($Launch.ConfigExisted) {
        $temp = "$path.$([guid]::NewGuid().ToString('N')).tmp"
        try {
            [IO.File]::Copy($switch.configBackup, $temp)
            $expect = [IO.Path]::GetFileName($switch.configBackup).Split('.')[1]
            if ((Get-FileHash -LiteralPath $temp).Hash -ne $expect) { throw '原配置备份校验失败。' }
            [IO.File]::Replace($temp, $path, [System.Management.Automation.Language.NullString]::Value)
        } finally { if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) } }
    } else { [IO.File]::Delete($path) }
}

function Start-Roam($Plan, [string[]]$Roster, [switch]$VerifyOnly) {
    if (-not $VerifyOnly) {
        Assert-Client $Plan
        if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先正常退出游戏。' }
    }
    $reserve = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $reserve.Start()
    try { $port = $reserve.LocalEndpoint.Port } finally { $reserve.Stop() }
    $cmd = @('--package', $Package, '--history-activity', [string]$Plan.activity, '--history-assets', 'windows',
        '--history-asset-root', $AssetRoot, '--history-root', $HistoryRoot, '--history-slot', [string]$Plan.slot,
        '--history-at', [string]$Plan.time, '--history-resource-version', [string]$Plan.assets.resVersion,
        '--listen', "127.0.0.1:$port", '--history-parent-stdin')
    $rosterFile = $null
    $child = $null
    try {
        if ($null -eq $Plan.savedTime -and $Roster.Count) {
            $rosterFile = [IO.Path]::GetTempFileName()
            $ids = @($Roster | Sort-Object -Unique)
            [IO.File]::WriteAllText($rosterFile, (ConvertTo-Json -InputObject $ids -Compress))
            $cmd += @('--history-roster', $rosterFile)
        }
        $child = Start-HistoryProcess $cmd -Service
        if ($EnterActivity -or $VerifyActivityService) {
            $null = $child.StandardOutput.BaseStream.CopyToAsync([Console]::OpenStandardError())
        }
        $base = "http://127.0.0.1:$port"
        $until = [DateTime]::UtcNow.AddSeconds($StartupTimeoutSeconds)
        do {
            if ($child.HasExited) { throw "漫游服务启动失败（退出码 $($child.ExitCode)），请检查控制台。" }
            try {
                $time = Invoke-RestMethod "$base/general/v1/server_time" -TimeoutSec 1 -NoProxy -MaximumRedirection 0
                $version = Invoke-RestMethod "$base/config/prod/official/Windows/version" -TimeoutSec 1 -NoProxy -MaximumRedirection 0
                $ready = $time.status -eq 0 -and $time.data.serverTime -eq $Plan.time -and
                    $version.clientVersion -ceq $Plan.assets.clientVersion -and $version.resVersion -ceq $Plan.assets.resVersion
            } catch { $ready = $false }
            if ($script:form) { [Windows.Forms.Application]::DoEvents() }
            if (-not $ready) { Start-Sleep -Milliseconds 180 }
        } until ($ready -or [DateTime]::UtcNow -ge $until)
        if (-not $ready -or $child.HasExited) { throw '漫游未通过时钟和资源版本检查。' }
        if (-not (Get-NetTCPConnection -LocalAddress 127.0.0.1 -LocalPort $port -State Listen -OwningProcess $child.Id -ErrorAction SilentlyContinue)) {
            throw '漫游服务未拥有对应监听端口。'
        }
        if ($VerifyOnly) {
            $service = $child
            $child = $null
            Stop-RoamServer $service
            return [ordered]@{activity=$Plan.activity;slot=$Plan.slot;time=$Plan.time;savedTime=$Plan.savedTime;verifiedService=$true;assets=$Plan.assets}
        }
        Assert-Client $Plan
        $launchArgs = @{
            Mode = 'Private'; HistoryResources = $true; PassThru = $true; GameDir = $GameDir
            InstallStatePath = $InstallStatePath; Port = $port; WorkDir = (Join-Path $HistoryRoot 'launcher')
        }
        $launch = & (Join-Path $PSScriptRoot 'start-client.ps1') @launchArgs
        $session = [pscustomobject]@{ Server = $child; Launch = $launch }
        $child = $null
        $session
    } finally {
        if ($rosterFile) { [IO.File]::Delete($rosterFile) }
        if ($child) { try { Stop-RoamServer $child } catch { Write-Warning $_.Exception.Message } }
    }
}

$mutex = [Threading.Mutex]::new($false, 'Local\DoctorateNext.HistoryLauncher')
if ($EnterActivity -or $VerifyActivityService) {
    $taken = $false
    try {
        try { $taken = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $taken = $true }
        if (-not $taken) { throw '历史活动已经在另一个窗口运行。' }
        $id = if ($VerifyActivityService) { $VerifyActivityService } else { $EnterActivity }
        $plan = Get-HistoryCheck $id $Slot $Day ([bool]$Rewards)
        if ($VerifyActivityService) {
            $testBase = (Join-Path $repo 'tmp') + [IO.Path]::DirectorySeparatorChar
            if (-not $HistoryRoot.StartsWith($testBase,[StringComparison]::OrdinalIgnoreCase)) {
                throw '仅允许在仓库 tmp 下的隔离漫游槽验证服务。'
            }
            Start-Roam $plan @() -VerifyOnly | ConvertTo-Json -Depth 8
            return
        }
        if ($ExpectedResourceVersion -cne $plan.assets.resVersion -or $ExpectedHistoryTime -ne $plan.time) {
            throw '本地资源版本或槽位时间已变化，请重新检查。'
        }
        $roster = @()
        if ($null -eq $plan.savedTime -and -not $UseStartingRoster) {
            $roster = @(Get-MainRoster)
            if (-not $roster.Count) { throw '未读到本机主档阵容；请明确选择初始阵容。' }
        }
        $session = Start-Roam $plan $roster
        try {
            [Console]::Error.WriteLine('历史活动正在运行，正常退出游戏后将自动停服并还原连接。')
            $session.Launch.Game.WaitForExit()
            while (Get-Process Arknights -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 500 }
        } finally {
            try { Stop-RoamServer $session.Server }
            finally {
                try { Restore-Client $session.Launch } finally { $session.Launch.Game.Dispose() }
            }
        }
        [ordered]@{activity=$plan.activity;slot=$plan.slot;time=$plan.time;restored=$true} | ConvertTo-Json
        return
    } finally {
        if ($taken) { $mutex.ReleaseMutex() }
        $mutex.Dispose()
    }
}
$mutexTaken = $false
try {
    try { $mutexTaken = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $mutexTaken = $true }
    if (-not $mutexTaken) { throw '历史活动启动器已打开。' }
    $catalog = Invoke-HistoryQuery $catalogArgs
    $script:form = [Windows.Forms.Form]::new()
    $form.Text = 'DoctorateNext | 历史活动漫游'
    $form.ClientSize = [Drawing.Size]::new(900,560)
    $form.MinimumSize = [Drawing.Size]::new(760,430)
    $form.StartPosition = 'CenterScreen'
    $form.Font = [Drawing.Font]::new('Microsoft YaHei UI',10)
    $layout = [Windows.Forms.TableLayoutPanel]::new()
    $layout.Dock = 'Fill'; $layout.Padding = [Windows.Forms.Padding]::new(12)
    $layout.ColumnCount = 1; $layout.RowCount = 4
    $null = $layout.RowStyles.Add([Windows.Forms.RowStyle]::new('Absolute',42))
    $null = $layout.RowStyles.Add([Windows.Forms.RowStyle]::new('Percent',100))
    $null = $layout.RowStyles.Add([Windows.Forms.RowStyle]::new('Absolute',42))
    $null = $layout.RowStyles.Add([Windows.Forms.RowStyle]::new('Absolute',62))
    $form.Controls.Add($layout)
    $search = [Windows.Forms.TextBox]::new()
    $search.Dock = 'Top'; $search.PlaceholderText = '搜索活动名称、类型或期次 ID'
    $layout.Controls.Add($search,0,0)
    $grid = [Windows.Forms.DataGridView]::new()
    $grid.Dock = 'Fill'; $grid.ReadOnly = $true; $grid.MultiSelect = $false
    $grid.SelectionMode = 'FullRowSelect'; $grid.AllowUserToAddRows = $false
    $grid.AllowUserToDeleteRows = $false; $grid.RowHeadersVisible = $false; $grid.AutoSizeColumnsMode = 'Fill'
    foreach ($col in @(@('Name','活动'), @('Date','原期开场（北京时间）'), @('Id','期次 ID'), @('Type','类型'))) {
        $index = $grid.Columns.Add($col[0],$col[1])
        $grid.Columns[$index].FillWeight = if ($col[0] -eq 'Name') { 165 } else { 100 }
        $grid.Columns[$index].SortMode = 'NotSortable'
    }
    $layout.Controls.Add($grid,0,1)
    $toolbar = [Windows.Forms.FlowLayoutPanel]::new()
    $toolbar.Dock = 'Fill'; $toolbar.WrapContents = $false
    $slotInput = [Windows.Forms.TextBox]::new()
    $slotInput.Text = $Slot; $slotInput.Width = 100
    $slotCaption = [Windows.Forms.Label]::new()
    $slotCaption.Text = '存档槽'; $slotCaption.AutoSize = $true
    $phase = [Windows.Forms.ComboBox]::new()
    $phase.DropDownStyle = 'DropDownList'; $phase.Width = 145
    $phase.Items.AddRange(@('自动 / 续玩','指定作战日','领奖期'))
    $phase.SelectedIndex = 0
    $dayInput = [Windows.Forms.NumericUpDown]::new()
    $dayInput.Width = 50; $dayInput.Minimum = 1; $dayInput.Maximum = 366; $dayInput.Enabled = $false
    $check = [Windows.Forms.Button]::new(); $check.AutoSize = $true; $check.Text = '检查就绪'
    $enter = [Windows.Forms.Button]::new(); $enter.AutoSize = $true; $enter.Text = '进入 / 续玩'
    $toolbar.Controls.AddRange(@($slotCaption,$slotInput,$phase,$dayInput,$check,$enter))
    $layout.Controls.Add($toolbar,0,2)
    $status = [Windows.Forms.TextBox]::new()
    $status.ReadOnly = $true; $status.Multiline = $true; $status.TabStop = $false
    $status.Dock = 'Fill'; $status.ScrollBars = 'Vertical'
    $status.Text = '选择活动后可直接进入。首次会先校验版本，正常退出游戏后还原原连接。'
    $layout.Controls.Add($status,0,3)
    $script:busy = $false
    $script:session = $null

    function Refresh-HistoryGrid {
        $term = $search.Text.Trim()
        $grid.Rows.Clear()
        foreach ($activity in $catalog.activities) {
            $haystack = @($activity.name,$activity.kind,$activity.id) -join ' '
            if ($term -and -not $haystack.Contains($term,[StringComparison]::OrdinalIgnoreCase)) { continue }
            $date = [DateTimeOffset]::FromUnixTimeSeconds($activity.start).ToOffset([TimeSpan]::FromHours(8)).ToString('yyyy-MM-dd HH:mm')
            $label = if ($activity.name) { $activity.name } else { $activity.id }
            $index = $grid.Rows.Add([object[]]@($label,$date,$activity.id,$activity.kind))
            $grid.Rows[$index].Tag = $activity.id
        }
    }

    function Set-HistoryBusy([bool]$Value) {
        $script:busy = $Value
        $grid.Enabled = -not $Value; $search.Enabled = -not $Value; $toolbar.Enabled = -not $Value
    }

    function Invoke-SelectedHistory([bool]$Launch) {
        if ($script:busy -or $null -eq $grid.CurrentRow) { return }
        Set-HistoryBusy $true
        try {
            $status.Text = '正在核对所选活动、存档和资源清单…'
            $d = if ($phase.SelectedIndex -eq 1) { [int]$dayInput.Value } else { 0 }
            $plan = Get-HistoryCheck $grid.CurrentRow.Tag $slotInput.Text $d ($phase.SelectedIndex -eq 2)
            Assert-Client $plan
            $stateText = if ($null -eq $plan.savedTime) { '新存档' } else { '继续已有存档' }
            $status.Text = "$stateText；客户端 $($plan.assets.clientVersion)，资源 $($plan.assets.resVersion)。资源包在游戏内按需加载。"
            if ($Launch) {
                if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '请先正常退出游戏。' }
                $roster = @()
                if ($null -eq $plan.savedTime) {
                    try { $roster = @(Get-MainRoster) } catch {
                        $answer = [Windows.Forms.MessageBox]::Show($form,'未能从正在运行的常规本机私服读取阵容。改用初始阵容进入？','历史活动阵容','YesNo','Question')
                        if ($answer -ne 'Yes') { return }
                    }
                }
                $status.Text = '漫游版本验证通过，正在启动游戏…'
                $script:session = Start-Roam $plan $roster
                $status.Text = "$($plan.activity) 正在漫游。正常退出游戏后将保存进度并恢复原连接。"
            }
        } catch { $status.Text = $_.Exception.Message }
        finally { if (-not $script:session) { Set-HistoryBusy $false } }
    }

    $search.Add_TextChanged({ Refresh-HistoryGrid })
    $phase.Add_SelectedIndexChanged({ $dayInput.Enabled = $phase.SelectedIndex -eq 1 })
    $check.Add_Click({ Invoke-SelectedHistory $false })
    $enter.Add_Click({ Invoke-SelectedHistory $true })
    $grid.Add_CellDoubleClick({ param($sender,$e) if ($e.RowIndex -ge 0) { Invoke-SelectedHistory $true } })
    $form.Add_FormClosing({ param($sender,$e) if ($script:busy) { $e.Cancel = $true } })
    $timer = [Windows.Forms.Timer]::new()
    $timer.Interval = 750
    $timer.Add_Tick({
        if (-not $script:session -or -not $script:session.Launch.Game.HasExited -or
            (Get-Process Arknights -ErrorAction SilentlyContinue)) { return }
        $session = $script:session
        $script:session = $null
        $issues = @()
        try { Stop-RoamServer $session.Server } catch { $issues += $_.Exception.Message }
        try { Restore-Client $session.Launch } catch { $issues += $_.Exception.Message }
        $session.Launch.Game.Dispose()
        $status.Text = if ($issues) { $issues -join '；' } else { '已保存漫游进度并恢复原连接。同一期、同槽可续玩。' }
        Set-HistoryBusy $false
    })
    Refresh-HistoryGrid
    $timer.Start()
    try { $null = $form.ShowDialog() } finally { $timer.Dispose(); $form.Dispose() }
} finally {
    if ($mutexTaken) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
