#requires -Version 7.0
[CmdletBinding()]
param([string]$ReleaseRoot, [switch]$Smoke, [switch]$Maxed, [ValidateRange(1024,65535)][int]$GamePort=18443,
    [ValidateRange(1024,65535)][int]$ManagePort=18444)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA') {
    throw '请在 Windows 运行 pwsh -NoProfile -STA -File scripts/start-gui.ps1'
}
$repo = Split-Path -Parent $PSScriptRoot
if ([IO.Path]::GetPathRoot($repo) -ieq 'C:\') { throw '请将仓库放到非 C 盘。' }
. (Join-Path $PSScriptRoot 'env.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopGui.ps1')
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[Windows.Forms.Application]::SetHighDpiMode('PerMonitorV2') | Out-Null
[Windows.Forms.Application]::EnableVisualStyles()
$desktopHome = Join-Path $repo 'run/native-gui'
if ($Smoke) { $desktopHome = Join-Path $repo ('tmp/native-gui-smoke-' + $PID) }
$lease = [Threading.Mutex]::new($false, 'Local\DoctorateNext.Desktop.' +
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($desktopHome.ToUpperInvariant()))))
try { $acquired = $lease.WaitOne(0) } catch [Threading.AbandonedMutexException] { $acquired = $true }
if (-not $acquired) { $lease.Dispose(); throw '此仓库的桌面控制台已打开。' }

$pwsh = (Get-Process -Id $PID).Path
$serverExe = Join-Path $repo 'target/debug/dtnext.exe'
$installPath = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
$script:worker = $null
$script:service = $null
$script:probe = $null
$script:api = $null
$script:runtime = $null
$script:ready = $false
$script:fault = $null
$script:smokeDone = $false
$script:nextProbe = [datetime]::MinValue
$script:smokePhase = 0
$script:closeAfterStop = $false
$handler = [Net.Http.HttpClientHandler]::new()
$handler.AllowAutoRedirect = $false
$handler.UseProxy = $false
$http = [Net.Http.HttpClient]::new($handler)
$http.Timeout = [timespan]::FromSeconds(3)
$http.MaxResponseContentBufferSize = 2MB

$ink = [Drawing.ColorTranslator]::FromHtml('#182536')
$muted = [Drawing.ColorTranslator]::FromHtml('#4D6075')
$blue = [Drawing.ColorTranslator]::FromHtml('#134F77')
$paper = [Drawing.ColorTranslator]::FromHtml('#F0F4F8')
$white = [Drawing.Color]::White
$form = [Windows.Forms.Form]::new()
$form.Text = 'DoctorateNext · 原生桌面控制台'
$form.Size = [Drawing.Size]::new(1080,730)
$form.MinimumSize = [Drawing.Size]::new(880,650)
$form.StartPosition = 'CenterScreen'
$form.AutoScaleMode = 'Dpi'
$form.BackColor = $paper
$form.ForeColor = $ink
$form.Font = [Drawing.Font]::new('Microsoft YaHei UI',10)
$form.Padding = [Windows.Forms.Padding]::new(16,8,16,12)
$header = [Windows.Forms.Panel]::new()
$header.Dock = 'Top'
$header.Height = 73
$brand = [Windows.Forms.Label]::new()
$brand.AutoSize = $true
$brand.Font = [Drawing.Font]::new('Microsoft YaHei UI',21,[Drawing.FontStyle]::Bold)
$brand.Text = 'DoctorateNext  /  CONTROL DESK'
$brand.Location = [Drawing.Point]::new(0,3)
$header.Controls.Add($brand)
$subtitle = [Windows.Forms.Label]::new()
$subtitle.AutoSize = $true
$subtitle.ForeColor = $muted
$subtitle.Text = '本地开发工作台  ·  Windows 原生窗口  ·  每个资源版本独立存档'
$subtitle.Location = [Drawing.Point]::new(3,45)
$header.Controls.Add($subtitle)
$tabs = [Windows.Forms.TabControl]::new()
$tabs.Dock = 'Fill'
$tabs.Padding = [Drawing.Point]::new(15,8)
$footer = [Windows.Forms.StatusStrip]::new()
$footer.SizingGrip = $false
$statusText = [Windows.Forms.ToolStripStatusLabel]::new()
$null = $footer.Items.Add($statusText)
$form.Controls.Add($tabs)
$form.Controls.Add($header)
$form.Controls.Add($footer)

