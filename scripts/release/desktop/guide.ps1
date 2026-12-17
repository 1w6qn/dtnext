# Build the offline guide from the same Git revision as the executable.
function Export-DesktopGuide([string]$Stage,[switch]$ManagementOnly) {
    $source = Join-Path $Stage 'README.md'
    $readme = [IO.File]::ReadAllText($source)
    $sections = [regex]::Matches($readme,'(?s)<!-- desktop:start -->(.*?)<!-- desktop:end -->')
    if ($sections.Count -ne 1) { throw 'README.md 缺少唯一的桌面使用说明。' }
    $body = $sections[0].Groups[1].Value.Trim().Replace('**','') -replace '(?m)^## ', ''
    $title = if ($ManagementOnly) {
        $body = $body -replace '(?m)^- 开始游戏：.*\r?\n',''
        'DoctorateNext · 本机管理版（不支持启动游戏）'
    } else { 'DoctorateNext · Windows 桌面完整版' }
    [IO.File]::WriteAllText((Join-Path $Stage 'README.txt'),$title+[Environment]::NewLine+[Environment]::NewLine+$body+[Environment]::NewLine)
    [IO.File]::Delete($source)
}
