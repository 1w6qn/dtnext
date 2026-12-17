# 观察器只接受本机隔离服务已启动的、已完成同步的客户端。不提交游戏动作或原生请求。
function Get-NativeContext($Path) {
    if (!$Authorized) { throw '须显式授权本次隔离观察。' }
    $launch = Read-Data $Path
    if ($launch.gameUrl -notmatch '\Ahttp://127\.0\.0\.1:[1-9]\d{0,4}\z' -or
        $launch.authMode -notin 'dev','single' -or !$launch.gamePid -or !$launch.serverPid) { throw '启动状态不符。' }
    $work = Get-LocalPath $launch.workDir
    $cli = Get-LocalPath $launch.bridgeExe
    $exe = Get-LocalPath $launch.gameExe
    $server = Get-LocalPath $launch.serverExe
    if ($cli -notmatch '\\il2cpp-bridge\.([a-f0-9]{12})\.exe\z' -or
        [IO.Path]::GetDirectoryName($cli) -ne (Join-Path $work 'bin') -or
        [IO.Path]::GetFileName($exe) -ine 'Arknights.exe') { throw '不是 start-client-service 固定构建。' }
    $cliSha = (Get-FileHash -LiteralPath $cli).Hash
    if (!$cliSha.StartsWith($Matches[1],[StringComparison]::OrdinalIgnoreCase)) { throw '桥摘要不符。' }
    $game = Get-Process -Id $launch.gamePid
    $service = Get-Process -Id $launch.serverPid
    try {
        if ($game.Path -ne $exe -or $service.Path -ne $server -or
            $service.StartTime.ToUniversalTime().Ticks -ne $launch.serverStartUtcTicks -or
            (Get-FileHash -LiteralPath $server).Hash -ne $launch.serverSha256) { throw '进程不符。' }
        $ports = @(Get-NetTCPConnection -State Listen -LocalPort ([uri]$launch.gameUrl).Port)
        if (!$ports.Count -or @($ports | Where-Object { $_.OwningProcess -ne $service.Id -or $_.LocalAddress -ne '127.0.0.1' }).Count) {
            throw '本机监听归属不符。'
        }
        $id = [ordered]@{
            pid=$game.Id; start=$game.StartTime.ToUniversalTime().Ticks; gameSha256=(Get-FileHash -LiteralPath $exe).Hash
            server=$service.Id; serverStart=$service.StartTime.ToUniversalTime().Ticks
            serverSha256=[string]$launch.serverSha256; bridgeSha256=$cliSha
            origin=[string]$launch.gameUrl; configSha256=(Get-FileHash -LiteralPath (Get-LocalPath $launch.configPath)).Hash
        }
        [pscustomobject]@{ identity=$id; cli=$cli }
    } finally { $game.Dispose(); $service.Dispose() }
}

function Read-BridgeIdentity($Session) {
    $plugins = Invoke-ClientAuditAutomation -BridgeExe $Session.cli -Command plugin_list
    if ($plugins['state'] -ne 'completed' -or $plugins.result.metrics.pid -ne $Session.identity.pid) { throw '进程不符。' }
    foreach ($id in 'network-monitor','unity-log') {
        $plugin = @($plugins.result.runtime | Where-Object { $_.id -eq $id })
        if ($plugin.Count -ne 1 -or !$plugin[0].enabled -or !$plugin[0].installed -or $plugin[0]['error']) {
            throw '观察插件不可用。'
        }
        $cfg = $plugin[0].config
        if ($id -eq 'network-monitor' -and ($cfg['captureBodies'] -or $cfg['fullHttpBodies'] -or $cfg['captureTcpPayloads'])) {
            throw '请先关闭正文采集。'
        }
    }
    $state = Invoke-ClientAuditAutomation -BridgeExe $Session.cli -Command game_state
    $local = $state.result.localService
    if ($state.state -ne 'completed' -or !$local.enabled -or !$local.synced -or $local.remote -or
        $local.endpoint -ne $Session.identity.origin) { throw '本机隔离服务尚未同步。' }
    [ordered]@{ dropped=$plugins.result.metrics.dropped; sceneSha256=Get-Digest $state.result.scene.name }
}

