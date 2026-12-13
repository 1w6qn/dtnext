# 仅处理本地离线数据，永不解释输入中的命令、路径、属性名或脚本。
function Get-Digest([string]$Text) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text)))
}

function Get-LocalPath([string]$Path) {
    if ($Path -notmatch '\A[Dd]:[\\/][^:*?"<>|]+\z') { throw '必须使用 D 盘绝对路径。' }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\','/')
    if ($full.Length -lt 4) { throw '路径无效。' }
    for ($p = $full; $p; $p = [IO.Path]::GetDirectoryName($p)) {
        try { $attributes = [IO.File]::GetAttributes($p) }
        catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] { continue }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw '不接受重解析点。' }
    }
    $full
}

function Read-Data([string]$Path) {
    try {
        $raw = [IO.File]::ReadAllText((Get-LocalPath $Path), [Text.UTF8Encoding]::new($false,$true))
        $data = ConvertFrom-Json -InputObject $raw -AsHashtable -DateKind String -NoEnumerate -ErrorAction Stop
        if ($data -isnot [Collections.IDictionary]) { throw }
        return $data
    } catch { throw '无法读取本地 JSON 对象。不要把原始日志、凭据或个人信息传入本工具。' }
}

function Write-Atomic([string]$Path, [string]$Body, [switch]$Replace) {
    $tmp = "$Path.$([guid]::NewGuid().ToString('N')).part"
    $stream = [IO.File]::Open($tmp, 'CreateNew', 'Write', 'None')
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($Body)
        $stream.Write($bytes,0,$bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
    [IO.File]::Move($tmp,$Path,$Replace.IsPresent)
}

function Convert-JsonLine($Data) {
    ConvertTo-Json -InputObject $Data -Depth 50 -Compress -WarningAction Stop
}

# 单写者。一个不可变事件就是一次提交；head 只是高水位，断电最多落后一条。
function Read-Ledger($Dir) {
    $events = [Collections.Generic.List[object]]::new()
    $manifest = [Collections.Generic.List[string]]::new()
    $previous = '0' * 64
    $files = @([IO.Directory]::GetFiles($Dir, '*.event') | Sort-Object)
    $head = Join-Path $Dir 'head'
    $watermark = if ([IO.File]::Exists($head)) { [IO.File]::ReadAllText((Get-LocalPath $head)) } else { '' }
    foreach ($path in $files) {
        $line = [IO.File]::ReadAllText((Get-LocalPath $path),[Text.UTF8Encoding]::new($false,$true))
        $digest = Get-Digest $line
        $name = '{0:D8}.{1}.event' -f ($events.Count+1),$digest
        if ([IO.Path]::GetFileName($path) -cne $name) { throw '事件编号或 SHA256 不匹配。' }
        $item = ConvertFrom-Json -InputObject $line -AsHashtable -DateKind String
        if ($item.prev -cne $previous -or $item.seq -ne ($events.Count+1)) { throw '事件链断裂。' }
        $manifest.Add($name)
        $events.Add($item)
        $previous = $digest
    }
    $n = $events.Count
    if ($n -eq 0) { throw '缺少初始事件。' }
    if ($watermark -cne $manifest[-1]) {
        if (($n -gt 1 -and $watermark -cne $manifest[$n-2]) -or ($n -eq 1 -and $watermark)) {
            throw '提交水位与事件链不符；停止采纳此轮证据。'
        }
        # 可恢复最后一次原子重命名已完成、水位尚未发布的异常退出。
        Write-Atomic $head $manifest[-1] -Replace
    }
    [pscustomobject]@{ dir=$Dir; events=$events; manifest=$manifest; prev=$previous }
}

function Add-Entry([string]$Kind, $Data) {
    $n = $ledger.events.Count+1
    $entry = [ordered]@{ seq=$n; prev=$ledger.prev; utc=[datetime]::UtcNow.ToString('o'); kind=$Kind; data=$Data }
    $line = Convert-JsonLine $entry
    $digest = Get-Digest $line
    $name = '{0:D8}.{1}.event' -f $n,$digest
    Write-Atomic (Join-Path $ledger.dir $name) $line
    Write-Atomic (Join-Path $ledger.dir 'head') $name -Replace
    $ledger.events.Add($entry)
    $ledger.manifest.Add($name)
    $ledger.prev = $digest
    [pscustomobject]@{ seq=$n; event=$name; action=$Kind; attemptId=$Data['attemptId']; result=$Data['result'] }
}

function Convert-Facts($Values) {
    if ($Values -isnot [array] -or !$Values.Count) { throw '事实须为非空数组。' }
    foreach ($value in $Values) {
        if ($value -is [bool]) { $value }
        elseif ($value -is [long] -or $value -is [int]) { $value }
        elseif ($value -is [string] -and ![string]::IsNullOrWhiteSpace($value)) { Get-Digest $value }
        else { throw '事实只允许布尔、整数或非空符号。' }
    }
}

function Test-Number($Number) {
    ($Number -is [long] -or $Number -is [int] -or $Number -is [uint64]) -and $Number -ge 0
}

function New-Spec($Case, $Data) {
    $seen = @{}
    $mapped = @{}
    if ($Data.steps -isnot [array] -or !$Data.steps.Count) { throw '必须事先列出步骤。' }
    $steps = @(foreach ($row in $Data.steps) {
        if ($row.routes -isnot [array] -or $row.assertions -isnot [array] -or !$row.assertions.Count) {
            throw '步骤缺少路由数组或断言下标。'
        }
        foreach ($route in $row.routes) {
            if ($route -isnot [string] -or $route -cnotin $Case.routes) { throw '非用例路由。' }
            if (!$mapped[$route] -and $Case.routes[$mapped.Count] -cne $route) { throw '步骤路由必须符合目录顺序。' }
            $mapped[$route] = $true
        }
        $localIndices=@{}
        foreach ($i in $row.assertions) {
            if (!(Test-Number $i) -or $i -ge $Case.assertions.Count) { throw '断言下标越界。' }
            if ($localIndices[$i]) { throw '步骤内不得重复断言。' }
            $localIndices[$i]=$true
            $seen[$i] = $true
        }
        $step = [ordered]@{ routes=$row.routes; assertions=$row.assertions }
        foreach ($side in 'business','ui') {
            $check = $row[$side]
            $allowed = if ($side -eq 'business') { 'package','official','prts','reference' } else { 'client','official','reference' }
            if ($check.source -isnot [string] -or $check.source -cnotin $allowed -or
                $check.ref -isnot [string] -or [string]::IsNullOrWhiteSpace($check.ref)) {
                throw '缺少独立预期来源或可定位的来源编号。'
            }
            $step[$side] = [ordered]@{
                source=$check.source; refSha256=Get-Digest $check.ref; expected=@(Convert-Facts $check.expected)
            }
        }
        if ($step.business.expected.Count+$step.ui.expected.Count -lt $row.assertions.Count) { throw '每条断言至少对应一项可比事实。' }
        $step
    })
    if ($seen.Count -ne $Case.assertions.Count -or @($Case.routes | Where-Object { !$mapped[$_] }).Count) {
        throw '请覆盖本分支的全部断言和路由。'
    }
    [ordered]@{ steps=$steps; specSha256=Get-Digest (Convert-JsonLine $steps) }
}
