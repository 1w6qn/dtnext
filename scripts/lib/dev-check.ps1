#requires -Version 7.0
[CmdletBinding()]
param(
    [switch]$Plan,
    [switch]$Offline,
    [Parameter(Position=0, ValueFromRemainingArguments)][string[]]$Target
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location -LiteralPath $repo
. "$PSScriptRoot/tool-catalog.ps1"
$catalog = Get-DtnextToolCatalog
if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }

function Get-ChangedFiles {
    $options = @('-c', ('safe.directory=' + $repo.Replace('\','/')), '-c', 'core.quotepath=false', '-c', 'core.safecrlf=false')
    # 重命名按删除和新增处理，跨包移动时两端都要检查。
    & git @options diff --name-only --no-renames HEAD --
    if ($LASTEXITCODE) { throw '无法读取 Git 差异，请显式指定检查目标。' }
    & git @options ls-files --others --exclude-standard
    if ($LASTEXITCODE) { throw '无法枚举未跟踪文件。' }
}

function Get-WorkspacePackages {
    $metadata = & cargo metadata --offline --no-deps --format-version 1
    if ($LASTEXITCODE) { throw '无法读取 Cargo 工作区。' }
    $members = @{}
    foreach ($item in ($metadata | ConvertFrom-Json).packages) {
        $dir = [IO.Path]::GetRelativePath($repo, (Split-Path -Parent $item.manifest_path))
        $members[$dir.Replace('\','/')] = $item.name
    }
    $members
}

$files = if ($Target) { $Target } else { Get-ChangedFiles }
$sources = @()
$packages = @()
$manifests = @()
$members = $null
$workspace = $gui = $contracts = $qa = $false
foreach ($file in $files) {
    $path = [IO.Path]::GetRelativePath($repo, [IO.Path]::GetFullPath($file, $repo)).Replace('\','/').TrimEnd('/')
    if ($Target -and $path.Contains('/') -and !(Test-Path -LiteralPath $path)) {
        throw "路径不存在「$file」。"
    }
    if ($path -match '\.(md|txt|rst)$') { continue }
    if ($Target -and $catalog.Contains($file)) { $path = $catalog[$file].Package }
    if ($path -match '^contracts(/|$)|^crates/dtnext-contract/src/generated\.rs$|^tools/contract-gen(/|$)|^contract-gen$') {
        $contracts = $true
        if ($path -notmatch '^crates/') { continue }
    }
    if ($path -in 'scripts/client-qa.catalog.json','scripts/lib/ClientQaCoverage.psm1','docs/audit/client-route-index.csv') {
        $qa = $true
        if ($path -notlike '*.psm1') { continue }
    }
    if ($path -match '\.ps(m|d)?1$' -and (Test-Path -LiteralPath $path -PathType Leaf)) {
        $sources += $path
        continue
    }
    if ($path -in 'Cargo.toml','Cargo.lock','.cargo/config.toml','workspace') { $workspace = $true; continue }
    if ($path -match '^tools/dtnext-gpui(/|$)|^dtnext-gpui$') { $gui = $true; continue }
    if (!$Target -and $path -notmatch '^(crates|tools)/[^/]+/') { continue }
    if (!$members) {
        . "$repo/scripts/env.ps1"
        $members = Get-WorkspacePackages
    }
    if ($members.ContainsValue($path)) { $packages += $path; continue }
    if ($path -match '^((crates|tools)/[^/]+)(/|$)') {
        $dir = $Matches[1]
        if ($members[$dir]) { $packages += $members[$dir]; continue }
        if (Test-Path -LiteralPath "$dir/Cargo.toml") { $manifests += "$dir/Cargo.toml"; continue }
    }
    if ($Target) { throw "无法识别检查目标「$file」。请指定 Cargo 包、工具 ID 或源码路径。" }
}

function Invoke-CheckStep([string]$Command, [string[]]$Options) {
    Write-Host "> $(Split-Path -Leaf $Command) $Options"
    if ($Plan) { return }
    & $Command @Options
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}

foreach ($source in ($sources | Sort-Object -Unique)) {
    Write-Host "> PowerShell 语法检查 $source"
    if (!$Plan) {
        $errors = $null
        $null = [Management.Automation.Language.Parser]::ParseFile((Resolve-Path -LiteralPath $source).Path, [ref]$null, [ref]$errors)
        if ($errors) { throw ($errors -join [Environment]::NewLine) }
    }
}
if ($qa) {
    Write-Host '> 校验客户端验收目录'
    if (!$Plan) {
        Import-Module "$PSScriptRoot/ClientQaCoverage.psm1"
        $null = Get-ClientQaPlan
    }
}
if ($contracts) { Invoke-CheckStep "$PSHOME/pwsh" @('-NoProfile','-File','scripts/contract.ps1','-Check') }
if ($workspace -or $packages -or $manifests) {
    if (!$members) { . "$repo/scripts/env.ps1" }
    if ($workspace -or $packages) {
        $options = @('check')
        if ($workspace) { $options += '--workspace' }
        else { foreach ($name in ($packages | Sort-Object -Unique)) { $options += @('-p', $name) } }
        foreach ($spec in $catalog.Values) {
            if ($spec.Features -and ($workspace -or $spec.Package -in $packages)) {
                foreach ($feature in $spec.Features) { $options += @('--features', "$($spec.Package)/$feature") }
            }
        }
        Invoke-CheckStep cargo $options
    }
    foreach ($manifest in ($manifests | Sort-Object -Unique)) {
        Invoke-CheckStep cargo @('check','--manifest-path',$manifest)
    }
}
if ($gui) { Invoke-CheckStep "$PSHOME/pwsh" @('-NoProfile','-File','scripts/start-gpui.ps1','-Check') }
if (!($sources -or $qa -or $contracts -or $workspace -or $packages -or $manifests -or $gui)) {
    Write-Host '没有匹配的检查项。'
}
