#requires -Version 7.0
[CmdletBinding()]
param([string]$ReleaseRoot, [switch]$Smoke, [switch]$Maxed, [string]$RegulationPath, [ValidateRange(1024,65535)][int]$GamePort=18443,
    [ValidateRange(1024,65535)][int]$ManagePort=18444, [hashtable]$SolverSmoke)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA') {
    throw '请在 Windows 运行 pwsh -NoProfile -STA -File scripts/start-gui.ps1'
}
if ($Smoke -and $SolverSmoke) { throw '两种冒烟测试不能同时执行。' }
$repo = Split-Path -Parent $PSScriptRoot
if ([IO.Path]::GetPathRoot($repo) -ieq 'C:\') { throw '请将仓库放到非 C 盘。' }
. (Join-Path $PSScriptRoot 'env.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopGui.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopFeatures.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopBattleSolver.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopClient.ps1')
. (Join-Path $PSScriptRoot 'lib/DesktopPlayer.ps1')
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[Windows.Forms.Application]::SetHighDpiMode('PerMonitorV2') | Out-Null
[Windows.Forms.Application]::EnableVisualStyles()
$desktopHome = Join-Path $repo 'run/native-gui'
if ($Smoke -or $SolverSmoke) { $desktopHome = Join-Path $repo ('tmp/native-gui-smoke-' + $PID) }
$lease = [Threading.Mutex]::new($false, 'Local\DoctorateNext.Desktop.' +
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($desktopHome.ToUpperInvariant()))))
try { $acquired = $lease.WaitOne(0) } catch [Threading.AbandonedMutexException] { $acquired = $true }
if (-not $acquired) { $lease.Dispose(); throw '此仓库的桌面控制台已打开。' }

$pwsh = (Get-Process -Id $PID).Path
$serverExe = Join-Path $repo 'target/debug/dtnext.exe'
$installPath = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
$script:worker = $null
$script:solverReportDir = $null
$script:solverResult = $null
$script:service = $null
$script:probe = $null
$script:api = $null
$script:runtime = $null
$script:playerFormRevision = 0
$script:playerPlan = $null
$script:pendingLaunch = $null
$script:roomCursor = $null
$script:ready = $false
$script:serviceFailed = $false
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

function New-Color([string]$Hex) { [Drawing.ColorTranslator]::FromHtml($Hex) }

$ink = New-Color '#122238'
$muted = New-Color '#506178'
$blue = New-Color '#125BC4'
$paper = New-Color '#F1F5FA'
$white = [Drawing.Color]::White
$railColor = New-Color '#101D2E'
$railText = New-Color '#BCD0E4'
$railSelected = New-Color '#24405F'
$edge = New-Color '#D3DFEB'
$softBlue = New-Color '#EAF2FF'
$green = New-Color '#086B4D'
$amber = New-Color '#854508'
$consoleBg = New-Color '#122033'
$consoleFg = New-Color '#E1EDFA'

$form = [Windows.Forms.Form]::new()
$form.Text = 'DoctorateNext · 控制中心'
$form.Size = [Drawing.Size]::new(1040,650)
$form.MinimumSize = [Drawing.Size]::new(880,595)
$form.StartPosition = 'CenterScreen'
$form.BackColor = $paper
$form.ForeColor = $ink
$form.Font = [Drawing.Font]::new('Microsoft YaHei UI',10)
$form.SuspendLayout()
$body = [Windows.Forms.Panel]::new()
$body.Dock = 'Fill'
$body.BackColor = $paper
$rail = [Windows.Forms.Panel]::new()
$rail.Dock = 'Left'
$rail.Width = 174
$rail.BackColor = $railColor
$rail.ForeColor = $railText
$rail.Padding = [Windows.Forms.Padding]::new(12,16,12,12)
$footer = [Windows.Forms.StatusStrip]::new()
$footer.SizingGrip = $false
$footer.BackColor = $white
$footer.Padding = [Windows.Forms.Padding]::new(12,0,12,0)
$statusText = [Windows.Forms.ToolStripStatusLabel]::new()
$statusText.ForeColor = $muted
$statusText.Spring = $true
$statusText.TextAlign = 'MiddleLeft'
$null = $footer.Items.Add($statusText)
$footerFlag = [Windows.Forms.ToolStripStatusLabel]::new('仅本机访问')
$footerFlag.ForeColor = $blue
$null = $footer.Items.Add($footerFlag)
$form.Controls.Add($body)
$form.Controls.Add($rail)
$form.Controls.Add($footer)

function Add-BandLabel($Parent,[string]$Caption,[int]$Height,[float]$Size,$Color,[switch]$Bold) {
    $label = [Windows.Forms.Label]::new()
    $label.Dock = 'Top'
    $label.Height = $Height
    $label.Text = $Caption
    $label.AutoEllipsis = $true
    $label.TextAlign = 'MiddleLeft'
    $style = if ($Bold) { [Drawing.FontStyle]::Bold } else { [Drawing.FontStyle]::Regular }
    $label.Font = [Drawing.Font]::new('Microsoft YaHei UI',$Size,$style)
    $label.ForeColor = $Color
    $Parent.Controls.Add($label)
    return $label
}

$railFoot = [Windows.Forms.Label]::new()
$railFoot.Dock = 'Bottom'
$railFoot.Height = 43
$railFoot.Text = "DESKTOP EDITION" + [Environment]::NewLine + '存档按发布隔离'
$railFoot.Padding = [Windows.Forms.Padding]::new(10,0,0,0)
$railFoot.ForeColor = $railText
$railFoot.Font = [Drawing.Font]::new('Microsoft YaHei UI',9)
$rail.Controls.Add($railFoot)
$nav = [Windows.Forms.FlowLayoutPanel]::new()
$nav.Dock = 'Fill'
$nav.FlowDirection = 'TopDown'
$nav.WrapContents = $false
$rail.Controls.Add($nav)
$brandBox = [Windows.Forms.Panel]::new()
$brandBox.Dock = 'Top'
$brandBox.Height = 90
$brandBox.Padding = [Windows.Forms.Padding]::new(9,0,0,0)
$rail.Controls.Add($brandBox)
$null = Add-BandLabel $brandBox '本地控制中心' 23 10 $railText
$null = Add-BandLabel $brandBox 'DoctorateNext' 31 13 $white -Bold
$null = Add-BandLabel $brandBox 'D T N E X T    /    O P S' 21 8.5 (New-Color '#7FB7FA') -Bold

$pageHost = [Windows.Forms.Panel]::new()
$pageHost.Dock = 'Fill'
$body.Controls.Add($pageHost)
$subnav = [Windows.Forms.FlowLayoutPanel]::new()
$subnav.Dock = 'Top'
$subnav.Height = 42
$subnav.BackColor = $white
$subnav.Padding = [Windows.Forms.Padding]::new(24,5,12,0)
$subnav.WrapContents = $false
$body.Controls.Add($subnav)

