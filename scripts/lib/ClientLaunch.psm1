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

function Get-ClientBytesHash([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}

function Assert-ClientFileVersion([string]$Path, [string]$ExpectedHash) {
    $current = if (Test-Path -LiteralPath $Path) { Get-ClientFileHash $Path } else { '' }
    if ($current -ne $ExpectedHash) { throw '插件配置已由其它来源修改，请核对后重试。' }
}

function Write-ClientAtomicBytes([string]$Path, [byte[]]$Bytes, [string]$ExpectedHash) {
    $conditional = $PSBoundParameters.ContainsKey('ExpectedHash')
    $temp = $Path + '.' + [Guid]::NewGuid().ToString('N') + '.tmp'
    try {
        [IO.File]::WriteAllBytes($temp, $Bytes)
        for ($attempt = 0; ; $attempt++) {
            $replace = if ($conditional) { [bool]$ExpectedHash } else { [IO.File]::Exists($Path) }
            if ($conditional) { Assert-ClientFileVersion $Path $ExpectedHash }
            try {
                if ($replace) {
                    [IO.File]::Replace($temp, $Path, [System.Management.Automation.Language.NullString]::Value)
                } else { [IO.File]::Move($temp, $Path) }
                break
            } catch [IO.IOException] {
                # 这两种 Windows 错误保证原文件与临时文件仍在原位。
                $hresult = $_.Exception.GetBaseException().HResult
                if (-not $replace -or -not $IsWindows -or $attempt -ge 5 -or $hresult -notin @(0x80070020, 0x80070497)) { throw }
                Start-Sleep -Milliseconds 100
            }
        }
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}

function Write-ClientAtomicText([string]$Path, [string]$Text) {
    Write-ClientAtomicBytes $Path ([Text.Encoding]::UTF8.GetBytes($Text))
}

function Read-ClientPluginConfig([string]$Path) {
    try { $bytes = [IO.File]::ReadAllBytes($Path) }
    catch [IO.FileNotFoundException] {
        return [pscustomobject]@{ Path = $Path; Bytes = $null; Hash = ''; Config = @{ version = 1; plugins = @{} } }
    }
    $reader = [IO.StreamReader]::new([IO.MemoryStream]::new($bytes))
    try { $config = $reader.ReadToEnd() | ConvertFrom-Json -AsHashtable -NoEnumerate }
    catch { throw '现有插件配置无法解析，原文件保留。' }
    finally { $reader.Dispose() }
    if ($config -isnot [Collections.IDictionary] -or
        ($config.version -isnot [int] -and $config.version -isnot [long]) -or $config.version -ne 1 -or
        $config.plugins -isnot [Collections.IDictionary]) { throw '现有插件配置结构不兼容，原文件保留。' }
    [pscustomobject]@{ Path = $Path; Bytes = $bytes; Hash = Get-ClientBytesHash $bytes; Config = $config }
}

# 切换、服务启动和历史模式可能同时完成预检。将版本核对与替换放在同一个跨进程临界区。
function Invoke-ClientPluginEdit([string]$Path, [scriptblock]$Edit) {
    $key = Get-ClientBytesHash ([Text.Encoding]::UTF8.GetBytes([IO.Path]::GetFullPath($Path).ToUpperInvariant()))
    $mutex = [Threading.Mutex]::new($false, ('Local\DoctorateNext.PluginConfig.' + $key))
    $acquired = $false
    try {
        try { $acquired = $mutex.WaitOne() }
        catch [Threading.AbandonedMutexException] { $acquired = $true }
        & $Edit
    } finally {
        if ($acquired) { $mutex.ReleaseMutex() }
        $mutex.Dispose()
    }
}

function Write-ClientPluginConfig($Snapshot, [string]$BackupDir) {
    $backup = $null
    if ($Snapshot.Hash) {
        $backup = Join-Path $BackupDir ('dtnext-plugins.' + $Snapshot.Hash + '.json')
        if (-not [IO.File]::Exists($backup)) {
            try { Write-ClientAtomicBytes $backup $Snapshot.Bytes -ExpectedHash '' }
            catch { if (-not [IO.File]::Exists($backup)) { throw } }
        }
        if ((Get-ClientFileHash $backup) -ne $Snapshot.Hash) { throw '原插件配置备份校验失败。' }
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes(($Snapshot.Config | ConvertTo-Json -Depth 100))
    $hash = Get-ClientBytesHash $bytes
    Invoke-ClientPluginEdit $Snapshot.Path { Write-ClientAtomicBytes $Snapshot.Path $bytes -ExpectedHash $Snapshot.Hash }
    [pscustomobject]@{ Hash = $hash; Backup = $backup }
}

function Restore-ClientPluginConfig([string]$Path, [string]$AppliedHash, [string]$OriginalHash, [string]$Backup) {
    if (-not $AppliedHash) { throw '缺少已应用配置的摘要。' }
    Invoke-ClientPluginEdit $Path {
        if ($OriginalHash) {
            $bytes = [IO.File]::ReadAllBytes($Backup)
            if ((Get-ClientBytesHash $bytes) -ne $OriginalHash) { throw '原配置备份校验失败。' }
            Write-ClientAtomicBytes $Path $bytes -ExpectedHash $AppliedHash
        } else {
            Assert-ClientFileVersion $Path $AppliedHash
            [IO.File]::Delete($Path)
        }
    }
}

Export-ModuleMember -Function Test-ClientGameRunning, Assert-ClientGameClosed, Assert-ClientUpdateComplete, Get-ClientFileHash, Write-ClientAtomicText, Read-ClientPluginConfig, Write-ClientPluginConfig, Restore-ClientPluginConfig
