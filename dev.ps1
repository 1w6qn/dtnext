#requires -Version 7.0
$ErrorActionPreference = 'Stop'

function Show-DevHelp {
    . "$PSScriptRoot/scripts/lib/tool-catalog.ps1"
    $catalog = Get-DtnextToolCatalog
    $tools = $catalog.Keys.Where({ $catalog[$_].WindowsPath -like '*.exe' })
    @"
DoctorateNext · PowerShell 7
  ./dev.ps1 check [-Plan] [-Offline] [目标 ...]   按本地改动或指定包、文件选择检查
  ./dev.ps1 run [-Plan] [工具] [参数 ...]        启动服务或工具，默认 server
  ./dev.ps1 build [-ServerOnly] [-Release]       构建工作区，另支持 -Production、-Offline
  ./dev.ps1 contract [-Check|-Report|-RouteIndex] 不带参数时重新生成契约
  ./dev.ps1 docs [-Plan]                       给 docs/archive 中的旧手册标注现行入口
  ./dev.ps1 qa [用例 ID、分组或路由]             查看手工验收步骤及前置用例（7.2+）

-Plan 只预览命令，不构建或启动目标程序。路径以仓库根目录为准。
check 示例  ./dev.ps1 check -Plan
            ./dev.ps1 check dtnext-rules server contracts
run 工具    $($tools -join ', '), client
            ./dev.ps1 run server --config config/dtnext.local.toml
            ./dev.ps1 run data-package --help
qa 示例     ./dev.ps1 qa /mail/receiveAllMail
"@
}

function Show-ClientCases([string]$Query) {
    Import-Module "$PSScriptRoot/scripts/lib/ClientQaCoverage.psm1" -Scope Local
    $cases = (Get-ClientQaPlan).cases
    if (!$Query) {
        $cases | Format-Table priority, group, id, title -AutoSize
        return
    }
    $selected = @{}
    # 目录保证依赖在前。逆序补齐间接依赖，再按原顺序展示一次。
    for ($i = $cases.Count - 1; $i -ge 0; $i--) {
        $case = $cases[$i]
        if ($selected[$case.id] -or $Query -in @($case.id, $case.group) -or
            $case.routes.Where({ $_ -ceq $Query -or ($_.Split(' ')[1] -ceq $Query) })) {
            $selected[$case.id] = $true
            foreach ($id in $case.dependsOn) { $selected[$id] = $true }
        }
    }
    if (!$selected.Count) { throw "没有匹配「$Query」的手工用例。运行 ./dev.ps1 qa 查看目录。" }
    foreach ($case in $cases.Where({ $selected[$_.id] })) {
        "[$($case.priority)] $($case.id) · $($case.title) · $($case.branch)"
        "  路由  $($case.routes -join '，')"
        "  准备  $($case.precondition)"
        for ($i = 0; $i -lt $case.steps.Count; $i++) { "  $($i + 1). $($case.steps[$i])" }
        foreach ($assertion in $case.assertions) { "  核对  $assertion" }
        ''
    }
}

# 只认完整的 -Plan，避免 PowerShell 把工具的 -p、-t 等短参数绑定到入口。
$plan = $args -contains '-Plan'
$tokens = @($args.Where({ $_ -ne '-Plan' }))
$task = if ($tokens.Count) { $tokens[0] } else { 'help' }
$forward = @($tokens | Select-Object -Skip 1)
switch ($task) {
    'build'    { $entry = 'build.ps1' }
    'contract' { $entry = 'contract.ps1' }
    'check'    { $entry = 'lib/dev-check.ps1' }
    'docs'     { $entry = 'lib/dev-docs.ps1' }
    'run' {
        $tool = $forward[0]
        if ($tool -in 'gui', 'client') {
            $forward = @($forward | Select-Object -Skip 1)
            $entry = if ($tool -eq 'gui') { 'start-gpui.ps1' } else { 'start-client.ps1' }
        } else {
            $entry = 'lib/dev-run.ps1'
        }
    }
    'qa' {
        if ($forward.Count -gt 1) { throw '请提供一个用例 ID、分组或路由。' }
        Show-ClientCases $forward[0]
        exit 0
    }
    { $_ -in 'help', '-h', '--help' } { Show-DevHelp; exit 0 }
    default { throw "未知任务「$task」。运行 ./dev.ps1 help 查看用法。" }
}
if ($plan) {
    if ($entry -like 'lib/dev-*') { $forward = @('-Plan') + $forward }
    else {
        $display = foreach ($value in $forward) {
            if ($value -match '\s') { "'$($value.Replace("'","''"))'" } else { $value }
        }
        "pwsh -NoProfile -File scripts/$entry $display"
        exit 0
    }
}
# 子进程隔离 Rust 工具链和启动脚本设置的环境变量。
Push-Location -LiteralPath $PSScriptRoot
$previousConsoleEncoding = $null
try {
    if (!$plan -and $task -eq 'run' -and $tool -eq 'base-plan') {
        # Rust emits UTF-8 JSON. Decode child stdout with the same encoding
        # even in a legacy Windows console, then restore the caller's setting.
        $previousConsoleEncoding = [Console]::OutputEncoding
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    }
    & "$PSHOME/pwsh" -NoProfile -File "$PSScriptRoot/scripts/$entry" @forward
    exit $LASTEXITCODE
} finally {
    if ($previousConsoleEncoding) {
        [Console]::OutputEncoding = $previousConsoleEncoding
    }
    Pop-Location
}
