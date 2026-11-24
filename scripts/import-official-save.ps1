#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateLength(1, 64)][string]$Uid = '1',
    [string]$LaunchPath = (Join-Path $PSScriptRoot '../run/client-service/launch.state.json'),
    [string]$BridgeExe,
    [string]$Pipe = '\\.\pipe\dtnext-il2cpp-bridge',
    [ValidateRange(30, 600)][int]$TimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'

if ($Uid -in @('.', '..') -or $Uid -match '\p{Cc}') { throw '目标 UID 无效。' }
$LaunchPath = (Resolve-Path -LiteralPath $LaunchPath).Path
if (-not $BridgeExe) {
    $launch = Get-Content -LiteralPath $LaunchPath -Raw | ConvertFrom-Json -AsHashtable
    $BridgeExe = $launch['bridgeExe']
    if (-not $BridgeExe) { throw '启动记录缺少桥程序路径，请指定 -BridgeExe。' }
}
$BridgeExe = (Resolve-Path -LiteralPath $BridgeExe).Path
Import-Module (Join-Path $PSScriptRoot 'lib/ClientAudit.psm1')

function Get-CaptureState([string]$Path) {
    try { [IO.File]::ReadAllText($Path) } catch [IO.IOException] { }
}

function Wait-CaptureState([string]$Path, [int]$Seconds, [string]$Waiting) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $state = Get-CaptureState $Path
        if ($state -and $state -ne $Waiting) { return $state }
        Start-Sleep -Milliseconds 200
    } while ($watch.Elapsed.TotalSeconds -lt $Seconds)
    return 'timeout'
}

function Invoke-Import([string]$Mode, [string]$Body) {
    $reply = Invoke-ClientAuditRequest -SessionId $session -Plane Admin `
        -Path "${importPath}?mode=$Mode" -Body $Body
    if ($reply.Status -ne 200 -or -not $reply.Json -or $reply.Json['ok'] -ne $true) {
        $message = if ($reply.Json -and $reply.Json['error']) { $reply.Json['error']['msg'] }
        if (-not $message) { $message = "HTTP $($reply.Status)" }
        throw "存档导入请求失败（$Mode）：$message"
    }
    return $reply.Json['data']
}

$session = New-ClientAuditSession -LaunchPath $LaunchPath
$importPath = '/admin/v1/players/' + [Uri]::EscapeDataString($Uid) + '/import-save'
$captureDir = $null
$armed = $false
try {
    $overview = Invoke-ClientAuditRequest -SessionId $session -Plane Admin -Path '/admin/v1/overview' -Method GET
    if ($overview.Status -ne 200 -or -not $overview.Json -or $overview.Json['ok'] -ne $true) { throw '无法连接本机私服管理面。' }
    if ($overview.Json['data']['readonly']) { throw '本机管理面处于只读模式。请使用 -EnableSaveImport 启动私服。' }

    $captureDir = [IO.Path]::Combine([IO.Path]::GetTempPath(), 'dtnext-save-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($captureDir)
    $equals = '='
    while ($captureDir.Contains("]$equals]")) { $equals += '=' }
    $luaPath = "[$equals[$captureDir]$equals]"
    $statePath = Join-Path $captureDir 'state'
    try {
        & $BridgeExe --pipe $Pipe lua-eval --chunk official-save-import --code `
            "if DTNEXT_OFFICIAL_SAVE then DTNEXT_OFFICIAL_SAVE:start($luaPath,$TimeoutSeconds) end" 2>$null | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'bridge unavailable' }
        $armed = $true
    } catch { throw '无法接入客户端桥。请确认已启动安装本项目桥的 PC 客户端。' }

    $state = Wait-CaptureState $statePath 8 ''
    if ($state -eq 'login-required') { throw '请切换到官服，停在原生登录界面，再运行此命令。' }
    if ($state -eq 'busy') { throw '客户端已有导入任务，请等待完成或取消后重试。' }
    if ($state -ne 'armed' -and $state -ne 'ready') { throw '客户端无法准备存档同步。请确认已安装本次构建的桥。' }
    if ($state -eq 'armed') {
        Write-Host '请在官服客户端输入账号密码并登录，直到进入大厅。'
        $state = Wait-CaptureState $statePath $TimeoutSeconds 'armed'
    }
    if ($state -ne 'ready') {
        switch ($state) {
            'timeout' { throw '等待官服登录同步超时，请回到登录界面后重试。' }
            'cancelled' { throw '客户端已切换服务器，导入已取消。' }
            'too-large' { throw '官服存档超过 8 MiB 的导入上限。' }
            default { throw '无法从官服同步响应读取完整玩家存档。' }
        }
    }

    $savePath = Join-Path $captureDir 'save.json'
    $body = [IO.File]::ReadAllText($savePath, [Text.UTF8Encoding]::new($false, $true))
    [IO.File]::Delete($savePath)
    $preview = Invoke-Import 'preview' $body
    $mode = if ($preview['existed']) { 'replace' } else { 'create' }
    $action = if ($preview['existed']) { '覆盖已有存档' } else { '创建存档' }
    $nickname = [string]$preview['nickname'] -replace '\p{C}', ''
    $source = [string]$preview['sourceUid'] -replace '\p{C}', ''
    Write-Host "官服 $nickname（UID $source）→ 私服 UID $Uid，$action。"
    if ((Read-Host '输入 IMPORT 确认') -cne 'IMPORT') { Write-Host '已取消导入。'; return }
    $result = Invoke-Import $mode $body
    if (-not $result['applied']) { throw '本机私服未确认导入。' }
    Write-Host "已导入到私服 UID $Uid。切回私服并登录即可加载。"
} finally {
    try {
        if ($armed -and (Get-CaptureState $statePath) -in @('', $null, 'armed')) {
            try {
                & $BridgeExe --pipe $Pipe lua-eval --chunk official-save-cancel --code `
                    "if DTNEXT_OFFICIAL_SAVE then DTNEXT_OFFICIAL_SAVE:cancel($luaPath) end" 2>$null | Out-Null
            } catch { }
        }
        if ($captureDir) {
            foreach ($name in @('save.json', 'state')) { [IO.File]::Delete((Join-Path $captureDir $name)) }
            [IO.Directory]::Delete($captureDir)
        }
    } finally {
        Close-ClientAuditSession -SessionId $session
    }
}