function Add-Page([string]$Name) {
    $page = [Windows.Forms.TabPage]::new($Name)
    $page.BackColor = $paper
    $page.Padding = [Windows.Forms.Padding]::new(12)
    $tabs.TabPages.Add($page)
    return $page
}

function Add-Bar($Parent, [int]$Height=48) {
    $row = [Windows.Forms.FlowLayoutPanel]::new()
    $row.Height = $Height
    $row.Dock = 'Top'
    $row.WrapContents = $false
    $row.AutoScroll = $true
    $Parent.Controls.Add($row)
    return $row
}

function Add-Text($Parent, [string]$Caption) {
    $label = [Windows.Forms.Label]::new()
    $label.AutoSize = $true
    $label.Margin = [Windows.Forms.Padding]::new(4,10,8,0)
    $label.Text = $Caption
    $Parent.Controls.Add($label)
    return $label
}

function Add-Button($Parent, [string]$Caption, [scriptblock]$Action, [switch]$Primary) {
    $button = [Windows.Forms.Button]::new()
    $button.Text = $Caption
    $button.AutoSize = $true
    $button.Height = 34
    $button.Padding = [Windows.Forms.Padding]::new(9,0,9,0)
    if ($Primary) { $button.FlatStyle = 'Flat'; $button.BackColor = $blue; $button.ForeColor = $white }
    $button.Tag = $Action
    $button.Add_Click({
        param($sender,$eventArgs)
        try { & $sender.Tag } catch { Show-Failure $_.Exception.Message }
    })
    $Parent.Controls.Add($button)
    return $button
}

function Add-Input($Parent, [int]$Width, [string]$Value='') {
    $box = [Windows.Forms.TextBox]::new()
    $box.Width = $Width
    $box.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
    $box.Text = $Value
    $Parent.Controls.Add($box)
    return $box
}

function Add-Log($Parent) {
    $box = [Windows.Forms.RichTextBox]::new()
    $box.Dock = 'Fill'
    $box.ReadOnly = $true
    $box.DetectUrls = $false
    $box.WordWrap = $false
    $box.BackColor = $white
    $box.Font = [Drawing.Font]::new('Microsoft YaHei UI',10)
    $Parent.Controls.Add($box)
    return $box
}

function Add-Line($Box,[string]$Value) {
    if ($Box.TextLength -gt 160000) {
        $Box.Select(0,$Box.TextLength-105000)
        $Box.SelectedText = ''
    }
    $Box.AppendText($Value + [Environment]::NewLine)
}

function Show-Failure([string]$Message) {
    Add-Line $taskOutput ("[错误] " + $Message)
    $statusText.Text = $Message
    if ($Smoke) { $script:fault = $Message; return }
    $null = [Windows.Forms.MessageBox]::Show($form, $Message, 'DoctorateNext', 'OK', 'Warning')
}

function Get-LocalPath([string]$Value) {
    if (-not [IO.Path]::IsPathFullyQualified($Value) -or $Value -notmatch '^[D-Zd-z]:[\\/]') {
        throw '请选择 D 盘或其他非 C 盘的本地绝对路径。'
    }
    [IO.Path]::GetFullPath($Value)
}

function Open-LocalFolder([string]$Path) {
    $path = Get-LocalPath $Path
    if (-not [IO.Directory]::Exists($path)) { throw "目录不存在：$path" }
    $info = [Diagnostics.ProcessStartInfo]::new((Join-Path $env:WINDIR 'explorer.exe'))
    $info.ArgumentList.Add($path)
    [Diagnostics.Process]::Start($info).Dispose()
}

