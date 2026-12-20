#Requires -Version 7.5
<#
.SYNOPSIS
手工验收用三种小档。只读项目模板、本地发布元数据和排班工具生成的合成名单。
不启动程序或服务，不连接游戏，不接收玩家导出，不向运行目录写数据。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][string]$ReleaseDirectory,
    [Parameter(Mandatory)][string]$Roster,
    [switch]$Verify
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot/lib/qa-input.ps1"

function Read-SmallFile([string]$Path, [long]$Limit) {
    $path = Get-LocalPath $Path
    $file = Get-Item -LiteralPath $path -Force
    if ($file.PSIsContainer -or $file.Length -lt 1 -or $file.Length -gt $Limit) { throw '文件类型或大小不符。' }
    return [IO.File]::ReadAllText($path, [Text.UTF8Encoding]::new($false, $true))
}
function Read-Object([string]$Text) {
    $obj = ConvertFrom-Json -InputObject $Text -AsHashtable -DateKind String -NoEnumerate
    if ($obj -isnot [Collections.IDictionary]) { throw '需要一个 JSON 对象。' }
    return $obj
}
function Get-Sha([string]$Path) {
    (Get-FileHash -LiteralPath (Get-LocalPath $Path) -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Get-TextSha([string]$Text) {
    (Get-Digest $Text).ToLowerInvariant()
}
function New-Import([string]$Template) {
    $save = Read-Object $Template
    # 初始内存模板没有关卡分区。只补导入入口要求的空容器和本地槽身份。
    $save.status.uid = '1'
    if (!$save.Contains('dungeon')) { $save.dungeon = [ordered]@{ stages = [ordered]@{} } }
    return $save
}

$root = Get-LocalPath $Root
if ($Verify) {
    if (![IO.Directory]::Exists($root)) { throw '校验目录不存在。' }
} elseif ([IO.Path]::Exists($root)) { throw '只允许生成到新的隔离目录，已有目录请使用 -Verify。' }
$releaseDir = Get-LocalPath $ReleaseDirectory
$releaseFile = Join-Path $releaseDir 'release.json'
$release = Read-Object (Read-SmallFile $releaseFile 4MB)
$releaseId = Get-Sha $releaseFile
if ($releaseId -cne [IO.Path]::GetFileName($releaseDir) -or $release.format_version -ne 1 -or
    $release.package -cnotmatch '\Apkg/([0-9a-f]{64})\z') { throw '需要以 release.json 的实际 SHA256 命名的本地发布目录。' }
$contentHash = $release.package.Substring(4)
$manifestKey = $release.package + '/manifest.json'
$packageFile = Join-Path $releaseDir $manifestKey
$package = Read-Object (Read-SmallFile $packageFile 4MB)
$packageSha = Get-Sha $packageFile
if ($release.files[$manifestKey] -cne $packageSha -or $package.content_hash -cne $contentHash) {
    throw '发布与内容包清单不匹配。'
}
$rosterText = Read-SmallFile $Roster 4MB
$sample = Read-Object $rosterText
if (!$sample.Contains('dtnextSample') -or $sample.dtnextSample.kind -cne 'all_possessable_operators' -or
    $sample.dtnextSample.contentHash -cne $contentHash -or $sample.dtnextSample.phaseCap -ne 1 -or
    $sample.troop.chars.Count -ne $sample.dtnextSample.operators -or $sample.troop.chars.Count -lt 12) {
    throw '请用同一内容包生成 --sample-all-operators --sample-phase-cap 1 名单，不能使用玩家存档。'
}
$stateSource = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../crates/dtnext-state/src/lib.rs'))
$source = (Read-SmallFile $stateSource 1MB).Replace([string][char]13, '')
$current = [regex]::Match($source, '(?s)const MINIMAL_SAVE: &str = r#"(.*?)"#;').Groups[1].Value
if (!$current) { throw '找不到现行建档模板。' }

$normal = New-Import $current
$missing = New-Import $current
$missing.status.nickName = 'QA-缺包'
$mid = New-Import $current
$mid.status.nickName = 'QA-中期'
$mid.status.level = 40
$mid.status.gold = 120000
$mid.status.lastRefreshTs = $mid.status.currentTs
$mid.inventory['2001'] = 30
$mid.inventory['30011'] = 24
$mid.dexNav = [ordered]@{ character = [ordered]@{} }
$mid.troop.curCharInstId = 13
for ($i = 1; $i -le 12; $i++) {
    $key = [string]$i
    $row = $sample.troop.chars[$key]
    $id = $row.charId
    if ($id -cnotmatch '\Achar_[a-zA-Z0-9_]{1,80}\z' -or $row.instId -ne $i -or
        $row.evolvePhase -notin 0,1 -or $row.level -lt 1 -or $mid.dexNav.character.Contains($id)) {
        throw "合成名单第 $i 项无效。"
    }
    $mid.troop.chars[$key] = [ordered]@{
        instId=$i; charId=$id; evolvePhase=[int]$row.evolvePhase; level=[Math]::Min(40, [int]$row.level)
        exp=0; favorPoint=0; potentialRank=0; mainSkillLvl=1; gainTime=$mid.status.currentTs
        defaultSkillIndex=0; skills=@(); equip=[ordered]@{}; currentEquip=$null
    }
    $mid.dexNav.character[$id] = [ordered]@{charInstId=$i; count=1}
    if ($i -le 6) {
        $mid.troop.squads['0'].slots[$i-1] = [ordered]@{charInstId=$i; skillIndex=0; currentEquip=$null}
    }
}
$mid.status.secretary = $mid.troop.chars['1'].charId
$mid.status.secretarySkinId = $mid.status.secretary + '#1'

$files = [ordered]@{
    'normal.json' = Convert-JsonLine $normal
    'midgame.json' = Convert-JsonLine $mid
    'missing-resource.json' = Convert-JsonLine $missing
    'missing-resources/current.json' = Convert-JsonLine ([ordered]@{release=$releaseId})
}
$entries = [ordered]@{}
foreach ($item in $files.GetEnumerator()) {
    $entries[$item.Key] = [ordered]@{sha256=Get-TextSha $item.Value; bytes=[Text.Encoding]::UTF8.GetByteCount($item.Value)}
}
$meta = [ordered]@{
    schema=1; kind='manual-save-fixtures'
    generatorSha256=Get-TextSha ((Read-SmallFile $PSCommandPath 1MB).Replace([string][char]13, ''))
    currentSeedSha256=Get-TextSha $current
    importAdaptation=@('status.uid','dungeon.stages')
    sampleArgs=@('--sample-all-operators','--sample-phase-cap','1'); sampleSha256=Get-TextSha $rosterText.Trim()
    release=$releaseId; resVersion=$release.res_version; clientVersion=$release.client_version
    contentHash=$contentHash; packageManifestSha256=$packageSha
    absentRelease="missing-resources/releases/$releaseId"; files=$entries
}
$files['manifest.json'] = Convert-JsonLine $meta
if (!$Verify) {
    $null = New-Item -ItemType Directory -Path $root -ErrorAction Stop
    $null = New-Item -ItemType Directory -Path (Join-Path $root 'missing-resources') -ErrorAction Stop
    foreach ($item in $files.GetEnumerator()) {
        Write-Atomic (Get-LocalPath (Join-Path $root $item.Key)) $item.Value
    }
}
# 从同一份输入独立重建预期字节；不使用待校验目录里的路径或摘要作为信任根。
foreach ($item in $files.GetEnumerator()) {
    if ((Get-Sha (Join-Path $root $item.Key)) -cne (Get-TextSha $item.Value)) { throw "哈希不匹配：$($item.Key)" }
}
if ([IO.Path]::Exists((Get-LocalPath (Join-Path $root $meta.absentRelease)))) {
    throw '缺包演示目录已装入目标发布，不能当成缺资源初态。'
}
[pscustomobject]@{
    mode=($Verify ? 'verified' : 'created'); root=$root; saves=3
    manifestSha256=Get-TextSha $files['manifest.json']; files=$entries
}
