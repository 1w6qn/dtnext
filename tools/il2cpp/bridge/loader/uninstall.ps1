# 卸载本工具记录的桥，不覆盖其它工具或更新后的文件。
[CmdletBinding()]
param(
    [string]$GameDir,
    [string]$ExeName = 'Arknights.exe'
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
. (Join-Path $here '../../../../scripts/lib/ClientUninstall.ps1')
$stateFile = Join-Path $here 'install.state.json'
$backupDir = Join-Path $here 'backup'
$plan = Get-ClientUninstallPlan $stateFile $backupDir $GameDir -Bridge
$GameDir = $plan.GameDir
$stateHash = $plan.StateHash

foreach ($name in @([IO.Path]::GetFileNameWithoutExtension($ExeName), 'Arknights')) {
    if (Get-Process -Name $name -ErrorAction SilentlyContinue) {
        throw '游戏仍在运行，请手动关闭后重试；未修改任何文件。'
    }
}
$plan = Get-ClientUninstallPlan $stateFile $backupDir $GameDir -Bridge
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
if ($plan.BridgeHash) {
    if ((Get-ClientUninstallHash $plan.BridgePath) -ne $plan.BridgeHash) { throw '桥 DLL 已变化，保留桥文件和安装记录。' }
    Remove-Item -LiteralPath $plan.BridgePath
}
if (Test-Path -LiteralPath $plan.Original) {
    if ((Get-ClientUninstallHash $plan.Original) -ne $plan.OriginalHash) { throw '原 DLL 副本已变化，保留安装记录。' }
    Remove-Item -LiteralPath $plan.Original
}
if ((Get-ClientUninstallHash $stateFile) -ne $stateHash) { throw '安装记录已变化，未删除。' }
Remove-Item -LiteralPath $stateFile
Write-Host "已还原安装时记录的 DLL：$($plan.Target)"
Write-Host "  sha256=$($plan.OriginalHash)"