function Select-Folder($Box) {
    $dialog = [Windows.Forms.FolderBrowserDialog]::new()
    $dialog.SelectedPath = if ([IO.Directory]::Exists($Box.Text)) { $Box.Text } else { $repo }
    try { if ($dialog.ShowDialog($form) -eq 'OK') { $Box.Text = Get-LocalPath $dialog.SelectedPath } }
    finally { $dialog.Dispose() }
}

function Select-File($Box, [string]$Filter) {
    $dialog = [Windows.Forms.OpenFileDialog]::new()
    $dialog.InitialDirectory = $repo
    $dialog.Filter = $Filter
    $dialog.RestoreDirectory = $true
    try { if ($dialog.ShowDialog($form) -eq 'OK') { $Box.Text = Get-LocalPath $dialog.FileName } }
    finally { $dialog.Dispose() }
}

function Selected-Release {
    $selected = $releases.SelectedItem
    if (-not $selected) { throw '请先选一个已发布的资源版本。' }
    return $selected
}

function Refresh-Releases {
    $root = Get-LocalPath $rootInput.Text.Trim()
    $old = $releases.SelectedItem
    $releases.Items.Clear()
    foreach ($item in @(Get-ReleaseChoices $root)) { $null = $releases.Items.Add($item) }
    if ($releases.Items.Count) {
        $selected = @($releases.Items | Where-Object { $old -and $_.Id -eq $old.Id } | Select-Object -First 1)
        if (-not $selected.Count) { $selected = @($releases.Items | Where-Object Current | Select-Object -First 1) }
        $releases.SelectedIndex = if ($selected.Count) { $releases.Items.IndexOf($selected[0]) } else { 0 }
    }
    if (-not $releases.Items.Count) { $resourceOutput.Text = '该目录未找到可用发布。请选择包含 releases 目录的资源根目录。' }
    $statusText.Text = "发现 $($releases.Items.Count) 个可选发布；启动时还会完整校验资源。"
}

function Start-Task([string]$Name,[string]$File,[string[]]$ArgsList,[string]$OutputPath) {
    if ($script:worker) { throw '有操作正在运行，请等它结束。' }
    if (-not [IO.File]::Exists($File)) { throw "未找到工具：$File。先在工具页构建。" }
    $taskOutput.Clear()
    Add-Line $taskOutput "执行：$Name"
    $script:worker = Start-DesktopChild $File $ArgsList $repo -OutputPath $OutputPath
    $statusText.Text = "执行：$Name"
}

function Start-ScriptTask([string]$Name,[string]$Relative,[string[]]$Arguments) {
    Start-Task $Name $pwsh (@('-NoProfile','-STA','-File',(Join-Path $repo $Relative)) + $Arguments)
}

