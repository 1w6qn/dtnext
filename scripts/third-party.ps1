#requires -Version 7.0
. "$PSScriptRoot/env.ps1"

$packages = @{}
$targets = [ordered]@{
    'x86_64-pc-windows-gnu' = 'Windows'
    'x86_64-unknown-linux-gnu' = 'Linux'
    'x86_64-pc-windows-msvc' = 'GPUI'
}
foreach ($target in $targets.Keys) {
    $label = $targets[$target]
    $manifest = if ($label -eq 'GPUI') { 'tools/dtnext-gpui/Cargo.toml' } else { 'Cargo.toml' }
    $json = cargo metadata --locked --format-version 1 --manifest-path "$proj/$manifest" --filter-platform $target
    if ($LASTEXITCODE) { throw "无法读取 $target 依赖" }
    $metadata = $json | ConvertFrom-Json -AsHashtable
    foreach ($pkg in $metadata.packages) {
        if (!$pkg.source -and $pkg.name -ne 'proc-macro-error2') { continue }
        $key = "$($pkg.name)/$($pkg.version)"
        if (!$pkg.license) { throw "缺少许可声明 $key" }
        if (!$packages.ContainsKey($key)) {
            $packages[$key] = @{ License = $pkg.license; Targets = @() }
        }
        $packages[$key].Targets += $label
    }
}

$lines = @(
    '# 第三方组件与许可'
    ''
    '本表按两个 Cargo.lock 和默认功能列出 x86_64 依赖，包含间接依赖、构建工具和开发依赖。Windows 与 Linux 指主工作区的 GNU 目标，GPUI 指桌面端的 Windows MSVC 目标。单个发行包只使用其中一部分。'
    ''
    '组件链接指向对应版本的 crates.io 页面。许可表达式沿用上游声明，版权和许可全文见各版本源码。GPUI 使用本地修补的 proc-macro-error2 2.0.1，将 proc_macro 公开以修复重导出兼容性问题。桌面包附带补丁说明及 MIT、Apache-2.0 许可原文。'
    ''
    '更新依赖后在仓库根目录运行 `pwsh -NoProfile -File scripts/third-party.ps1` 重新生成。'
    ''
    '| 组件与版本 | 上游许可 | 目标 |'
    '| --- | --- | --- |'
    foreach ($key in ($packages.Keys | Sort-Object -Culture en-US)) {
        $entry = $packages[$key]
        '| [{0}](https://crates.io/crates/{1}) | `{2}` | {3} |' -f $key.Replace('/', ' '), $key, $entry.License, ($entry.Targets -join '、')
    }
)
[IO.File]::WriteAllLines("$proj/THIRD_PARTY.md", [string[]]$lines)
