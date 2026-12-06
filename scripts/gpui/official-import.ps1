#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Roster','Replay')][string]$Kind,
    [Parameter(Mandatory)][string]$OutputDir,
    [string]$GameDir,
    [ValidateRange(15,300)][int]$TimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent $root
. (Join-Path $root 'lib/desktop/client.ps1')
. (Join-Path $root 'lib/desktop/runtime-checks.ps1')
$install = Join-Path $repo 'tools/il2cpp-bridge/loader/install.state.json'
$game = if ($GameDir) { Get-DesktopArknightsDirectory $GameDir } else { (Find-DesktopArknights $install).Path }
if (-not $game -or (Get-DesktopBridgeStatus $game $install) -ne 'registered') { throw '请先安装受信任的客户端桥，再启动官服客户端。' }
$processes = @(Get-Process Arknights -ErrorAction SilentlyContinue)
if ($processes.Count -ne 1 -or $processes[0].Path -ine (Join-Path $game 'Arknights.exe')) { throw '请仅运行所选目录的官服客户端。' }
$cli = @('target/client-service-build/debug/il2cpp-bridge.exe','target/debug/il2cpp-bridge.exe') |
    ForEach-Object { Join-Path $repo $_ } | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $cli) { throw '未找到本项目的桥命令行程序。' }
$parent = [IO.Path]::GetFullPath((Join-Path $repo 'run/native-gpui/reports')) + [IO.Path]::DirectorySeparatorChar
$out = (Resolve-Path -LiteralPath $OutputDir).Path
if ($out -notmatch '^[D-Z]:\\' -or -not $out.StartsWith($parent,[StringComparison]::OrdinalIgnoreCase) -or
    [IO.Path]::GetDirectoryName($out) -ine $parent.TrimEnd([IO.Path]::DirectorySeparatorChar) -or
    (Get-Item -LiteralPath $out).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw '导入目录不属于 DTNext 的本地报告目录。' }