function Start-Service {
    if ($script:service -or $script:worker) { throw '请等待当前服务或操作结束。' }
    if (-not [IO.File]::Exists($serverExe)) { throw '先在工具页构建 DoctorateNext。' }
    $ports = @([int]$gamePortInput.Value,[int]$managePortInput.Value)
    if (@([Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() |
        Where-Object { $_.Port -in $ports }).Count) { throw '目标端口已被占用，未启动或停止任何外部服务。' }
    $script:runtime = Write-DesktopProfile (Selected-Release) $desktopHome $ports[0] $ports[1] $maxedCheck.Checked
    $serviceOutput.Clear()
    Add-Line $serviceOutput "资源发布：$($script:runtime.Release.Id)"
    Add-Line $serviceOutput "存档目录：$($script:runtime.Work)"
    $script:service = Start-DesktopChild $serverExe @('--config',$script:runtime.Config,'--resource-release',
        $script:runtime.Release.Id,'--launcher-stdin') $script:runtime.Work -Service
    $script:probe = $null
    $script:nextProbe = [datetime]::UtcNow
    $script:startupLimit = [datetime]::UtcNow.AddSeconds(50)
    $script:ready = $false
    $statusText.Text = '服务正在启动，等待游戏与管理接口就绪。'
}

function Stop-Service {
    if (-not $script:service -or $script:service.StopRequested) { return }
    $script:service.StopRequested = $true
    $script:ready = $false
    $script:service.Process.StandardInput.Close()
    $statusText.Text = '正在停止服务并写入快照…'
}

function Get-GameDir {
    $install = Get-Content -LiteralPath $installPath -Raw | ConvertFrom-Json
    $dir = Get-LocalPath $install.gameDir
    if (-not [IO.File]::Exists((Join-Path $dir 'Arknights.exe'))) { throw '桥安装记录中的游戏目录无效。' }
    return $dir
}

function Open-PrivateClient {
    if (-not $script:ready -or -not $script:service -or
        -not (Test-DesktopListener $script:runtime.Game $script:service.Process.Id)) { throw '先启动本窗口的私服。' }
    $dir = Get-GameDir
    $expected = $script:runtime.Release.Client
    $actual = Get-DesktopClientVersion $dir
    if ($actual -cne $expected) { throw "所选资源要求客户端 $expected；本机游戏是 $actual。没有修改游戏。" }
    Start-ScriptTask '启动私服客户端' 'scripts/start-client.ps1' @('-Mode','Private','-UseRunningService',
        '-Port',[string]$script:runtime.Game,'-WorkDir',$script:runtime.Work,'-GameDir',$dir)
}

function Open-OfficialClient([bool]$ConfigureOnly) {
    $dir = Get-GameDir
    $work = Join-Path $desktopHome 'client-switch'
    $argsList = @('-Mode','Official','-WorkDir',$work,'-GameDir',$dir)
    if ($ConfigureOnly) { $argsList += '-ConfigureOnly' }
    Start-ScriptTask '切换官服客户端' 'scripts/start-client.ps1' $argsList
}

function Start-AdminQuery {
    if ($script:api) { return }
    if (-not $script:ready -or -not $script:service -or
        -not (Test-DesktopListener $script:runtime.Manage $script:service.Process.Id)) { throw '请先启动本窗口的私服。' }
    $route = $adminRoutes[$adminChoice.SelectedIndex]
    if ($route -eq 'players/UID') {
        if ($uidInput.Text.Trim() -cnotmatch '^[A-Za-z0-9_-]{1,64}$') { throw '请输入有效的 UID。' }
        $route = 'players/' + $uidInput.Text.Trim()
    }
    $tokenAt = Join-Path $script:runtime.Work 'state/admin-token'
    $token = [IO.File]::ReadAllText($tokenAt).Trim()
    $request = [Net.Http.HttpRequestMessage]::new('GET',"http://127.0.0.1:$($script:runtime.Manage)/admin/v1/$route")
    try {
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token)
        $script:api = [pscustomobject]@{ Job=$http.SendAsync($request); Request=$request }
        $adminOutput.Text = '正在读取…'
    } catch { $request.Dispose(); throw }
}

$launch = Add-Page '启动台'
$launchNotes = Add-Log $launch
$launchNotes.Text = @'
本地服务

1   在「资源」页选择发布，再返回这里启动服务。
2   等待游戏、管理接口都就绪，再点击「启动私服客户端」。
3   切换客户端模式前先正常退出游戏。切换版本前先停服。