$navEntries = [ordered]@{}
$navGroups = [ordered]@{}
$script:selectedPage = $null
$script:selectedGroup = $null
function Select-DesktopPage($Page) {
    if (-not $Page -or $script:selectedPage -eq $Page) { return }
    $group = $Page.Tag.Group
    $script:selectedPage = $Page
    $script:selectedGroup = $group
    $navGroups[$group].Tag.LastPage = $Page
    $subnav.SuspendLayout()
    $pageHost.SuspendLayout()
    try {
        foreach ($entry in $navEntries.Values) {
            $active = $entry.Tag.Page -eq $Page
            $entry.Tag.Page.Parent.Visible = $active
            $entry.Visible = $entry.Tag.Group -eq $group
            $entry.BackColor = if ($active) { $softBlue } else { $white }
            $entry.ForeColor = if ($active) { $blue } else { $muted }
        }
        foreach ($entry in $navGroups.Values) {
            $active = $entry.Tag.Group -eq $group
            $entry.BackColor = if ($active) { $railSelected } else { $railColor }
            $entry.ForeColor = if ($active) { $white } else { $railText }
        }
    } finally {
        $pageHost.ResumeLayout($true)
        $subnav.ResumeLayout($true)
    }
}

function Add-DesktopGroup([string]$Group) {
    $button = [Windows.Forms.Button]::new()
    $button.Size = [Drawing.Size]::new(150,39)
    $button.Margin = [Windows.Forms.Padding]::new(0,0,0,5)
    $button.FlatStyle = 'Flat'
    $button.FlatAppearance.BorderSize = 0
    $button.FlatAppearance.MouseOverBackColor = $railSelected
    $button.BackColor = $railColor
    $button.ForeColor = $railText
    $button.TextAlign = 'MiddleLeft'
    $button.Padding = [Windows.Forms.Padding]::new(13,0,0,0)
    $button.Text = ('{0:00}    {1}' -f ($navGroups.Count + 1), $Group)
    $button.AccessibleName = $Group
    $button.Tag = @{ Group = $Group; LastPage = $null }
    $button.Add_Click({ param($sender,$eventArgs) Select-DesktopPage $sender.Tag.LastPage })
    $nav.Controls.Add($button)
    $navGroups[$Group] = $button
}

foreach ($group in @('运行','资源','管理','工具','日志')) { Add-DesktopGroup $group }

function Add-Page([string]$Name,[string]$Group,[string]$Title,[string]$Description) {
    if (-not $navGroups.Contains($Group) -or $navEntries.Contains($Name)) { throw "无效的页面分类：$Group / $Name" }
    $frame = [Windows.Forms.Panel]::new()
    $frame.Dock = 'Fill'
    $frame.Padding = [Windows.Forms.Padding]::new(26,14,26,17)
    $frame.BackColor = $paper
    $frame.Visible = $false
    $pageHost.Controls.Add($frame)
    $page = [Windows.Forms.Panel]::new()
    $page.Dock = 'Fill'
    $page.Tag = @{ Group = $Group }
    $frame.Controls.Add($page)
    $head = [Windows.Forms.Panel]::new()
    $head.Dock = 'Top'
    $head.Height = 86
    $frame.Controls.Add($head)
    $null = Add-BandLabel $head $Description 24 10 $muted
    $null = Add-BandLabel $head $Title 42 23 $ink -Bold
    $null = Add-BandLabel $head "$Group  /  $Name" 20 9 $blue -Bold

    $button = [Windows.Forms.Button]::new()
    $button.AutoSize = $true
    $button.AutoSizeMode = 'GrowAndShrink'
    $button.MinimumSize = [Drawing.Size]::new(68,29)
    $button.Margin = [Windows.Forms.Padding]::new(0,0,6,0)
    $button.Padding = [Windows.Forms.Padding]::new(8,0,8,0)
    $button.FlatStyle = 'Flat'
    $button.FlatAppearance.BorderSize = 0
    $button.FlatAppearance.MouseOverBackColor = $softBlue
    $button.Text = $Name
    $button.AccessibleName = "$Group / $Name"
    $button.Tag = @{ Page = $page; Group = $Group }
    $button.Visible = $false
    $button.Add_Click({ param($sender,$eventArgs) Select-DesktopPage $sender.Tag.Page })
    $subnav.Controls.Add($button)
    $navEntries[$Name] = $button
    if (-not $navGroups[$Group].Tag.LastPage) { $navGroups[$Group].Tag.LastPage = $page }
    return $page
}

function Add-Card($Parent,[string]$Name,[string]$Description,[int]$Height) {
    $gap = [Windows.Forms.Panel]::new()
    $gap.Height = 12
    $gap.Dock = 'Top'
    $Parent.Controls.Add($gap)
    $card = [Windows.Forms.Panel]::new()
    $card.Height = $Height
    $card.Dock = 'Top'
    $card.BackColor = $white
    $card.Padding = [Windows.Forms.Padding]::new(14,10,14,7)
    $Parent.Controls.Add($card)
    $layout = [Windows.Forms.Panel]::new()
    $layout.Dock = 'Fill'
    $card.Controls.Add($layout)
    if ($Description) { $null = Add-BandLabel $card $Description 27 9.5 $muted }
    $null = Add-BandLabel $card $Name 30 12 $ink -Bold
    return $layout
}

function Add-DashboardMetric($Grid,[string]$Name,[int]$Column) {
    $cell = [Windows.Forms.Panel]::new()
    $cell.Dock = 'Fill'
    $cell.BackColor = $softBlue
    $cell.Padding = [Windows.Forms.Padding]::new(12,7,8,3)
    $cell.Margin = [Windows.Forms.Padding]::new(0,0,8,0)
    $Grid.Controls.Add($cell,$Column,0)
    $value = Add-BandLabel $cell '—' 29 11 $ink -Bold
    $null = Add-BandLabel $cell $Name 21 9 $muted
    return $value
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
    $label.ForeColor = $muted
    $label.Text = $Caption
    $Parent.Controls.Add($label)
    return $label
}

function Add-Button($Parent, [string]$Caption, [scriptblock]$Action, [switch]$Primary) {
    $button = [Windows.Forms.Button]::new()
    $button.Text = $Caption
    $button.AutoSize = $true
    $button.AutoSizeMode = 'GrowAndShrink'
    $button.Height = 34
    $button.Padding = [Windows.Forms.Padding]::new(9,0,9,0)
    $button.FlatStyle = 'Flat'
    $button.UseVisualStyleBackColor = $false
    $button.Margin = [Windows.Forms.Padding]::new(3,3,6,3)
    $button.MinimumSize = [Drawing.Size]::new(68,33)
    $button.FlatAppearance.BorderColor = $edge
    $button.FlatAppearance.MouseOverBackColor = $softBlue
    $button.BackColor = $white
    $button.ForeColor = $ink
    if ($Primary) {
        $button.FlatAppearance.BorderColor = $blue
        $button.FlatAppearance.MouseOverBackColor = New-Color '#0D4C9E'
        $button.BackColor = $blue
        $button.ForeColor = $white
    }
    $button.Tag = $Action
    $button.Add_Click({
        param($sender,$eventArgs)
        try { & $sender.Tag $sender } catch { Show-Failure $_.Exception.Message }
    })
    $Parent.Controls.Add($button)
    return $button
}

