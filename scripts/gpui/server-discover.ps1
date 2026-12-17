#requires -Version 7.0
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$reports = Join-Path $repo 'run/native-gpui/reports'
# An existing console-owned service must have both the pinned-launch config and its
# own listeners. Do not discover arbitrary listeners or use management credentials.
$net = @(& (Join-Path $env:SystemRoot 'System32/netstat.exe') -ano -p TCP)
if ($LASTEXITCODE -ne 0) { throw '无法核对本机服务监听。' }
$found = @(
    foreach ($proc in @(Get-CimInstance Win32_Process -Filter "Name='dtnext.exe'" -ErrorAction Stop)) {
        if (!$proc.ExecutablePath -or !$proc.ExecutablePath.StartsWith($repo + '\', [StringComparison]::OrdinalIgnoreCase)) { continue }
        $hostSlot = $null; $releaseId = $null
        if ($proc.CommandLine -cmatch '(?:^|\s)--launcher-slot\s+(normal|maxed|slot-[a-f0-9]{16})(?:\s|$)') {
            $hostSlot = $Matches[1]
            if ($proc.CommandLine -cnotmatch '(?:^|\s)--resource-release\s+([a-f0-9]{64})(?:\s|$)') { continue }
            $releaseId = $Matches[1]
        }
        if ((!$hostSlot -and $proc.CommandLine -notmatch '(?i)(?:^|\s)--launcher-stdin(?:\s|$)') -or
            $proc.CommandLine -notmatch '(?i)(?:^|\s)--config\s+(?:"([^"]+)"|(\S+))') { continue }
        $cfg = if ($Matches[1]) { $Matches[1] } else { $Matches[2] }
        if ($cfg.StartsWith('\\?\')) { $cfg = $cfg.Substring(4) }
        try { $cfg = [IO.Path]::GetFullPath($cfg) } catch { continue }
        $folder = Split-Path -Parent $cfg
        if ((Split-Path -Parent $folder) -ine $reports -or (Split-Path -Leaf $folder) -notmatch '^service-\d+-\d+$' -or
            (Split-Path -Leaf $cfg) -ine 'server.toml') { continue }
        $file = Get-Item -LiteralPath $cfg -ErrorAction SilentlyContinue
        if (!$file -or $file.Length -gt 16384 -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        $text = [IO.File]::ReadAllText($cfg)
        $game = [regex]::Match($text, '(?m)\Alisten\s*=\s*"127\.0\.0\.1:(\d{4,5})"').Groups[1].Value -as [int]
        $manage = [regex]::Match($text, '(?m)^\[manage\]\s*\r?\nlisten\s*=\s*"127\.0\.0\.1:(\d{4,5})"').Groups[1].Value -as [int]
        if ($game -notin 1024..65535 -or $manage -notin 1024..65535 -or $game -eq $manage) { continue }
        $pidPattern = [regex]::Escape([string]$proc.ProcessId)
        if (!($net -match "^\s*TCP\s+127\.0\.0\.1:${game}\s+0\.0\.0\.0:0\s+\S+\s+${pidPattern}\s*$") -or
            !($net -match "^\s*TCP\s+127\.0\.0\.1:${manage}\s+0\.0\.0\.0:0\s+\S+\s+${pidPattern}\s*$")) { continue }
        [ordered]@{ pid=[int]$proc.ProcessId; game=$game; manage=$manage
            slot=$hostSlot; release=$releaseId; run=if ($hostSlot) { Split-Path -Leaf $folder } else { $null } }
    }
)
ConvertTo-Json -InputObject $found -Compress