满配测试账号首次启动按当前内容包建档，不会改常用存档或重填已有账号。
官服按钮仅复用现有客户端切换器；不会启动本地服务。
历史活动使用既有漫游窗口，仍有独立存档、原期次与资源检查。
服务与工具输出可在「日志」查看。
'@
$launchRow2 = Add-Bar $launch
$stopButton = Add-Button $launchRow2 '正常停服' { Stop-Service }
$privateButton = Add-Button $launchRow2 '启动私服客户端' { Open-PrivateClient }
$officialButton = Add-Button $launchRow2 '启动官服客户端' { Open-OfficialClient $false }
$restoreButton = Add-Button $launchRow2 '只切回官服' { Open-OfficialClient $true }
$historyButton = Add-Button $launchRow2 '历史活动…' {
    $r = Selected-Release
    Start-ScriptTask '历史活动' 'scripts/start-history.ps1' @('-GameDir',(Get-GameDir),'-Package',$r.Package,
        '-MainWorkDir',(Join-Path $repo 'run/client-service'),'-HistoryRoot',(Join-Path $desktopHome 'history'))
}
$launchRow1 = Add-Bar $launch
$startButton = Add-Button $launchRow1 '启动私服' { Start-Service } -Primary
$null = Add-Text $launchRow1 '游戏端口'
$gamePortInput = [Windows.Forms.NumericUpDown]::new()
$launchRow1.Controls.Add($gamePortInput)
$null = Add-Text $launchRow1 '管理端口'
$managePortInput = [Windows.Forms.NumericUpDown]::new()
$launchRow1.Controls.Add($managePortInput)
foreach ($pair in @(@($gamePortInput,$GamePort),@($managePortInput,$ManagePort))) {
    $pair[0].Minimum=1024; $pair[0].Maximum=65535; $pair[0].Value=$pair[1]
    $pair[0].Width=80; $pair[0].Margin=[Windows.Forms.Padding]::new(3,7,8,0)
}
$maxedCheck = [Windows.Forms.CheckBox]::new()
$maxedCheck.AutoSize = $true
$maxedCheck.Checked = [bool]$Maxed
$maxedCheck.Text = '使用满配测试账号'
$maxedCheck.Margin = [Windows.Forms.Padding]::new(10,10,0,0)
$launchRow1.Controls.Add($maxedCheck)

$resources = Add-Page '资源'
$resourceOutput = Add-Log $resources
$versionRow = Add-Bar $resources
$null = Add-Text $versionRow '本地发布'
$releases = [Windows.Forms.ComboBox]::new()
$releases.DropDownStyle = 'DropDownList'
$releases.Width = 510
$releases.DisplayMember = 'Label'
$releases.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$versionRow.Controls.Add($releases)
$resourceCheck = Add-Button $versionRow '校验分发' {
    $r = Selected-Release
    $conf = Write-DesktopProfile $r $desktopHome ([int]$gamePortInput.Value) ([int]$managePortInput.Value) $maxedCheck.Checked
    Start-Task '校验资源分发' $serverExe @('--config',$conf.Config,'--resource-release',$r.Id,'--check-asset-distribution','--asset-conflicts')
    $logTabs.SelectedTab = $taskLogPage
    $tabs.SelectedTab = $logPage
}
$rootRow = Add-Bar $resources
$null = Add-Text $rootRow '发布根目录'
$rootInput = Add-Input $rootRow 460 $(if ($ReleaseRoot) { Get-LocalPath $ReleaseRoot } else { Join-Path $repo 'data/resources' })
$browseRoot = Add-Button $rootRow '选择…' { Select-Folder $rootInput; Refresh-Releases }
$refreshRoot = Add-Button $rootRow '刷新' { Refresh-Releases }
$releases.Add_SelectedIndexChanged({
    $r = $releases.SelectedItem
    $resourceOutput.Text = if ($r) {
        "客户端版本   $($r.Client)" + [Environment]::NewLine +
        "资源版本     $($r.Assets)" + [Environment]::NewLine +
        "发布 ID      $($r.Id)" + [Environment]::NewLine +
        "内容包       $($r.Package)" + [Environment]::NewLine +
        '选择此发布不会改写 current.json。下次启动服务时才生效。'
    } else { '该目录未找到可用发布。请选择包含 releases 目录的资源根目录。' }
})

$admin = Add-Page '只读管理'
$adminOutput = Add-Log $admin
$adminRow = Add-Bar $admin
$adminChoice = [Windows.Forms.ComboBox]::new()
$adminChoice.DropDownStyle = 'DropDownList'
$adminChoice.Width = 180
$adminRoutes = @('overview','shards','players?limit=50','players/UID','catalog/activities?limit=40',
    'catalog/pools?limit=40','catalog/items?limit=40','config','capture?limit=30')