function Add-Input($Parent, [int]$Width, [string]$Value='') {
    $box = [Windows.Forms.TextBox]::new()
    $box.Width = $Width
    $box.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
    $box.BorderStyle = 'FixedSingle'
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
    $box.BorderStyle = 'None'
    $box.BackColor = $white
    $box.ForeColor = $ink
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
    # Report validation failures without entering a nested modal message loop.
    if ($Smoke -or $SolverSmoke) { $script:fault = $Message }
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

function Start-Task([string]$Name,[string]$File,[string[]]$ArgsList,[string]$OutputPath,[hashtable]$Environment) {
    if ($script:worker) { throw '有操作正在运行，请等它结束。' }
    if (-not [IO.File]::Exists($File)) { throw "未找到工具：$File。先在工具页构建。" }
    $taskOutput.Clear()
    Add-Line $taskOutput "执行：$Name"
    $script:worker = Start-DesktopChild $File $ArgsList $repo -OutputPath $OutputPath -Environment $Environment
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
    $regulation = $null
    if ($strongholdConfig.Text.Trim()) {
        $regulation = Get-LocalPath $strongholdConfig.Text.Trim()
        if (-not [IO.File]::Exists($regulation)) { throw '卫戍规程配置不存在。' }
    }
    $script:runtime = Write-DesktopProfile (Selected-Release) $desktopHome $ports[0] $ports[1] $maxedCheck.Checked $regulation $adminWrite.Checked
    $script:serviceFailed = $false
    $script:roomCursor = $null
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
    $script:pendingLaunch = $null
    Reset-DeskPlayerPlan
    $script:service.StopRequested = $true
    $script:ready = $false
    $script:service.Process.StandardInput.Close()
    $statusText.Text = '正在停止服务并写入快照…'
}

function Set-DesktopClientLocation([string]$Location,[string]$Source) {
    $clientPathInput.Text = $Location
    $version = if ($Location) { try { Get-DesktopClientVersion $Location } catch { '未识别' } }
    $clientStatus.Text = if ($Location) { "已检测：$Source  ·  客户端 $version" } else { $Source }
}

function Refresh-DesktopClientLocation {
    $found = Find-DesktopArknights $installPath
    if ($found.Path) { Set-DesktopClientLocation $found.Path $found.Source }
    elseif ($found.Candidates.Count -gt 1) {
        Set-DesktopClientLocation '' '找到多个安装，请手动选择；不会自动修改任何目录。'
        foreach ($dir in $found.Candidates) { Add-Line $taskOutput "候选：$dir" }
    } else { Set-DesktopClientLocation '' '未在非 C 盘找到已签名的客户端。可手动选择。' }
}

function Get-GameDir {
    $dir = Get-DesktopArknightsDirectory $clientPathInput.Text
    if (-not $dir) { throw '请选择非 C 盘上完整的国服 PC 游戏目录，需通过官方签名检查。' }
    return $dir
}

function Get-DesktopClientReady([string]$Dir,[switch]$Private) {
    if (Get-Process Arknights -ErrorAction SilentlyContinue) { throw '游戏正在运行，请先正常退出；未结束任何进程。' }
    $bridge = Get-DesktopBridgeStatus $Dir $installPath
    if ($Private -and $bridge -ne 'registered') {
        throw '私服需要已安装且通过校验的客户端桥；不会自动替换 DLL。'
    }
    if ($bridge -eq 'unverified') { throw '客户端桥文件与记录不一致，未改文件或启动游戏。' }
    return $bridge
}

function Submit-DesktopPrivateClient($Request) {
    if (-not $script:ready -or -not $script:service -or
        -not (Test-DesktopListener $script:runtime.Game $script:service.Process.Id)) { throw '本窗口的私服尚未就绪。' }
    if ($script:runtime.Release.Id -cne $Request.ReleaseId) { throw '所选资源发布已切换，取消启动。' }
    $dir = Get-GameDir
    if ($dir -ine $Request.Dir) { throw '游戏目录已变化，取消启动。' }
    $null = Get-DesktopClientReady $dir -Private
    $configStatus = if ($Request.ConfigureOnly) { '准备私服连接配置' } else { '校验配置并启动私服客户端' }
    $clientArgs = @('-Mode','Private','-Port',[string]$script:runtime.Game,'-WorkDir',$script:runtime.Work,
        '-GameDir',$dir,'-InstallStatePath',$installPath)
    if ($Request.ConfigureOnly) { $clientArgs += '-ConfigureOnly' }
    else { $clientArgs += '-UseRunningService' }
    Start-ScriptTask $configStatus 'scripts/start-client.ps1' $clientArgs
    Show-DeskTask
}

function Open-PrivateClient([bool]$ConfigureOnly) {
    if ($script:pendingLaunch -or $script:worker) { throw '已有启动或工具任务在进行中。' }
    $dir = Get-GameDir
    $null = Get-DesktopClientReady $dir -Private
    $release = Selected-Release
    $actual = Get-DesktopClientVersion $dir
    if ($actual -cne $release.Client) { throw "本机游戏是 $actual，所选发布要求 $($release.Client)。没有修改游戏文件。" }
    $request = @{ Dir=$dir; ReleaseId=$release.Id; ConfigureOnly=$ConfigureOnly }
    if ($script:ready) { Submit-DesktopPrivateClient $request; return }
    if (-not $script:service) { Start-Service }
    if ($script:service.StopRequested) { throw '服务正在停服，请稍后重试。' }
    $script:pendingLaunch = $request
    $statusText.Text = '服务就绪后自动配置私服连接。可在启动台停服取消。'
}

function Open-OfficialClient([bool]$ConfigureOnly) {
    if ($script:pendingLaunch -or $script:worker) { throw '已有客户端操作在进行中。' }
    $dir = Get-GameDir
    $bridge = Get-DesktopClientReady $dir
    if ($bridge -eq 'clean') {
        if ($ConfigureOnly) { $statusText.Text = '这是未改装的官服客户端，无需切换。'; return }
        $game = Start-Process -FilePath (Join-Path $dir 'Arknights.exe') -WorkingDirectory $dir -PassThru
        try { $statusText.Text = "已请求启动官服客户端（PID $($game.Id)）。" } finally { $game.Dispose() }
        return
    }
    $work = Join-Path $desktopHome 'client-switch'
    $argsList = @('-Mode','Official','-WorkDir',$work,'-GameDir',$dir,'-InstallStatePath',$installPath)
    if ($ConfigureOnly) { $argsList += '-ConfigureOnly' }
    Start-ScriptTask '切换官服客户端' 'scripts/start-client.ps1' $argsList
    Show-DeskTask
}

function Refresh-DesktopBridgeInventory {
    $dir = Get-GameDir
    $items = @(Get-DesktopBridgeInventory $dir $installPath $repo)
    $bridgeOutput.Text = if ($items.Count) { ConvertTo-Json -InputObject $items -Depth 4 }
        else { '这台电脑没有已安装桥或本地构建。' }
}

$editablePluginIds = @('frame-rate','postprocess','unity-log','battle','maa','stronghold-helper','friend-login-time')
function Refresh-DesktopPlugins {
    $dir = Get-GameDir
    $cfg = Get-DesktopPluginConfig $dir
    $ids = @(($editablePluginIds + @($cfg.Doc.plugins.Keys)) | Where-Object { $_ -cmatch '^[a-z][a-z0-9-]{0,63}$' } | Sort-Object -Unique)
    $rows = foreach ($id in $ids) {
        $enabled = $cfg.Doc.plugins[$id].enabled
        [pscustomobject]@{
            插件=$id
            启用=if ($enabled -is [bool]) { $enabled } else { '未显式设置' }
            管理=if ($id -cin $editablePluginIds) { '可切换' } elseif ($id -ceq 'local-service') { '由客户端启动页管理' } else { '仅查看' }
        }
    }
    $pluginOutput.Text = ConvertTo-Json -InputObject @($rows) -Depth 4
}

function Set-DesktopBuiltinPlugin([bool]$Enabled) {
    if ($script:worker -or $script:pendingLaunch) { throw '请先等待客户端任务结束。' }
    $dir = Get-GameDir
    $null = Get-DesktopClientReady $dir -Private
    $id = [string]$pluginSelection.SelectedItem
    $changed = Save-DesktopPlugin $dir $id $Enabled (Join-Path $desktopHome 'plugin-backups')
    Refresh-DesktopPlugins
    $statusText.Text = if ($changed) { "$id 已保存，下次游戏启动时生效。" } else { "$id 已处于所选状态。" }
}

function Start-AdminQuery($Panel) {
    $route = $Panel.Routes[$Panel.Choice.SelectedIndex]
    if ($route -eq 'players/UID') {
        $key = $Panel.Uid.Text.Trim()
        if ($key -cnotmatch '^[A-Za-z0-9_-]{1,64}$') { throw '请输入有效的 UID。' }
        $route = 'players/' + $key
    }
    Start-DeskRead $route $Panel.Output
}

function Start-DeskRead([string]$Route,$Output,[switch]$RoomList,[byte[]]$Body,$Context,[scriptblock]$Complete) {
    if ($script:api) { return }
    if (-not $script:ready -or -not $script:service -or
        -not (Test-DesktopListener $script:runtime.Manage $script:service.Process.Id)) { throw '请先启动本窗口的私服。' }
    $tokenAt = Join-Path $script:runtime.Work 'state/admin-token'
    $token = [IO.File]::ReadAllText($tokenAt).Trim()
    $verb = if ($null -eq $Body) { 'GET' } else { 'POST' }
    if ($verb -eq 'POST' -and -not $script:runtime.AdminWrite) { throw '此实例为只读模式。' }
    $request = [Net.Http.HttpRequestMessage]::new($verb,"http://127.0.0.1:$($script:runtime.Manage)/admin/v1/$route")
    try {
        $request.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer',$token)
        if ($verb -eq 'POST') {
            $request.Content = [Net.Http.ByteArrayContent]::new($Body)
            $request.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new('application/json')
        }
        $script:api = [pscustomobject]@{ Job=$http.SendAsync($request); Request=$request; Output=$Output; RoomList=[bool]$RoomList; Context=$Context; Complete=$Complete }
        $Output.Text = '正在读取…'
    } catch { $request.Dispose(); throw }
}

$launch = Add-Page '启动台' '运行' '启动台' '查看资源与存档状态，启停本地私服。'
$clientPage = Add-Page '客户端' '运行' '客户端启动' '自动检测国服 PC 安装。仅切换本地连接配置，不改游戏程序或 DLL。'
$clientCard = Add-Card $clientPage '配置与启动' '私服按钮会先启动本地服务，待版本和监听检查通过后再启动游戏。' 169
$launchRow2 = Add-Bar $clientCard 43
$privateButton = Add-Button $launchRow2 '启动私服客户端' { Open-PrivateClient $false } -Primary
$officialButton = Add-Button $launchRow2 '启动官服客户端' { Open-OfficialClient $false }
$clientConfigRow = Add-Bar $clientCard 43
$configurePrivateButton = Add-Button $clientConfigRow '只配置私服连接' { Open-PrivateClient $true }
$restoreButton = Add-Button $clientConfigRow '只切回官服' { Open-OfficialClient $true }

$clientLocationCard = Add-Card $clientPage '游戏安装位置' '' 132
$clientStatus = Add-BandLabel $clientLocationCard '正在检查本机安装…' 30 9.5 $muted
$clientLocationRow = Add-Bar $clientLocationCard 43
$clientPathInput = Add-Input $clientLocationRow 345
$clientPathInput.ReadOnly = $true
$clientDetectButton = Add-Button $clientLocationRow '自动检测' { Refresh-DesktopClientLocation }
$clientBrowseButton = Add-Button $clientLocationRow '手动选择…' {
    $picker = [Windows.Forms.FolderBrowserDialog]::new()
    $picker.Description = '选择包含 Arknights.exe 的游戏目录'
    $picker.SelectedPath = if ($clientPathInput.Text) { $clientPathInput.Text } else { $repo }
    try {
        if ($picker.ShowDialog($form) -ne 'OK') { return }
        $dir = Get-DesktopArknightsDirectory $picker.SelectedPath
        if (-not $dir) { throw '目录不完整、位于 C 盘或未通过官方签名检查。' }
        Set-DesktopClientLocation $dir '手动选择'
    } finally { $picker.Dispose() }
}

$bridgePage = Add-Page '客户端桥' '运行' '客户端桥版本' '查看已安装与本地构建的桥、校验状态和 SHA-256；不会替换 DLL。'
$bridgeOutput = Add-Log $bridgePage
$bridgeOutput.Text = '点击刷新读取已安装版本和本地候选。'
$bridgeBar = Add-Bar $bridgePage
$bridgeRefresh = Add-Button $bridgeBar '刷新桥版本' { Refresh-DesktopBridgeInventory } -Primary

$pluginsPage = Add-Page '客户端插件' '运行' '客户端插件' '读取本地配置。切换内置插件前请退出游戏，下次启动生效。'
$pluginOutput = Add-Log $pluginsPage
$pluginOutput.Text = '点击刷新读取当前设置；未显式设置的插件继续使用桥的默认值。'
$pluginsBar = Add-Bar $pluginsPage
$pluginSelection = [Windows.Forms.ComboBox]::new()
$pluginSelection.DropDownStyle = 'DropDownList'
$pluginSelection.Width = 170
$pluginSelection.Margin = [Windows.Forms.Padding]::new(3,7,6,0)
$pluginSelection.Items.AddRange([object[]]$editablePluginIds)
$pluginSelection.SelectedIndex = 0
$pluginsBar.Controls.Add($pluginSelection)
$pluginEnable = Add-Button $pluginsBar '启用' { Set-DesktopBuiltinPlugin $true } -Primary
$pluginDisable = Add-Button $pluginsBar '停用' { Set-DesktopBuiltinPlugin $false }
$pluginRefresh = Add-Button $pluginsBar '刷新' { Refresh-DesktopPlugins }

$localCard = Add-Card $launch '本地服务' '满配档只在该发布的独立目录首次建档，不影响常用存档。' 161
$serviceActions = Add-Bar $localCard 43
$startButton = Add-Button $serviceActions '启动本地服务' { Start-Service } -Primary
$stopButton = Add-Button $serviceActions '正常停服' { Stop-Service }
$null = Add-Button $serviceActions '选择资源…' { Select-DesktopPage $resources }
$launchRow1 = Add-Bar $localCard 42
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
$adminWrite = [Windows.Forms.CheckBox]::new()
$adminWrite.AutoSize = $true
$adminWrite.Text = '允许存档写入'
$adminWrite.Margin = [Windows.Forms.Padding]::new(8,10,0,0)
$serviceActions.Controls.Add($adminWrite)

$dashboard = Add-Card $launch '运行概览' '' 116
$metricsGrid = [Windows.Forms.TableLayoutPanel]::new()
$metricsGrid.Dock = 'Fill'
$metricsGrid.ColumnCount = 3
$metricsGrid.RowCount = 1
foreach ($width in @(27,45,28)) {
    $null = $metricsGrid.ColumnStyles.Add([Windows.Forms.ColumnStyle]::new('Percent',$width))
}
$null = $metricsGrid.RowStyles.Add([Windows.Forms.RowStyle]::new('Percent',100))
$dashboard.Controls.Add($metricsGrid)
$serviceMetric = Add-DashboardMetric $metricsGrid '服务状态' 0
$versionMetric = Add-DashboardMetric $metricsGrid '资源版本' 1
$profileMetric = Add-DashboardMetric $metricsGrid '本地存档' 2

function Update-DeskSummary {
    $snapshot = $releases.SelectedItem
    $serviceState = if ($script:ready) { '● 运行中' } elseif ($script:service) {
        if ($script:service.StopRequested) { '● 正在停服' } else { '● 正在启动' }
    } elseif ($script:serviceFailed) { '● 异常退出' } else { '○ 未启动' }
    $stateColor = if ($script:ready) { $green } elseif ($script:service -or $script:serviceFailed) { $amber } else { $ink }
    $version = if ($snapshot) { [string]$snapshot.Assets } else { '未选择' }
    $profile = if ($maxedCheck.Checked) { '满配测试档' } else { '普通独立档' }
    if ($serviceMetric.Text -cne $serviceState) { $serviceMetric.Text = $serviceState; $serviceMetric.ForeColor = $stateColor }
    if ($versionMetric.Text -cne $version) { $versionMetric.Text = $version }
    if ($profileMetric.Text -cne $profile) { $profileMetric.Text = $profile }
}

$resources = Add-Page '发布版本' '资源' '资源发布' '选择本地版本，不会改写全局默认版本。'
$detailsCard = Add-Card $resources '发布明细' '' 170
$resourceOutput = Add-Log $detailsCard
$resourceOutput.WordWrap = $true
$resourceOutput.BackColor = $white
$resourceOutput.ForeColor = $ink
$sourceCard = Add-Card $resources '选择发布' '' 146
$versionRow = Add-Bar $sourceCard
$null = Add-Text $versionRow '本地发布'
$releases = [Windows.Forms.ComboBox]::new()
$releases.DropDownStyle = 'DropDownList'
$releases.Width = 385
$releases.DisplayMember = 'Label'
$releases.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$versionRow.Controls.Add($releases)


$rootRow = Add-Bar $sourceCard
$null = Add-Text $rootRow '发布根目录'
$rootInput = Add-Input $rootRow 357 $(if ($ReleaseRoot) { Get-LocalPath $ReleaseRoot } else { Join-Path $repo 'data/resources' })
$browseRoot = Add-Button $rootRow '选择…' { Select-Folder $rootInput; Refresh-Releases }
$refreshRoot = Add-Button $rootRow '刷新' { Refresh-Releases }
$releases.Add_SelectedIndexChanged({
    $r = $releases.SelectedItem
    $resourceOutput.Text = if ($r) {
        "客户端版本   $($r.Client)" + [Environment]::NewLine +
        "资源版本     $($r.Assets)" + [Environment]::NewLine +
        "发布 ID      $($r.Id)" + [Environment]::NewLine +
        "内容包       $($r.Package)" + [Environment]::NewLine +
        '下次启动服务时生效。'
    } else { '该目录未找到可用发布。请选择包含 releases 目录的资源根目录。' }
})

$distributionPage = Add-Page '分发诊断' '资源' '资源分发诊断' '核对所选发布的 Windows 分发，或审查已有的资源分发配置。'
$distributionCard = Add-Card $distributionPage '离线校验' '结果在工具日志或报告目录查看；不会应用配置。' 121
$distributionBar = Add-Bar $distributionCard 43
$resourceCheck = Add-Button $distributionBar '校验所选发布' {
    $r = Selected-Release
    $conf = Write-DesktopProfile $r (Join-Path $desktopHome 'asset-audit') 18443 18444 $false
    Start-Task '校验资源分发' $serverExe @('--config',$conf.Config,'--resource-release',$r.Id,'--check-asset-distribution','--asset-conflicts')
    Show-DeskTask
} -Primary
$assetProfileButton = Add-Button $distributionBar '检查分发 TOML…' { Start-AssetProfileAudit }

$historyPage = Add-Page '历史活动' '资源' '历史活动' '进入独立的历史活动选择器，或导出所选内容包的活动目录。'
$historyCard = Add-Card $historyPage '漫游与目录' '漫游活动与常用私服使用不同存档。' 121
$historyBar = Add-Bar $historyCard 43
$historyButton = Add-Button $historyBar '打开漫游选择器…' {
    $r = Selected-Release
    Start-ScriptTask '历史活动' 'scripts/start-history.ps1' @('-GameDir',(Get-GameDir),'-Package',$r.Package,
        '-MainWorkDir',(Join-Path $repo 'run/client-service'),'-HistoryRoot',(Join-Path $desktopHome 'history'))
} -Primary
$historyCatalogButton = Add-Button $historyBar '导出历史活动目录' { Start-HistoryCatalog }

function Add-AdminPanel($Page,[string[]]$Labels,[string[]]$Routes,[switch]$HasUid) {
    $output = Add-Log $Page
    $output.Text = '启动本窗口管理的服务后可查询；此页只读。'
    $bar = Add-Bar $Page
    $choice = [Windows.Forms.ComboBox]::new()
    $choice.DropDownStyle = 'DropDownList'
    $choice.Width = 173
    $choice.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
    $choice.Items.AddRange([object[]]$Labels)
    $choice.SelectedIndex = 0
    $bar.Controls.Add($choice)
    $uid = $null
    if ($HasUid) {
        $null = Add-Text $bar 'UID'
        $uid = Add-Input $bar 105 '1'
        $uid.Enabled = $false
        $choice.Tag = $uid
        $choice.Add_SelectedIndexChanged({
            param($sender,$eventArgs)
            $sender.Tag.Enabled = $sender.SelectedIndex -eq 1
        })
    }
    $button = Add-Button $bar '读取' { param($owner) Start-AdminQuery $owner.Parent.Tag } -Primary
    $panel = @{ Choice = $choice; Routes = $Routes; Uid = $uid; Output = $output; Button = $button }
    # Add-Button calls its Tag; keep the query context on the parent bar.
    $bar.Tag = $panel
    return $panel
}
$admin = Add-Page '服务状态' '管理' '服务状态' '查看服务概览、分片或脱敏配置。'
$adminService = Add-AdminPanel $admin @('服务概览','分片','脱敏配置') @('overview','shards','config')
$adminPlayers = Add-Page '玩家' '管理' '玩家查询' '查看玩家列表，或按 UID 查找一名玩家。'
$playersPanel = Add-AdminPanel $adminPlayers @('玩家列表','按 UID 查玩家') @('players?limit=50','players/UID') -HasUid
$adminContent = Add-Page '游戏内容' '管理' '游戏内容查询' '查看运行中的服务所用活动、寻访和物品数据。'
$contentPanel = Add-AdminPanel $adminContent @('活动','寻访','物品') @('catalog/activities?limit=40','catalog/pools?limit=40','catalog/items?limit=40')
$adminCapture = Add-Page '抓包' '管理' '请求抓包摘要' '读取本窗口服务最近 30 条抓包记录，不修改捕获配置。'
$capturePanel = Add-AdminPanel $adminCapture @('抓包摘要') @('capture?limit=30')
$adminPanels = @($adminService,$playersPanel,$contentPanel,$capturePanel)

$savePage = Add-Page '存档操作' '管理' '玩家存档操作' '只管理本窗口启动的本机实例。此页不删除玩家账号。'
$saveOutput = Add-Log $savePage
$saveOutput.Text = '可查询备份。若要创建、覆盖或恢复存档，在启动台勾选允许存档写入后启动服务。'
$saveCard = Add-Card $savePage '操作和预览' '' 253
$saveReview = Add-BandLabel $saveCard '先预览目标与影响，再提交。' 26 9.5 $muted
$saveActionRow = Add-Bar $saveCard 43
$savePreview = Add-Button $saveActionRow '预览 / 查询' { Start-DeskPlayerPreview } -Primary
$saveCommit = Add-Button $saveActionRow '确认执行' { Submit-DeskPlayerPlan }
$saveDataRow = Add-Bar $saveCard 43
$saveFileLabel = Add-Text $saveDataRow '存档 JSON'
$saveFile = Add-Input $saveDataRow 350
$saveBrowse = Add-Button $saveDataRow '选择…' { Select-File $saveFile '存档 JSON (*.json)|*.json' }
$saveIdRow = Add-Bar $saveCard 43
$null = Add-Text $saveIdRow '备份 ID'
$saveBackupId = Add-Input $saveIdRow 290
$saveModeRow = Add-Bar $saveCard 43
$saveMode = [Windows.Forms.ComboBox]::new()
$saveMode.DropDownStyle = 'DropDownList'
$saveMode.Width = 172
$saveMode.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$saveMode.Items.AddRange([object[]]@('查询全部备份','创建新存档','覆盖现有存档','创建手动备份','从备份恢复','删除备份（不删玩家）'))
$saveMode.SelectedIndex = 0
$saveModeRow.Controls.Add($saveMode)
$null = Add-Text $saveModeRow '目标 UID'
$saveUid = Add-Input $saveModeRow 100 '1'
$saveMode.Add_SelectedIndexChanged({ Reset-DeskPlayerPlan })
foreach ($inputBox in @($saveUid,$saveFile,$saveBackupId)) { $inputBox.Add_TextChanged({ Reset-DeskPlayerPlan }) }

$toolsPage = Add-Page '基建规划' '工具' '离线基建规划' '从指定快照运行基建规划并导出结果，不改存档。'
$planner = Add-Card $toolsPage '规划输入' '使用在资源页选中的内容包。' 224
$planAction = Add-Bar $planner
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
    Show-DeskTask
}
$planRow = Add-Bar $planner
$null = Add-Text $planRow '规划配置'
$planInput = Add-Input $planRow 380
$null = Add-Button $planRow '选择…' { Select-File $planInput 'JSON 配置 (*.json)|*.json' }
$saveRow = Add-Bar $planner
$null = Add-Text $saveRow '快照 JSON'
$saveInput = Add-Input $saveRow 380
$null = Add-Button $saveRow '选择…' { Select-File $saveInput 'JSON 存档 (*.json)|*.json' }
$maintenancePage = Add-Page '项目维护' '工具' '项目维护' '构建本地工具，或定位游戏与插件文件。'
$buildCard = Add-Card $maintenancePage '开发环境' '构建服务、基建规划器或战斗求解器，不会启动游戏。' 170
$buildRow = Add-Bar $buildCard
$buildButton = Add-Button $buildRow '构建桌面所需工具' {
    Start-Task '构建服务与基建规划器（离线）' (Get-Command cargo -ErrorAction Stop).Source @(
        'build','--offline','-p','dtnext-bin','--bin','dtnext','--bin','dtnext-base-plan')
    Show-DeskTask
}
$buildSolver = Add-Button (Add-Bar $buildCard) '构建战斗求解器' {
    Start-Task '构建战斗求解器（离线）' (Get-Command cargo -ErrorAction Stop).Source @(
        'build','--offline','--release','-p','battle-solver')
    Show-DeskTask
}
$null = Add-Button $buildRow '插件源码' { Open-LocalFolder (Join-Path $repo 'tools/il2cpp-bridge/lua') }
$null = Add-Button $buildRow '游戏安装目录' { Open-LocalFolder (Get-GameDir) }

