#requires -Version 7.0
[CmdletBinding()]
param([switch]$Plan)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$archive = Join-Path $repo 'docs/archive'
$guide = Join-Path $repo 'README.md'
$marker = '<!-- dtnext:archived -->'
$updated = 0
# A date is not an archival decision. Only files explicitly put in the
# archive are marked. Never follow nested junctions, hidden trees or links.
$dirs = [Collections.Generic.Stack[string]]::new()
if ([IO.Directory]::Exists($archive)) {
    foreach ($dir in @((Join-Path $repo 'docs'),$archive)) {
        if ([IO.File]::GetAttributes($dir) -band [IO.FileAttributes]::ReparsePoint) { throw '文档目录不能是链接。' }
    }
    $dirs.Push($archive)
}
while ($dirs.Count) {
    foreach ($item in Get-ChildItem -LiteralPath $dirs.Pop()) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
        if ($item.PSIsContainer) { $dirs.Push($item.FullName); continue }
        if ($item.Extension -ine '.md') { continue }
        $text = [IO.File]::ReadAllText($item.FullName, [Text.UTF8Encoding]::new($false,$true))
        $link = [IO.Path]::GetRelativePath($item.DirectoryName, $guide).Replace('\','/')
        $body = $text -replace '(?s)\A<!-- dtnext:archived -->\r?\n> [^\r\n]*\r?\n\r?\n',''
        $newline = if ($text.Contains([string][char]13+[char]10)) { [Environment]::NewLine } else { [string][char]10 }
        $new = $marker+$newline+"> **已归档** · 本页仅供历史查证，请以[现行使用说明]($link)为准。"+$newline+$newline+$body
        if ($new -ceq $text) { continue }
        $updated++
        [IO.Path]::GetRelativePath($repo,$item.FullName)
        if (-not $Plan) {
            $temp = Join-Path $item.DirectoryName ([guid]::NewGuid().ToString('N') + '.pending')
            [IO.File]::WriteAllText($temp,$new,[Text.UTF8Encoding]::new($false))
            [IO.File]::Move($temp,$item.FullName,$true)
        }
    }
}
if ($Plan) { "待标记归档：$updated" } else { "已标记归档：$updated" }