$adminChoice.Items.AddRange([object[]]@('服务概览','分片','玩家列表','按 UID 查玩家','活动','寻访','物品','脱敏配置','抓包摘要'))
$adminChoice.SelectedIndex = 0
$adminRow.Controls.Add($adminChoice)
$null = Add-Text $adminRow 'UID'
$uidInput = Add-Input $adminRow 105 '1'
$adminButton = Add-Button $adminRow '读取' { Start-AdminQuery } -Primary
$adminOutput.Text = '启动本窗口管理的服务后可查询。只读，不提供存档或管理写入。'

$toolsPage = Add-Page '工具'
$toolNotes = Add-Log $toolsPage
$toolNotes.Text = '基建规划只读指定存档副本，使用「资源」页所选发布的内容包。插件目录入口不会修改配置。'
$planAction = Add-Bar $toolsPage
$null = Add-Button $planAction '运行基建规划' {
    $save = Get-LocalPath $saveInput.Text.Trim()
    if (-not [IO.File]::Exists($save)) { throw '请选择存档 JSON。' }
    $r = Selected-Release
    $argsList = @('--save',$save,'--package',$r.Package)
    if ($planInput.Text.Trim()) {
        $config = Get-LocalPath $planInput.Text.Trim()
        if (-not [IO.File]::Exists($config)) { throw '找不到规划配置。' }
        $argsList += @('--config',$config)
    }
    $resultDir = Join-Path $desktopHome 'reports'
    $null = New-Item -ItemType Directory -Force -Path $resultDir
    $resultFile = Join-Path $resultDir ("base-plan-" + [guid]::NewGuid().ToString('N') + ".json")
    Start-Task '基建规划' (Join-Path $repo 'target/debug/dtnext-base-plan.exe') $argsList $resultFile
    Add-Line $taskOutput "完整输出（成功时为 JSON）：$resultFile"
    $logTabs.SelectedTab = $taskLogPage
    $tabs.SelectedTab = $logPage
}
$planRow = Add-Bar $toolsPage
$null = Add-Text $planRow '规划配置'
$planInput = Add-Input $planRow 450
$null = Add-Button $planRow '选择…' { Select-File $planInput 'JSON 配置 (*.json)|*.json' }
$saveRow = Add-Bar $toolsPage
$null = Add-Text $saveRow '快照 JSON'
$saveInput = Add-Input $saveRow 450
$null = Add-Button $saveRow '选择…' { Select-File $saveInput 'JSON 存档 (*.json)|*.json' }
$buildRow = Add-Bar $toolsPage
$buildButton = Add-Button $buildRow '构建桌面所需工具' {
    Start-Task '构建服务与基建规划器（离线）' (Get-Command cargo -ErrorAction Stop).Source @(
        'build','--offline','-p','dtnext-bin','--bin','dtnext','--bin','dtnext-base-plan')
    $logTabs.SelectedTab = $taskLogPage
    $tabs.SelectedTab = $logPage
}
$null = Add-Button $buildRow '插件源码' { Open-LocalFolder (Join-Path $repo 'tools/il2cpp-bridge/lua') }
$null = Add-Button $buildRow '游戏安装目录' { Open-LocalFolder (Get-GameDir) }

$logPage = Add-Page '日志'
$logTabs = [Windows.Forms.TabControl]::new()
$logTabs.Dock = 'Fill'
$logPage.Controls.Add($logTabs)
$serviceLogPage = [Windows.Forms.TabPage]::new('服务')
$taskLogPage = [Windows.Forms.TabPage]::new('工具')
$logTabs.TabPages.Add($serviceLogPage)
$logTabs.TabPages.Add($taskLogPage)
$serviceOutput = Add-Log $serviceLogPage
$taskOutput = Add-Log $taskLogPage
$logBar = Add-Bar $logPage
$null = Add-Button $logBar '打开本次存档目录' {
    if (-not $script:runtime) { throw '本窗口尚未启动过服务。' }
    Open-LocalFolder $script:runtime.Work
}

