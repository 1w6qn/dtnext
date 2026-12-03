function Get-ReleaseChoices([string]$Root) {
    $current = $null
    try { $current = (Get-Content -LiteralPath (Join-Path $Root 'current.json') -Raw | ConvertFrom-Json).release } catch {}
    foreach ($folder in @(Get-ChildItem -LiteralPath (Join-Path $Root 'releases') -Directory -ErrorAction SilentlyContinue | Sort-Object Name)) {
        if ($folder.Name -cnotmatch '^[a-f0-9]{64}$') { continue }
        $manifest = Join-Path $folder.FullName 'release.json'
        try {
            if ((Get-Item -LiteralPath $manifest).Length -gt 2MB -or
                (Get-FileHash -LiteralPath $manifest).Hash.ToLowerInvariant() -cne $folder.Name) { continue }
            $m = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
            if ($m.package -cnotmatch '^pkg/[a-f0-9]{64}$' -or
                $m.client_version -cnotmatch '^\d+(\.\d+)+$' -or $m.res_version -cnotmatch '^[A-Za-z0-9_-]{1,80}$' -or
                -not [IO.File]::Exists((Join-Path $folder.FullName 'hot_update_list.json')) -or
                -not [IO.File]::Exists((Join-Path $folder.FullName ($m.package + '/manifest.json')))) { continue }
            [pscustomobject]@{
                Id = $folder.Name; Root = $Root; Client = $m.client_version; Assets = $m.res_version
                Package = Join-Path $folder.FullName $m.package
                Label = "$($m.client_version)   /   $($m.res_version)   /   $($folder.Name.Substring(0, 8))" +
                    $(if ($folder.Name -eq $current) { '   ·   当前发布' })
                Current = $folder.Name -eq $current
            }
        } catch { continue }
    }
}

function Write-DesktopProfile($Release, [string]$HomeDir, [int]$GamePort, [int]$ManagePort, [bool]$Maxed, [string]$RegulationPath, [bool]$AdminWrite) {
    if ($GamePort -eq $ManagePort) { throw '游戏端口和管理端口不能相同。' }
    $base = Join-Path $HomeDir $Release.Id
    $work = Join-Path $base $(if ($Maxed) { 'maxed' } else { 'normal' })
    $null = New-Item -Path $work -ItemType Directory -Force
    $quote = { param($value) ConvertTo-Json -InputObject $value -Compress }
    $maxedConfig = if ($Maxed) { 'version_test_account_dir = ' + (& $quote (Join-Path $work 'accounts')) }
    $regulationConfig = if ($RegulationPath) { 'autochess_regulation_path = ' + (& $quote $RegulationPath) }
    $toml = @"
listen = "127.0.0.1:$GamePort"
auth_mode = "single"
server_uid = "1"
dev_secret = "1"
major_version = "446"
shards = 1
client_lua_console = true
log_dir = "state/logs"
config_path = "state/config.redb"
social_path = "state/social.redb"
pay_orders_path = "state/pay-orders.json"
mail_path = "state/mails.json"
$maxedConfig
$regulationConfig
[resource_update]
root = $(& $quote $Release.Root)
required = true
on_start = false
[asset_distribution]
platform = "windows"
region = "cn"
mode = "current"
[manage]
listen = "127.0.0.1:$ManagePort"
readonly = $((-not $AdminWrite).ToString().ToLowerInvariant())
token_file = "state/admin-token"
health_public = true
"@
    $config = Join-Path $work 'desktop.generated.toml'
    $temp = $config + '.' + $PID + '.tmp'
    try {
        [IO.File]::WriteAllText($temp, $toml)
        [IO.File]::Move($temp, $config, $true)
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
    }
    [pscustomobject]@{ Config = $config; Work = $work; Game = $GamePort; Manage = $ManagePort; Release = $Release; AdminWrite = $AdminWrite }
}

function Start-DesktopChild([string]$File, [string[]]$Arguments, [string]$Work, [switch]$Service, [string]$OutputPath, [hashtable]$Environment) {
    $info = [Diagnostics.ProcessStartInfo]::new($File)
    $info.WorkingDirectory = $Work
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.RedirectStandardInput = [bool]$Service
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    foreach ($entry in ($Environment ?? @{}).GetEnumerator()) { $info.Environment[$entry.Key] = $entry.Value }
    $report = if ($OutputPath) {
        $reportStream = [IO.File]::Open($OutputPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        [IO.StreamWriter]::new([IO.Stream]$reportStream, [Text.UTF8Encoding]::new($false), 4096, $false)
    }
    try { $proc = [Diagnostics.Process]::Start($info) }
    catch { if ($report) { $report.Dispose() }; throw }
    [pscustomobject]@{
        Process = $proc; Out = $proc.StandardOutput.ReadLineAsync(); Err = $proc.StandardError.ReadLineAsync()
        ExitCode = $null; StopRequested = $false; Report = $report; Battle = $null
    }
}

function Read-DesktopChild($Child, [int]$Limit = 32) {
    foreach ($stream in 'Out','Err') {
        for ($i=0; $i -lt $Limit -and $Child.$stream -and $Child.$stream.IsCompleted; $i++) {
            $line = $null
            try { $line = $Child.$stream.GetAwaiter().GetResult() } catch {}
            if ($null -eq $line) { $Child.$stream = $null; break }
            $Child.$stream = if ($stream -eq 'Out') { $Child.Process.StandardOutput.ReadLineAsync() }
                else { $Child.Process.StandardError.ReadLineAsync() }
            if ($stream -eq 'Out' -and $Child.Report) { $Child.Report.WriteLine($line) }
            if ($line.Length -gt 6000) { $line = $line.Substring(0,6000) + ' …' }
            if ($line.Length) { "[$stream] $line" }
        }
    }
    if ($Child.Process.HasExited -and -not $Child.Out -and -not $Child.Err) {
        if ($Child.Report) { $Child.Report.Dispose(); $Child.Report = $null }
        $Child.ExitCode = $Child.Process.ExitCode
    }
}

function Test-DesktopListener([int]$Port, [int]$ProcessId) {
    return [bool](Get-NetTCPConnection -State Listen -LocalPort $Port -LocalAddress 127.0.0.1 -OwningProcess $ProcessId -ErrorAction SilentlyContinue)
}

function Get-DesktopClientVersion([string]$GameDir) {
    $path = Join-Path $GameDir 'Arknights_Data/globalgamemanagers'
    if ((Get-Item -LiteralPath $path).Length -gt 16MB) { throw '无法识别游戏版本。' }
    $raw = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($path))
    $versions = @([regex]::Matches($raw,
        '\x01\x00\x01\x01\x01\x00\x00\x00(?<len>[\x05-\x10])\x00\x00\x00(?<ver>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00') |
        Where-Object { $_.Groups['ver'].Length -eq [int][char]$_.Groups['len'].Value } |
        ForEach-Object { $_.Groups['ver'].Value } | Sort-Object -Unique)
    if ($versions.Count -ne 1) { throw '无法识别唯一的游戏版本，已取消私服启动。' }
    return $versions[0]
}
