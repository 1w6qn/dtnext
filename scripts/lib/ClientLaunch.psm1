#requires -Version 7.0

$ErrorActionPreference = 'Stop'

function Test-ClientGameRunning {
    return [bool](Get-Process -Name Arknights -ErrorAction SilentlyContinue)
}

function Assert-ClientGameClosed([string]$Message) {
    if (Test-ClientGameRunning) { throw $Message }
}

function Assert-ClientUpdateComplete([string]$Loader) {
    $path = Join-Path $Loader 'dist/hgsdk-delivery.json'
    if (Test-Path -LiteralPath $path) {
        try { $pending = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -AsHashtable }
        catch { throw '上一次 HGSDK 更新状态无法读取，请先核对该更新的结果。' }
        if ($pending.status -notin @('installed', 'superseded')) {
            throw ('上一次 HGSDK 更新尚未确认结束（' + $pending.status + '），请先完成或明确取消它。')
        }
    }
    $updaters = @(Get-CimInstance Win32_Process | Where-Object {
        $_.Name -in @('pwsh.exe', 'powershell.exe') -and
        $_.CommandLine -like '*hgsdk-update-after-exit.*.ps1*'
    })
    if ($updaters.Count -gt 0) { throw '仍有延后更新任务运行；请等待其结束后重试。' }
}

function Get-ClientFileHash([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-ClientAtomicText([string]$Path, [string]$Text) {
    $temp = $Path + '.' + [Guid]::NewGuid().ToString('N') + '.tmp'
    try {
        [IO.File]::WriteAllText($temp, $Text, [Text.UTF8Encoding]::new($false))
        if (Test-Path -LiteralPath $Path) {
            for ($attempt = 0; ; $attempt++) {
                try {
                    [IO.File]::Replace($temp, $Path, [System.Management.Automation.Language.NullString]::Value)
                    break
                } catch [IO.IOException] {
                    # 只有这两种 Windows 错误能保证原文件与临时文件仍在原位。
                    $hresult = $_.Exception.GetBaseException().HResult
                    if (-not $IsWindows -or $attempt -ge 5 -or $hresult -notin @(0x80070020, 0x80070497)) { throw }
                    Start-Sleep -Milliseconds 100
                }
            }
        } else {
            [IO.File]::Move($temp, $Path)
        }
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}

Export-ModuleMember -Function Test-ClientGameRunning, Assert-ClientGameClosed, Assert-ClientUpdateComplete, Get-ClientFileHash, Write-ClientAtomicText