$null = Add-Button $logBar '打开规划报告目录' { Open-LocalFolder (Join-Path $desktopHome 'reports') }

$timer = [Windows.Forms.Timer]::new()
$timer.Interval = 180
$timer.Add_Tick({
    try {
        if ($script:service) {
            Read-DesktopChild $script:service | ForEach-Object { Add-Line $serviceOutput $_ }
            if ($null -ne $script:service.ExitCode) {
                $code = $script:service.ExitCode
                $stopped = $script:service.StopRequested -and $code -eq 0
                $script:service.Process.Dispose()
                $script:service = $null
                $script:ready = $false
                $statusText.Text = if ($stopped) { '服务已正常停止。' } else { "服务已退出（$code）。请检查服务日志。" }
                if ($Smoke) {
                    if ($stopped -and $script:smokePhase -eq 2) { $script:smokeDone = $true }
                    else { $script:fault = "服务提前退出：$code。$($serviceOutput.Text)" }
                }
            } elseif (-not $script:service.StopRequested -and -not $script:ready) {
                if ([datetime]::UtcNow -gt $script:startupLimit) {
                    $statusText.Text = '服务还未就绪，请查看日志；可点击「正常停服」。'
                }
                if ($script:probe -and $script:probe[0].IsCompleted -and $script:probe[1].IsCompleted -and $script:probe[2].IsCompleted) {
                    try {
                        $gameTime = $script:probe[0].GetAwaiter().GetResult() | ConvertFrom-Json
                        $health = $script:probe[1].GetAwaiter().GetResult() | ConvertFrom-Json
                        $version = $script:probe[2].GetAwaiter().GetResult() | ConvertFrom-Json
                        if ($version.clientVersion -ceq $script:runtime.Release.Client -and
                            $version.resVersion -ceq $script:runtime.Release.Assets -and $gameTime.status -eq 0 -and $gameTime.data.serverTime -gt 0 -and
                            $health.ok -eq $true -and $health.data.status -eq 'ok' -and
                            (Test-DesktopListener $script:runtime.Game $script:service.Process.Id) -and
                            (Test-DesktopListener $script:runtime.Manage $script:service.Process.Id)) {
                            $script:ready = $true
                            $statusText.Text = "服务就绪 · 游戏 $($script:runtime.Game) · 管理 $($script:runtime.Manage)"
                        }
                    } catch {} finally { $script:probe = $null }
                }
                if (-not $script:ready -and -not $script:probe -and [datetime]::UtcNow -ge $script:nextProbe) {
                    $p = $script:runtime
                    $script:probe = @($http.GetStringAsync("http://127.0.0.1:$($p.Game)/general/v1/server_time"),
                        $http.GetStringAsync("http://127.0.0.1:$($p.Manage)/admin/v1/health"),
                        $http.GetStringAsync("http://127.0.0.1:$($p.Game)/config/prod/official/Windows/version"))
                    $script:nextProbe = [datetime]::UtcNow.AddSeconds(2)
                }
            }
        }
        if ($script:worker) {
            Read-DesktopChild $script:worker | ForEach-Object { Add-Line $taskOutput $_ }
            if ($null -ne $script:worker.ExitCode) {
                $code = $script:worker.ExitCode
                $statusText.Text = if ($code -eq 0) { '工具执行成功。' } else { "工具退出（$code）。请查看工具日志。" }
                $script:worker.Process.Dispose()
                $script:worker = $null
            }
        }
        if ($script:api -and $script:api.Job.IsCompleted) {
            $requestState = $script:api
            $script:api = $null
            try {
                $response = $requestState.Job.GetAwaiter().GetResult()
                try {
                    if (-not $response.IsSuccessStatusCode) { throw ('管理请求失败：HTTP ' + [int]$response.StatusCode) }
                    $parsed = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
                    if ($parsed.ok -ne $true) { throw '管理服务拒绝了查询。' }
                    $adminOutput.Text = ConvertTo-Json -InputObject $parsed.data -Depth 40
                } finally { $response.Dispose() }
            } catch { $adminOutput.Text = $_.Exception.Message }
            finally { $requestState.Request.Dispose() }
        }
        $busy = [bool]$script:service
        $op = [bool]$script:worker
        foreach ($control in @($rootInput,$browseRoot,$refreshRoot,$releases,$maxedCheck,$gamePortInput,$managePortInput)) {
            $control.Enabled = -not $busy
        }
        $startButton.Enabled = -not $busy -and -not $op -and $releases.SelectedIndex -ge 0
        $stopButton.Enabled = $busy -and -not $script:service.StopRequested -and -not $op
        $privateButton.Enabled = $script:ready -and -not $op
        $adminButton.Enabled = $script:ready -and -not $script:api
        $officialButton.Enabled = $restoreButton.Enabled = $historyButton.Enabled = $buildButton.Enabled = -not $op
        $resourceCheck.Enabled = -not $op -and -not $busy -and $releases.SelectedIndex -ge 0
        if ($script:closeAfterStop -and -not $script:service -and -not $script:worker) { $form.Close(); return }
        if ($Smoke) {
            if ($script:fault) {
                if ($script:service) { Stop-Service } else { $form.Close() }
                return
            }
            if ($script:ready -and $script:smokePhase -eq 0) {
                $script:smokePhase = 1
                $tabs.SelectedTab = $admin
                $adminButton.PerformClick()
            } elseif ($script:smokePhase -eq 1 -and -not $script:api) {
                if ($adminOutput.Text -notmatch '"players"') { throw ('管理查询没有得到预期字段：' + $adminOutput.Text) }
                $script:smokePhase = 2
                Stop-Service
            }
            if ($script:smokeDone -or $script:fault -or [datetime]::UtcNow -gt $smokeUntil) {
                if (-not $script:smokeDone -and -not $script:fault) { $script:fault = '启动/只读管理/正常停服冒烟验证超时。' }
                if ($script:service) { Stop-Service } else { $form.Close() }
            }
        }
    } catch {
        if ($Smoke) { $script:fault = $_.Exception.Message; Stop-Service }
        else { Add-Line $taskOutput ('[界面] ' + $_.Exception.Message); $statusText.Text = $_.Exception.Message }
    }
})
$form.Add_FormClosing({
    param($sender,$eventArgs)
    if ($script:worker) { $eventArgs.Cancel = $true; $statusText.Text = '请先等待工具或漫游窗口结束。'; return }
    if ($script:service) {
        $eventArgs.Cancel = $true
        if (-not $script:service.StopRequested -and [Windows.Forms.MessageBox]::Show($form,
            '关闭前需要写入快照。现在停止本窗口启动的服务？','DoctorateNext','YesNo','Question') -eq 'Yes') {
            $script:closeAfterStop = $true
            Stop-Service
        }
    }
})
try {
    Refresh-Releases
    $timer.Start()
    if ($Smoke) {
        $smokeUntil = [datetime]::UtcNow.AddSeconds(65)
        $form.ShowInTaskbar = $false
        $form.Opacity = 0
        $form.Add_Shown({
            try { Start-Service } catch { $script:fault = $_.Exception.Message }
        })
    }
    $null = $form.ShowDialog()
    if ($Smoke) {
        if (-not $script:smokeDone) { throw $script:fault }
        Write-Output "PASS: native form / release / loopback readiness / read-only management / graceful stop; $desktopHome"
    }
} finally {
    $timer.Dispose()
    $http.Dispose()
    if ($script:service -and -not $script:service.StopRequested) { $script:service.Process.StandardInput.Close() }
    $form.Dispose()
    $lease.ReleaseMutex()
    $lease.Dispose()
}