function Get-Window($Arm, $Data) {
    if ($context.mode -eq 'fixture') {
        $f = $Data['fixture']
        foreach ($key in 'pid','start','net','unity') {
            if (!(Test-Number $f[$key])) { throw '无效合成游标。' }
        }
        $window = [ordered]@{ pid=$f.pid; start=$f.start; net=$f.net; unity=$f.unity }
        if (!$window.pid -or !$window.start) { throw '缺少合成进程标识。' }
        if (!$Arm) { return $window }
        if ($f.routes -isnot [array] -or $f.errors -isnot [array] -or $f.truncated -isnot [bool] -or
            !(Test-Number $f.dropped) -or !(Test-Number $f.stackCount)) { throw '缺少合成观测。' }
        $routes = $f.routes
        $errors = $f.errors
        $window.dropped = $f.dropped
        $window.truncated = $f.truncated
        $window.stackCount = $f.stackCount
        $window.enabled = $f['enabled'] -ne $false
    } else {
        if ($Data.Contains('fixture')) { throw '实机不接受外部游标。' }
        $session = Get-NativeContext $LaunchPath
        if ((Convert-JsonLine $session.identity) -cne (Convert-JsonLine $context.native)) { throw '进程或构建改变。' }
        $before = Read-BridgeIdentity $session
        $argsBatch = @{ BridgeExe=$session.cli; Origin=$context.native.origin }
        if ($Arm) { $argsBatch.Cursor=$Arm.cursor }
        $batch = Get-ClientAuditBatch @argsBatch
        $after = Read-BridgeIdentity $session
        $window = [ordered]@{
            pid=$session.identity.pid; start=$session.identity.start; cursor=$batch.cursor
            net=$batch.cursor.networkSeq; unity=$batch.cursor.unitySeq; callbacks=$after.dropped
            sceneSha256=$after.sceneSha256; enabled=$batch.network.enabled
        }
        if (!$Arm) {
            if (!$window.enabled -or $before.dropped -ne $after.dropped) { throw '采集基线不完整。' }
            return $window
        }
        $window.dropped = $batch.network.dropped + $batch.unity.dropped
        $window.truncated = ($batch.network.possiblyTruncated -or $batch.unity.possiblyTruncated -or
            $batch.unity.possibleTextTruncationCount -gt 0 -or $after.dropped -ne $Arm.callbacks)
        $window.stackCount = $batch.unity.stackCount
        $window.networkCount = $batch.network.observedCount
        $window.unityCount = $batch.unity.eventCount
        $routes = @(foreach ($r in $batch.network.routes) {
            @{ route=$r.method+' '+$r.path; status=$r.status; seq=$r.seq; state=$r.state }
        })
        $errors = $batch.unity.errors
    }
    $window.invalid = 0
    $window.routes = @(foreach ($r in $routes) {
        if ($r -isnot [Collections.IDictionary] -or !(Test-Number $r['seq']) -or
            ($null -ne $r['status'] -and !(Test-Number $r.status)) -or
            $r['route'] -isnot [string] -or $r['state'] -isnot [string]) { $window.invalid++; continue }
        $key = $r.route
        if (!$inventory.ContainsKey($key)) { $key = Get-Digest $key }
        $state = if ($r.state -cin 'pending','complete','error','timeout','cancelled') { $r.state } else { 'unknown' }
        [ordered]@{ route=$key; state=$state; status=$r['status']; seq=$r.seq }
    })
    $window.errors = @(foreach ($err in $errors) {
        if (!$err -or !$err.PSObject.Properties['seq'] -and $err -isnot [Collections.IDictionary]) { $window.invalid++; continue }
        if ($err -is [Collections.IDictionary] -and (!$err.Contains('seq') -or !$err.Contains('fingerprint'))) { $window.invalid++; continue }
        if (!(Test-Number $err.seq) -or $err.fingerprint -isnot [string] -or $err.fingerprint -notmatch '\A[0-9a-f]{64}\z') {
            $window.invalid++; continue
        }
        [ordered]@{ seq=$err.seq; fingerprint=$err.fingerprint.ToUpperInvariant() }
    })
    $window
}

function Compare-Window($Base, $Window, $Expected, $Record) {
    $got = @{}
    $wanted = @{}
    foreach ($route in $Expected) { $wanted[$route]++ }
    if (!$Base -or !$Window) { 'capture.missing'; return }
    $same = $Window.pid -eq $Base.pid -and $Window.start -eq $Base.start
    if (!$same) { 'capture.process' }
    if ($Window.invalid) { 'capture.invalid-event' }
    if (!$Window.enabled) { 'capture.disabled' }
    if ($Window.net -lt $Base.net -or $Window.unity -lt $Base.unity) { 'capture.reset' }
    if ($Window.truncated -or $Window.dropped) { 'capture.incomplete' }
    if ($Window.stackCount -and !$Window.errors.Count) { 'capture.stack-only' }
    foreach ($err in $Window.errors) {
        if ($err.seq -le $Base.unity -or $err.seq -gt $Window.unity) { 'capture.invalid-unity-seq' }
        'unity.'+$err.fingerprint
    }
    $seqs = @{}
    $ordered=@()
    foreach ($r in ($Window.routes | Sort-Object { $_.seq })) {
        if (!$same -or $r.seq -le $Base.net -or $r.seq -gt $Window.net -or $seqs.ContainsKey($r.seq)) {
            'capture.stale-route'
            continue
        }
        $seqs[$r.seq]=$true
        if ($inventory.ContainsKey($r.route)) {
            $Record.routes += $r.route
        } else {
            $Record.unknownRouteHashes += $r.route
            'network.unknown.'+$r.route
        }
        if ($r.state -eq 'complete' -and $inventory.ContainsKey($r.route) -and $r.status -eq $inventory[$r.route]) {
            $got[$r.route]++
            $ordered += $r.route
            if (!$wanted[$r.route]) { 'network.unexpected.'+$r.route }
        } elseif ($r.state -in 'pending','unknown') {
            'capture.'+$r.state+'.'+$r.route
        } elseif ($inventory.ContainsKey($r.route)) {
            'network.status.'+$r.route+'.'+$r.state+'.'+$r.status
        }
    }
    if ($ordered.Count -eq $Expected.Count -and ($ordered -join '|') -cne ($Expected -join '|')) { 'network.order' }
    foreach ($route in $wanted.Keys) {
        if (!$got[$route]) { 'capture.missing.'+$route }
        elseif ($got[$route] -ne $wanted[$route]) { 'network.count.'+$route }
    }
}
