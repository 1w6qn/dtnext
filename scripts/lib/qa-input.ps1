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

function Test-Number($Number) {
    ($Number -is [long] -or $Number -is [int] -or $Number -is [uint64]) -and $Number -ge 0
}