$replayPage = Add-Page '回放检查' '工具' '战斗回放检查' '直接读取已有 Journal 或离线原生结果，不执行脚本、不启动客户端。'
$replayOutput = Add-Log $replayPage
$replayOutput.Text = '选择准备好的 Journal 请求 JSON，或原生回放生成的 result.json。'
$replayOutput.BackColor = $consoleBg
$replayOutput.ForeColor = $consoleFg
$replayOutput.Font = [Drawing.Font]::new('Consolas',10)
$replayCard = Add-Card $replayPage '回放文件' 'Journal 显示编队规模和操作时间线；原生结果显示结算、漏怪与失败摘要。' 175
$replayActionRow = Add-Bar $replayCard 43
$replayInspect = Add-Button $replayActionRow '读取并分析' { Show-DeskBattleDocument } -Primary
$null = Add-Button $replayActionRow '打开文件目录' {
    $path = Get-LocalPath $battleFile.Text.Trim()
    if (-not [IO.File]::Exists($path)) { throw '请先选择存在的 JSON 文件。' }
    Open-LocalFolder (Split-Path -Parent $path)
}
$replayFileRow = Add-Bar $replayCard 43
$null = Add-Text $replayFileRow 'JSON 文件'
$battleFile = Add-Input $replayFileRow 375
$null = Add-Button $replayFileRow '选择…' { Select-File $battleFile '回放 JSON (*.json)|*.json' }

