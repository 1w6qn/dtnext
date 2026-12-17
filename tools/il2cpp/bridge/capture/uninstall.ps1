# 卸载本工具记录的抓包代理，不覆盖其它工具或更新后的文件。
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$GameDir,
    [switch]$NoKill,
    [switch]$KeepIni
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
. (Join-Path $here '../../../../scripts/lib/ClientUninstall.ps1')
$stateFile = Join-Path $here 'install.state.json'
$backupDir = Join-Path $here 'backup'
$plan = Get-ClientUninstallPlan $stateFile $backupDir $GameDir
$stateHash = $plan.StateHash

# NoKill/KeepIni 保留为旧命令兼容；卸载不结束进程，也不删除无安装摘要的配置。
foreach ($name in @('Arknights', 'Hypergryph Launcher')) {
    if (Get-Process -Name $name -ErrorAction SilentlyContinue) {
        throw '游戏或启动器仍在运行，请手动关闭后重试；未修改任何文件。'
    }
}
$plan = Get-ClientUninstallPlan $stateFile $backupDir $GameDir
if ($plan.StateHash -ne $stateHash) { throw '安装记录已变化，请重新核对后重试。' }
if (-not $plan.AlreadyRestored) {
    $pending = Join-Path $plan.GameDir ('d3dcompiler_47.restore.' + [Guid]::NewGuid().ToString('N') + '.tmp')
    try {
        $source = [IO.File]::OpenRead($plan.OriginalPath)
        try {
            $output = [IO.FileStream]::new($pending, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
            try { $source.CopyTo($output); $output.Flush($true) } finally { $output.Dispose() }
        } finally { $source.Dispose() }
        if ((Get-ClientUninstallHash $pending) -ne $plan.OriginalHash -or
            (Get-ClientUninstallHash $plan.Target) -ne $plan.TargetHash -or
            (Get-ClientUninstallHash $stateFile) -ne $stateHash) { throw '恢复前文件或记录已变化；未替换 DLL。' }
        [IO.File]::Replace($pending, $plan.Target, [System.Management.Automation.Language.NullString]::Value)
    } finally {
        if (Test-Path -LiteralPath $pending) { Remove-Item -LiteralPath $pending }
    }
}
if ((Get-ClientUninstallHash $plan.Target) -ne $plan.OriginalHash) { throw '恢复后的完整摘要不符，保留安装记录。' }
if (Test-Path -LiteralPath $plan.Original) {
    if ((Get-ClientUninstallHash $plan.Original) -ne $plan.OriginalHash) { throw '原 DLL 副本已变化，保留安装记录。' }
    Remove-Item -LiteralPath $plan.Original
}
# 旧安装记录没有配置摘要，不能证明 ini 的归属；保留供用户自行处理。
if ((Get-ClientUninstallHash $stateFile) -ne $stateHash) { throw '安装记录已变化，未删除。' }
Remove-Item -LiteralPath $stateFile
Write-Host "已还原安装时记录的 DLL：$($plan.Target)"
Write-Host "  sha256=$($plan.OriginalHash)"
Write-Host '卸载完成。'