$capture = Join-Path $out ('capture-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($capture)
$cancel = Join-Path $out 'cancel'
$statePath = Join-Path $capture 'state'
$equals = '='
while ($capture.Contains("]$equals]")) { $equals += '=' }
$path = "[$equals[$capture]$equals]"
$symbol = if ($Kind -eq 'Roster') { 'DTNEXT_OFFICIAL_SAVE' } else { 'DTNEXT_OFFICIAL_REPLAY' }
$method = if ($Kind -eq 'Roster') { 'startRoster' } else { 'start' }
$lua = "if $symbol and $symbol.$method then $symbol" + ":${method}($path,$TimeoutSeconds) end"
$utf8 = [Text.UTF8Encoding]::new($false,$true)
function Read-State {
    try { [IO.File]::ReadAllText($statePath) } catch [IO.IOException] { '' }
}
function Invoke-Bridge([string]$Code) {
    & $cli --pipe '\\.\pipe\dtnext-il2cpp-bridge' lua-eval --chunk gui-official-import --code $Code 2>$null | Out-Null
    return ($LASTEXITCODE -eq 0)
}
function Write-Artifact([string]$Name,[byte[]]$Bytes) {
    $tmp = Join-Path $capture ($Name + '.tmp')
    [IO.File]::WriteAllBytes($tmp,$Bytes)
    [IO.File]::Move($tmp,(Join-Path $out $Name))
}
function Export-OfficialSnapshot {
    if ($Kind -eq 'Roster') {
        $chars = [IO.File]::ReadAllText((Join-Path $capture 'save.json'),$utf8) | ConvertFrom-Json -AsHashtable -Depth 50
        if ($chars -isnot [Collections.IDictionary] -or $chars.Count -lt 1 -or $chars.Count -gt 3000) { throw '官服未返回有效干员名单。' }
        foreach ($row in $chars.GetEnumerator()) {
            if ($row.Key -notmatch '^[0-9]+$' -or $row.Value -isnot [Collections.IDictionary] -or [string]$row.Value['charId'] -notmatch '^char_[a-z0-9_]+$') {
                throw '干员名单结构不受支持，未导入。'
            }
        }
        $json = @{ troop = @{ chars = $chars } } | ConvertTo-Json -Compress -Depth 60
        Write-Artifact 'roster.json' ($utf8.GetBytes($json))
        @{ kind='Roster'; count=$chars.Count; file='roster.json' } | ConvertTo-Json -Compress
    } else {
        $stage = [IO.File]::ReadAllText((Join-Path $capture 'stage'),$utf8)
        if ($stage -cnotmatch '^[A-Za-z0-9_.-]{1,120}$') { throw '缺少有效的关卡 ID。' }
        $b64 = [IO.File]::ReadAllText((Join-Path $capture 'replay.b64'),$utf8)
        $bytes = [Convert]::FromBase64String($b64)
        if ($bytes.Length -lt 4 -or $bytes[0] -ne 0x50 -or $bytes[1] -ne 0x4b) { throw '录像不是可识别的原生 ZIP。' }
        $memory = [IO.MemoryStream]::new($bytes,$false)
        try {
            $zip = [IO.Compression.ZipArchive]::new($memory,[IO.Compression.ZipArchiveMode]::Read)
            try {
                $entries = @($zip.Entries | Where-Object FullName -CEQ 'default_entry')
                if ($entries.Count -ne 1 -or $entries[0].Length -lt 2 -or $entries[0].Length -gt 16MB) { throw '录像缺少唯一有效的 default_entry。' }
                $stream = $entries[0].Open()
                try {
                    $reader = [IO.StreamReader]::new($stream,$utf8,$false)
                    try {
                        $buf = [char[]]::new([int]$entries[0].Length + 1)
                        $n = $reader.ReadBlock($buf,0,$buf.Length)
                        if ($n -ge $buf.Length) { throw '录像解压超限。' }
                        $journal = [string]::new($buf,0,$n)
                    } finally { $reader.Dispose() }
                } finally { $stream.Dispose() }
            } finally { $zip.Dispose() }
        } finally { $memory.Dispose() }
        $record = $journal | ConvertFrom-Json -AsHashtable -Depth 80
        if ($record -isnot [Collections.IDictionary] -or $record.Count -eq 0) { throw '录像内容不是可检查的 JSON。' }
        Write-Artifact 'replay.json' ($utf8.GetBytes($journal))
        Write-Artifact 'BattleReplay.zip' $bytes
        @{ kind='Replay'; stage=$stage; file='replay.json'; nativeFile='BattleReplay.zip' } | ConvertTo-Json -Compress
    }
}
try {
    if (Test-Path -LiteralPath $cancel) { throw '已取消导入。' }
    if (-not (Invoke-Bridge $lua)) { throw '连接客户端桥失败。请确认桥已安装并启用 local-service 插件。' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $announced = $false
    do {
        if (Test-Path -LiteralPath $cancel) { throw '已取消导入。' }
        if ($processes[0].HasExited) { throw '游戏已退出，导入已取消。' }
        $state = Read-State
        if ($state -and $state -ne 'armed') { break }
        if (-not $state -and $watch.Elapsed.TotalSeconds -gt 8) { throw '客户端未准备好。请确认安装的客户端桥支持官服导入。' }
        if ($state -eq 'armed' -and -not $announced) {
            $announced = $true
            $message = if ($Kind -eq 'Roster') { '请在游戏的官服登录页使用其提供的密码、扫码或短信验证码方式登录，直到进入大厅。' }
                       else { '请在已登录的官服客户端打开一次有代理记录的关卡录像。不会上传或保存新的官服录像。' }
            [Console]::Error.WriteLine('DTNEXT-PHASE ' + $message)
        }
        Start-Sleep -Milliseconds 180
    } while ($watch.Elapsed.TotalSeconds -lt ($TimeoutSeconds+8))
    switch ($state) {
        'ready' {}
        'login-required' { throw '请先停在官服原生登录页，然后点读取干员。' }
        'official-required' { throw '请切换到官服并进入大厅，再读取录像。' }
        'busy' { throw '同类导入仍在等待，请稍后重试。' }
        'cancelled' { throw '客户端切换了服务器，已取消。' }
        'missing-replay' { throw '这次官服响应没有录像，请选择已有记录的关卡。' }
        'request-failed' { throw '官服没有成功返回录像。' }
        'too-large' { throw '导入数据超过大小上限。' }
        'hook-failed' { throw '此版本客户端的读取接口未通过验证，未导入。' }
        { $_ -in @('armed','timeout') } { throw '等待官方客户端返回数据超时。' }
        default { throw '未收到可用的官方数据；没有生成导入文件。' }
    }
    if (Test-Path -LiteralPath $cancel) { throw '已取消导入。' }
    Export-OfficialSnapshot
} finally {
    $exitState = Read-State
    if ($exitState -in @('', 'armed')) {
        try { [void](Invoke-Bridge ("if $symbol then $symbol" + ":cancel($path) end")) } catch {}
    }
    foreach ($name in 'state','stage','save.json','replay.b64','roster.json.tmp','replay.json.tmp','BattleReplay.zip.tmp') {
        [IO.File]::Delete((Join-Path $capture $name))
    }
    [IO.Directory]::Delete($capture)
}