$solverPage = Add-Page '战斗求解' '工具' '原生战斗求解' '按实际干员练度搜索指定关卡；只用原版战斗引擎验证，不启动游戏或改存档。'
$solverOutput = Add-Log $solverPage
$solverOutput.BackColor = $consoleBg
$solverOutput.ForeColor = $consoleFg
$solverOutput.Text = '在「资源」选定发布，再选择存档、同版 LevelData 和独立 Worker。'
$solverCard = Add-Card $solverPage '单关求解' '请使用不与其他任务共享的 Worker；低完整性 Worker 需可写的非 C 盘临时目录。' 340
$solverActions = Add-Bar $solverPage 43
$solverStart = Add-Button $solverActions '开始求解' { Start-DeskBattleSolve } -Primary
$solverInputs = Add-Button $solverActions '收起参数' {
    $solverCard.Parent.Visible = -not $solverCard.Parent.Visible
    $solverInputs.Text = if ($solverCard.Parent.Visible) { '收起参数' } else { '显示参数' }
}
$solverStop = Add-Button $solverActions '取消' { Stop-DeskBattleSolve }
$solverStop.Enabled = $false
$null = Add-Button $solverActions '工具日志' { Show-DeskTask }
$solverOpen = Add-Button $solverActions '打开本次报告' { Open-LocalFolder $script:solverReportDir }
$solverOpen.Enabled = $false
$solverOptions = Add-Bar $solverCard 43
$null = Add-Text $solverOptions '目标'
$solverGoal = [Windows.Forms.ComboBox]::new()
$solverGoal.DropDownStyle = 'DropDownList'
$solverGoal.Width = 125
$solverGoal.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$solverGoal.Items.AddRange([object[]]@('任意通关','满血三星零漏怪'))
$solverGoal.SelectedIndex = 0
$solverOptions.Controls.Add($solverGoal)
$null = Add-Text $solverOptions '候选上限'
$solverBudget = [Windows.Forms.NumericUpDown]::new()
$solverBudget.Width = 56
$solverBudget.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$solverBudget.Minimum = 1; $solverBudget.Maximum = 24; $solverBudget.Value = 4
$solverOptions.Controls.Add($solverBudget)
$null = Add-Text $solverOptions '种子'
$solverSeed = [Windows.Forms.NumericUpDown]::new()
$solverSeed.Width = 105
$solverSeed.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$solverSeed.Minimum = [int]::MinValue; $solverSeed.Maximum = [int]::MaxValue; $solverSeed.Value = 17
$solverOptions.Controls.Add($solverSeed)
$solverStageRow = Add-Bar $solverCard 43
$null = Add-Text $solverStageRow '关卡编号 / ID'
$solverStage = Add-Input $solverStageRow 250
$solverRosterRow = Add-Bar $solverCard 43
$null = Add-Text $solverRosterRow '存档 / 名单'
$solverRoster = Add-Input $solverRosterRow 330
$null = Add-Button $solverRosterRow '选择…' { Select-File $solverRoster '存档或名单 (*.json)|*.json' }
$solverLevelsRow = Add-Bar $solverCard 43
$null = Add-Text $solverLevelsRow 'LevelData'
$solverLevels = Add-Input $solverLevelsRow 300
$null = Add-Button $solverLevelsRow '目录…' { Select-Folder $solverLevels }
$null = Add-Button $solverLevelsRow '文件…' { Select-File $solverLevels 'LevelData (*.json)|*.json' }
$solverWorkerRow = Add-Bar $solverCard 43
$null = Add-Text $solverWorkerRow '原生 Worker'
$solverWorker = Add-Input $solverWorkerRow 330
$null = Add-Button $solverWorkerRow '选择…' { Select-Folder $solverWorker }
$solverScratchRow = Add-Bar $solverCard 43
$null = Add-Text $solverScratchRow '临时目录'
$solverScratch = Add-Input $solverScratchRow 330 $env:DTNEXT_WORKER_SCRATCH
$null = Add-Button $solverScratchRow '选择…' { Select-Folder $solverScratch }
$strongholdPage = Add-Page '卫戍协议' '管理' '卫戍协议诊断' '查看本窗口服务的协作房间、房间详情和玩家所在房间；不关闭房间。'
$strongholdOutput = Add-Log $strongholdPage
$strongholdOutput.Text = '请先启动本地服务。房间列表每页 20 条。若发布未带卫戍数据，可在此选择规程配置。'
$strongholdCard = Add-Card $strongholdPage '协作房间' '默认使用发布内置数据，可选用匹配的规程表，重启服务后生效。' 171
$strongholdRow = Add-Bar $strongholdCard 43
$strongholdMode = [Windows.Forms.ComboBox]::new()
$strongholdMode.DropDownStyle = 'DropDownList'
$strongholdMode.Width = 138
$strongholdMode.Margin = [Windows.Forms.Padding]::new(3,7,8,0)
$strongholdMode.Items.AddRange([object[]]@('房间列表','按房间号查询','按玩家 UID 查询'))
$strongholdMode.SelectedIndex = 0
$strongholdRow.Controls.Add($strongholdMode)
$null = Add-Text $strongholdRow '房间号 / UID'
$strongholdKey = Add-Input $strongholdRow 105
$strongholdKey.Enabled = $false
$strongholdMode.Add_SelectedIndexChanged({
    $strongholdKey.Enabled = $strongholdMode.SelectedIndex -gt 0
    $script:roomCursor = $null
})
$strongholdQuery = Add-Button $strongholdRow '查询' { Start-StrongholdRead } -Primary
$strongholdNext = Add-Button $strongholdRow '下一页' { Start-StrongholdRead -Next }
$strongholdConfigRow = Add-Bar $strongholdCard 43
$null = Add-Text $strongholdConfigRow '规程配置'
$strongholdConfig = Add-Input $strongholdConfigRow 360 $RegulationPath
$strongholdBrowseConfig = Add-Button $strongholdConfigRow '可选…' { Select-File $strongholdConfig '规程 JSON (*.json)|*.json' }

