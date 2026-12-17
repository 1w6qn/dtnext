#requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('preview','queue','previous','rollback','cancel','recover','apply')][string]$Action,
    [string]$Archive,
    [ValidatePattern('^[a-f0-9]{64}$')][string]$ExpectedSha,
    [int]$LauncherPid
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot '../lib/desktop/upgrade.ps1')
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$worker = $Action -eq 'apply'
if ($worker) {
    if ([IO.Path]::GetFileName($root) -cne 'worker' -or
        [IO.Path]::GetFileName([IO.Path]::GetDirectoryName($root)) -cne '.desktop-update') {
        throw '只有隔离的桌面升级进程可以执行版本切换。'
    }
    $root = [IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($root))
}
function Show-DesktopUpdateMessage([string]$Text) {
    Add-Type -AssemblyName PresentationFramework
    [void][Windows.MessageBox]::Show($Text,'DoctorateNext')
}
function Start-CheckedDesktop {
    # Start-DesktopSwitch has already verified the complete installed program
    # inventory. Do not execute the new bootstrap as a second preflight.
    foreach ($file in 'vcruntime140.dll','msvcp140.dll') {
        if (-not [IO.File]::Exists((Join-Path ([Environment]::SystemDirectory) $file))) {
            throw "缺少 $file。请先安装 Microsoft Visual C++ x64 运行库。"
        }
    }
    $gui = Assert-UpdatePath $root 'target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe'
    # The player's requested desktop is the only interactive process.
    $app = [Diagnostics.Process]::Start([Diagnostics.ProcessStartInfo]@{FileName=$gui;WorkingDirectory=$root;UseShellExecute=$false})
    $deadline = [DateTimeOffset]::UtcNow.AddSeconds(25)
    while ([DateTimeOffset]::UtcNow -lt $deadline) {
        if ($app.WaitForExit(250)) { throw "新版桌面在显示窗口前退出（$($app.ExitCode)）。" }
        $app.Refresh()
        if ($app.MainWindowHandle -ne 0) { return $true }
    }
    # Never terminate a program just because its window took too long to show.
    return $false
}
try {
    if (-not $IsWindows -or $root -notmatch '^[A-Z]:\\' -or [IO.Directory]::Exists((Join-Path $root '.git')) -or
        [IO.File]::Exists((Join-Path $root 'dev.ps1'))) { throw '升级只适用于解压的 Windows 桌面包。' }
    $vault = Assert-UpdatePath $root '.desktop-update'
    [void][IO.Directory]::CreateDirectory($vault)
    $lease = [IO.File]::Open((Assert-UpdatePath $vault 'lock'),[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    $pending = Assert-UpdatePath $vault 'pending.json'
    $journal = Assert-UpdatePath $vault 'switching.json'
    $previous = Assert-UpdatePath $vault 'previous.json'
    if ($worker) {
        if ($LauncherPid -gt 0) {
            $starter = Get-Process -Id $LauncherPid -ErrorAction SilentlyContinue
            if ($starter -and -not $starter.WaitForExit(10000)) { throw '启动器仍在使用，未切换版本。' }
        }
        if (Get-Process -Name Arknights,dtnext,dtnext-gpui -ErrorAction SilentlyContinue) {
            throw '请正常退出游戏、服务端和其他桌面窗口，再重新打开。没有强制结束任何进程。'
        }
        if ([IO.File]::Exists($journal)) {
            Restore-DesktopSwitch $root $vault (Read-UpdateJson $journal)
            Show-DesktopUpdateMessage '上次升级中断，已核验并恢复旧程序。请重新打开。'
            return
        }
        $plan = Read-UpdateJson $pending
        try {
            Start-DesktopSwitch $root $vault $plan
            $visible = Start-CheckedDesktop
        } catch {
            $message = $_.Exception.Message
            if ([IO.File]::Exists($journal)) {
                Restore-DesktopSwitch $root $vault (Read-UpdateJson $journal)
                throw "新版启动失败，已恢复并核验旧程序。请重新打开。$message"
            }
            [IO.File]::Delete($pending)
            throw "新版未通过复核。原程序未改动。$message"
        }
        Complete-DesktopSwitch $vault $plan
        if (-not $visible) { Show-DesktopUpdateMessage '新版进程仍运行，尚未确认窗口。若一直无法显示，正常退出后按住 Shift 双击启动器退回。' }
        return
    }
    if ([IO.File]::Exists($journal)) { throw '有未完成的版本切换。请退出并从桌面包入口重新打开以恢复。' }
    if ($Action -eq 'recover') {
        if (-not [IO.File]::Exists($previous)) { throw '尚无可退回的旧版本。' }
        $ExpectedSha = (Read-UpdateJson $previous).inventory
        $Action = 'rollback'
    }
    if ($Action -eq 'cancel') {
        [IO.File]::Delete($pending)
        @{ state='cancelled'; message='已取消，下次仍使用当前版本。' } | ConvertTo-Json -Compress
        return
    }
    if ([IO.File]::Exists($pending)) { throw '已有等待重启的版本切换。取消后再选择其他包。' }
    $current = Read-DesktopBundle $root
    $platform = $current.manifest.platform
    $queue = $Action -in @('queue','rollback')
    if ($queue -and -not $ExpectedSha) { throw '请先核对候选版本。' }
    if ($Action -in @('preview','queue')) {
        if ($Archive -notmatch '^[A-Z]:\\' -or $Archive.Substring(2).Contains(':')) { throw '请选本地桌面 ZIP。' }
        $slot = [guid]::NewGuid().ToString('N')
        $path = Get-DesktopSlot $vault $slot
        $destination = if ($queue) {
            if ([IO.Path]::Exists($path)) { throw '待升级目录已占用。' }
            [void][IO.Directory]::CreateDirectory($path)
            $path
        }
        $package = Read-DesktopArchive $Archive $platform $ExpectedSha $destination
        $candidate = $package.manifest
        $fingerprint = $package.hash
        if ($candidate.commit -ceq $current.manifest.commit -and $candidate.release -ceq $current.manifest.release) {
            throw '这是当前版本，不需要重复安装。'
        }
        if ($queue) { $verified = Read-DesktopBundle $path $platform -Fresh }
    } else {
        if (-not [IO.File]::Exists($previous)) { throw '尚无可退回的旧版本。' }
        $choice = Read-UpdateJson $previous
        $slot = $choice.slot
        $verified = Read-DesktopBundle (Get-DesktopSlot $vault $slot) $platform $choice.inventory
        $candidate = $verified.manifest
        $fingerprint = $verified.inventory
        if ($queue -and $ExpectedSha -cne $fingerprint) { throw '旧版已变化，请重新核对。' }
    }
    if ($queue) {
        Copy-DesktopWorker $root $vault $current
        Write-UpdateJson $pending @{
            next=$slot; backup=[guid]::NewGuid().ToString('N'); platform=$platform
            before=$current.inventory; after=$verified.inventory
        }
    }
    [ordered]@{
        state=if ($queue) {'queued'} else {'preview'}
        rollback=($Action -in @('previous','rollback'))
        oldVersion=$current.manifest.release; newVersion=$candidate.release; commit=$candidate.commit
        sha256=$fingerprint
        message=if ($queue) {'完整校验通过。退出桌面后双击原入口切换，存档和配置不移动。'} else {'请核对程序版本和指纹。'}
    } | ConvertTo-Json -Compress
} catch {
    if ($worker) { Show-DesktopUpdateMessage $_.Exception.Message }
    else { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message) }
    exit 1
} finally { if ($lease) { $lease.Dispose() } }