$serviceLogPage = Add-Page '服务日志' '日志' '服务日志' '查看本窗口启动和管理的服务输出。'
$taskLogPage = Add-Page '工具日志' '日志' '工具日志' '查看刚运行的工具输出，或打开 JSON 报告目录。'
$serviceOutput = Add-Log $serviceLogPage
$taskOutput = Add-Log $taskLogPage
foreach ($logBox in @($serviceOutput, $taskOutput)) {
    $logBox.BackColor = $consoleBg
    $logBox.ForeColor = $consoleFg
    $logBox.Font = [Drawing.Font]::new('Consolas',10)
}
$serviceLogBar = Add-Bar $serviceLogPage
$null = Add-Button $serviceLogBar '打开本次存档目录' {
    if (-not $script:runtime) { throw '本窗口尚未启动过服务。' }
    Open-LocalFolder $script:runtime.Work
}
$taskLogBar = Add-Bar $taskLogPage
$null = Add-Button $taskLogBar '打开报告目录' { Open-LocalFolder (Join-Path $desktopHome 'reports') }

$timer = [Windows.Forms.Timer]::new()
$timer.Interval = 180
$timer.Add_Tick({
    try {
        if ($script:service) {
            Read-DesktopChild $script:service | ForEach-Object { Add-Line $serviceOutput $_ }
            if ($null -ne $script:service.ExitCode) {
                $code = $script:service.ExitCode
                $stopped = $script:service.StopRequested -and $code -eq 0
                $script:serviceFailed = -not $stopped
                $script:service.Process.Dispose()
                $script:pendingLaunch = $null
                Reset-DeskPlayerPlan
                $script:service = $null
                $script:ready = $false
                $statusText.Text = if ($stopped) { '服务已正常停止。' } else { "服务已退出（$code）。请检查服务日志。" }
                if ($Smoke) {
                    if ($stopped -and $script:smokePhase -eq 2) { $script:smokeDone = $true }
                    elseif (-not $script:fault) { $script:fault = "服务提前退出：$code。$($serviceOutput.Text)" }
                }
            } elseif (-not $script:service.StopRequested -and -not $script:ready) {
                if ([datetime]::UtcNow -gt $script:startupLimit) {
                    if ($script:pendingLaunch) {
                        $script:pendingLaunch = $null
                        Add-Line $serviceOutput '等待服务就绪超时，已取消排队的客户端启动。'
                    }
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
            Read-DesktopChild $script:worker | ForEach-Object {
                if (-not $script:worker.Battle -or -not $_.StartsWith('[Out] ')) { Add-Line $taskOutput $_ }
                if ($script:worker.Battle -and $_.StartsWith('[Err] ')) { Add-Line $solverOutput $_.Substring(6) }
            }
            if ($null -ne $script:worker.ExitCode) {
                $code = $script:worker.ExitCode
                $statusText.Text = if ($script:worker.Battle) { Complete-DeskBattleSolve $script:worker.Battle $code }
                elseif ($code -eq 0) { '工具执行成功。' } else { "工具退出（$code）。请查看工具日志。" }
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
                    if (-not $response.IsSuccessStatusCode) {
                        $refusal = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
                        $detail = try { ($refusal | ConvertFrom-Json).error.message } catch { $null }
                        if ($requestState.Output -eq $strongholdOutput -and [int]$response.StatusCode -eq 503) {
                            $detail = '卫戍房间库不可用。确认发布含卫戍数据，或选用匹配的规程 JSON 后重启本机服务。'
                        }
                        if (-not $detail) { $detail = '请核对查询条件和服务日志。' }
                        throw ('查询失败：HTTP ' + [int]$response.StatusCode + ' · ' + $detail)
                    }
                    $parsed = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
                    if ($parsed.ok -ne $true) { throw '管理服务拒绝了查询。' }
                    $requestState.Output.Text = ConvertTo-Json -InputObject $parsed.data -Depth 40
                    if ($requestState.Complete) { & $requestState.Complete $parsed.data $requestState.Context }
                    if ($requestState.RoomList -and $script:ready -and $strongholdMode.SelectedIndex -eq 0) {
                        $script:roomCursor = $parsed.data.nextCursor
                    }
                } finally { $response.Dispose() }
            } catch { $requestState.Output.Text = $_.Exception.Message }
            finally { $requestState.Request.Dispose() }
        }
        if ($script:ready -and $script:pendingLaunch) {
            $queued = $script:pendingLaunch
            $script:pendingLaunch = $null
            try { Submit-DesktopPrivateClient $queued } catch { Show-Failure $_.Exception.Message }
        }
        Update-DeskSummary
        $busy = [bool]$script:service
        $op = [bool]$script:worker
        foreach ($control in @($rootInput,$browseRoot,$refreshRoot,$releases,$maxedCheck,$gamePortInput,$managePortInput,$adminWrite,$strongholdConfig,$strongholdBrowseConfig)) {
            $control.Enabled = -not $busy
        }
        $startButton.Enabled = -not $busy -and -not $op -and $releases.SelectedIndex -ge 0
        $stopButton.Enabled = $busy -and -not $script:service.StopRequested -and -not $op
        $noClientJob = -not $op -and -not $script:pendingLaunch
        $hasPath = -not [string]::IsNullOrWhiteSpace($clientPathInput.Text)
        $canPrivate = $noClientJob -and $hasPath -and $releases.SelectedIndex -ge 0 -and
            (-not $busy -or -not $script:service.StopRequested)
        $privateButton.Enabled = $configurePrivateButton.Enabled = $canPrivate
        $officialButton.Enabled = $restoreButton.Enabled = $noClientJob -and $hasPath
        $clientDetectButton.Enabled = $clientBrowseButton.Enabled = $noClientJob
        $bridgeRefresh.Enabled = $pluginRefresh.Enabled = $hasPath
        $pluginEnable.Enabled = $pluginDisable.Enabled = $noClientJob -and $hasPath
        $canQuery = $script:ready -and -not $script:api
        foreach ($panel in $adminPanels) { $panel.Button.Enabled = $canQuery }
        $writeAllowed = $script:ready -and $script:runtime.AdminWrite
        $savePreview.Enabled = $canQuery -and ($saveMode.SelectedIndex -eq 0 -or $writeAllowed)
        $saveCommit.Enabled = $canQuery -and $writeAllowed -and [bool]$script:playerPlan
        $saveFile.Enabled = $saveBrowse.Enabled = $saveMode.SelectedIndex -in 1,2
        $saveBackupId.Enabled = $saveMode.SelectedIndex -in 4,5
        $strongholdQuery.Enabled = $canQuery
        $strongholdNext.Enabled = $strongholdQuery.Enabled -and $strongholdMode.SelectedIndex -eq 0 -and [bool]$script:roomCursor
        $strongholdMode.Enabled = -not $script:api
        $historyCatalogButton.Enabled = $assetProfileButton.Enabled = -not $op -and $releases.SelectedIndex -ge 0
        $historyButton.Enabled = $noClientJob -and $hasPath -and $releases.SelectedIndex -ge 0
        $buildButton.Enabled = $buildSolver.Enabled = -not $op
        $solverStart.Enabled = -not $op -and $releases.SelectedIndex -ge 0
        $solverStop.Enabled = $op -and [bool]$script:worker.Battle -and -not $script:worker.Battle.Cancelled
        $solverOpen.Enabled = [bool]$script:solverReportDir
        if ($SolverSmoke) {
            if (-not $script:worker) {
                if ($script:solverResult.status -ne 'verified' -and -not $script:fault) {
                    $script:fault = "原生求解验证失败：$($script:solverResult.status)（$script:solverReportDir）。"
                }
                $form.Close()
                return
            }
            if ([datetime]::UtcNow -gt $solverSmokeUntil) {
                $script:fault = '原生求解冒烟验证超时。'
                Stop-DeskBattleSolve
            }
        }
        $resourceCheck.Enabled = -not $op -and -not $busy -and $releases.SelectedIndex -ge 0
        if ($script:closeAfterStop -and -not $script:service -and -not $script:worker) { $form.Close(); return }
        if ($Smoke) {
            if ($script:fault) {
                if ($script:service) { Stop-Service } else { $form.Close() }
                return
            }
            if ($script:ready -and $script:smokePhase -eq 0) {
                $script:smokePhase = 1
                Select-DesktopPage $admin
                $adminService.Button.PerformClick()
            } elseif ($script:smokePhase -eq 1 -and -not $script:api) {
                if ($adminService.Output.Text -notmatch '"players"') { throw ('管理查询没有得到预期字段：' + $adminService.Output.Text) }
                $script:smokePhase = 3
                Select-DesktopPage $strongholdPage
                $strongholdQuery.PerformClick()
            } elseif ($script:smokePhase -eq 3 -and -not $script:api) {
                if ($strongholdOutput.Text -match '"rooms"') { $script:smokeRoomResult = 'rooms returned' }
                elseif (-not $RegulationPath -and $strongholdOutput.Text -match 'HTTP 503') { $script:smokeRoomResult = 'unavailable correctly reported' }
                else { throw ('卫戍查询没有得到预期结果：' + $strongholdOutput.Text) }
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
    Refresh-DesktopClientLocation
    Select-DesktopPage $launch
    Update-DeskSummary
    $form.AutoScaleDimensions = [Drawing.SizeF]::new(96,96)
    $form.AutoScaleMode = 'Dpi'
    $form.ResumeLayout($true)
    $timer.Start()
    if ($Smoke) {
        $smokeUntil = [datetime]::UtcNow.AddSeconds(65)
        $form.ShowInTaskbar = $false
        $form.Opacity = 0
        $form.Add_Shown({
            try { Start-Service } catch { $script:fault = $_.Exception.Message }
        })
    }
    if ($SolverSmoke) {
        $solverSmokeUntil = [datetime]::UtcNow.AddMinutes(5)
        $form.ShowInTaskbar = $false
        $form.Opacity = 0
        $form.Add_Shown({
            $solverStage.Text = $SolverSmoke.Stage
            $solverRoster.Text = $SolverSmoke.Roster
            $solverLevels.Text = $SolverSmoke.Levels
            $solverWorker.Text = $SolverSmoke.Worker
            $solverScratch.Text = $SolverSmoke.Scratch
            $solverBudget.Value = 1
            Select-DesktopPage $solverPage
            $form.PerformLayout()
            if ($solverScratchRow.Bottom -gt $solverCard.ClientSize.Height) {
                $script:fault = '求解器参数面板发生裁切。'
                return
            }
            $solverStart.PerformClick()
        })
    }
    $null = $form.ShowDialog()
    if ($SolverSmoke) {
        if ($script:fault) { throw $script:fault }
        if ($script:solverResult.status -ne 'verified' -or $solverOutput.Text -notmatch '操作时间线') {
            throw '原生求解或界面结果不符合预期。'
        }
        Write-Output "PASS: GUI native solver / $($script:solverResult.stageId) / $($script:solverResult.nativeRuns) native runs / $script:solverReportDir"
    }
    if ($Smoke) {
        if (-not $script:smokeDone) { throw $script:fault }
        Write-Output "PASS: native form / release / loopback readiness / read-only management / Stronghold ($script:smokeRoomResult) / graceful stop; $desktopHome"
    }
} finally {
    $timer.Dispose()
    $http.Dispose()
    if ($script:service -and -not $script:service.StopRequested) { $script:service.Process.StandardInput.Close() }
    $form.Dispose()
    $lease.ReleaseMutex()
    $lease.Dispose()
}
