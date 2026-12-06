#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('list','archive','activate','default','resolve','stamp')][string]$Action,
    [ValidateSet('server','data-package','base-plan','battle-solver','bridge-cli','bridge-dll','gui')][string]$Component,
    [ValidatePattern('^[a-f0-9]{64}$')][string]$BuildId,
    [ValidatePattern('^(?:[a-f0-9]{64}|none)$')][string]$ExpectedActiveId,
    [string]$Artifact,
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?$')][string]$Version,
    [ValidatePattern('^[a-f0-9]{40}(?:[a-f0-9]{24})?$')][string]$Commit,
    [switch]$Dirty,
    [switch]$Sidecar
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap { [Console]::Error.WriteLine('DTNEXT-ERROR ' + $_.Exception.Message); exit 1 }
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
if (-not $IsWindows -or $repo -notmatch '^[D-Z]:\\') { throw '版本库要求非 C 盘的 Windows 本机仓库。' }
$store = Join-Path $repo 'run/native-gpui/tool-versions'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$bins = [ordered]@{
    'server'        = @{label='服务端';group='server';name='dtnext.exe';rel='target/debug/dtnext.exe'}
    'data-package'  = @{label='资源打包器';group='server';name='data-package.exe';rel='target/debug/data-package.exe'}
    'base-plan'     = @{label='基建规划器';group='base-plan';name='dtnext-base-plan.exe';rel='target/debug/dtnext-base-plan.exe'}
    'battle-solver' = @{label='原生战斗求解器';group='battle-solver';name='battle-solver.exe';rel='target/release/battle-solver.exe'}
    'bridge-cli'    = @{label='客户端桥工具';group=$null;name='il2cpp-bridge.exe';rel='target/debug/il2cpp-bridge.exe'}
    'bridge-dll'    = @{label='客户端桥 DLL（构建产物）';group=$null;name='il2cpp_bridge.dll';rel='target/debug/il2cpp_bridge.dll'}
    'gui'           = @{label='Windows 桌面控制台';group=$null;name='dtnext-gpui.exe';rel='target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe'}
}
function Assert-LocalPath([string]$Path) {
    $path = [IO.Path]::GetFullPath($Path)
    $prefix = $repo.TrimEnd('\') + '\'
    if (-not $path.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) { throw '版本路径超出项目仓库。' }
    for ($node=$path; $node -and ($node.Length -ge $repo.Length); $node=[IO.Path]::GetDirectoryName($node)) {
        $item = Get-Item -LiteralPath $node -Force -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "版本路径包含链接：$node" }
    }
    $path
}
function Read-Object([string]$Path) {
    $path = Assert-LocalPath $Path
    $file = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
    if (-not $file) { return $null }
    if ($file.PSIsContainer -or $file.Length -gt 128KB) { throw "版本文件无效：$path" }
    $v = [IO.File]::ReadAllText($path,$utf8) | ConvertFrom-Json -AsHashtable -Depth 16
    if ($v -isnot [Collections.IDictionary]) { throw "无法读取版本对象：$path" }
    $v
}
function Write-Object([string]$Path,$Value) {
    $path=Assert-LocalPath $Path; $dir=[IO.Path]::GetDirectoryName($path)
    [void][IO.Directory]::CreateDirectory($dir)
    $tmp=Join-Path $dir ('.tmp-'+[guid]::NewGuid().ToString('N'))
    try {
        [IO.File]::WriteAllText($tmp,($Value | ConvertTo-Json -Depth 16 -Compress),$utf8)
        [IO.File]::Move($tmp,$path,$true)
    } finally { [IO.File]::Delete($tmp) }
}
function Group-Members([string]$Group) {
    foreach ($id in $bins.Keys) { if ($bins[$id].group -ceq $Group) { $id } }
}
function Hash-Bytes([byte[]]$Value) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Value)).ToLowerInvariant()
}
function Build-Id([string]$Group,$Files) {
    $lines=@('schema=1',"component=$Group") + @(foreach ($f in $Files) { "$($f.id)=$($f.sha256)" })
    $nl=[string][char]10
    Hash-Bytes ($utf8.GetBytes(($lines -join $nl)+$nl))
}
function Artifact-Digest([string]$Path) {
    $path=Assert-LocalPath $Path
    $s=[IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::ReadWrite)
    try {
        @{sha256=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($s)).ToLowerInvariant();size=$s.Length}
    } finally { $s.Dispose() }
}
function Artifact-Info([string]$Id) {
    $spec=$bins[$Id]; $path=Assert-LocalPath (Join-Path $repo $spec.rel)
    if (-not [IO.File]::Exists($path)) { return $null }
    $digest=Artifact-Digest $path
    $p=$null
    foreach ($loc in @((Join-Path $store "stamps/$Id/$($digest.sha256).json"),($path+'.version.json'))) {
        try {
            $v=Read-Object $loc
            if ($v -and $v.schema -eq 1 -and $v.id -ceq $Id -and $v.sha256 -ceq $digest.sha256 -and
                $v.size -eq $digest.size -and $v.version -cmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?$' -and
                ($null -eq $v.commit -or $v.commit -cmatch '^[a-f0-9]{40}(?:[a-f0-9]{24})?$') -and
                $v.dirty -is [bool] -and ($v.builtAt -is [DateTime] -or $v.builtAt -cmatch '^[0-9:T.Z+-]{10,40}$')) { $p=$v; break }
        } catch { continue } # An invalid optional build stamp does not conceal the executable.
    }
    [ordered]@{
        id=$Id;name=$spec.name;sha256=$digest.sha256;size=$digest.size;path=$path
        version=$(if($p){$p.version});commit=$(if($p){$p.commit});dirty=$(if($p){$p.dirty});builtAt=$(if($p){$p.builtAt})
    }
}
function Public-File($File) {
    $row=[ordered]@{}
    foreach ($name in 'id','name','sha256','size','version','commit','dirty','builtAt') { $row[$name]=$File[$name] }
    $row
}
function Make-Manifest([string]$Group,$Files,$At=$null) {
    [ordered]@{
        schema=1;component=$Group;buildId=(Build-Id $Group $Files);createdAt=$At
        files=@(foreach ($f in $Files) { Public-File $f })
    }
}
function Default-Build([string]$Group) {
    $ids=@(Group-Members $Group)
    $files=@(foreach ($id in $ids) { $f=Artifact-Info $id; if($f){$f} })
    if ($files.Count -ne $ids.Count) { return $null }
    [ordered]@{manifest=(Make-Manifest $Group $files);files=$files}
}
function Archived-Build([string]$Group,[string]$Id,[switch]$Verify) {
    if ($Id -cnotmatch '^[a-f0-9]{64}$') { throw '归档版本 ID 无效。' }
    $dir=Assert-LocalPath (Join-Path $store "archives/$Group/$Id")
    $m=Read-Object (Join-Path $dir 'manifest.json')
    $ids=@(Group-Members $Group)
    if (-not $m -or $m.schema -ne 1 -or $m.component -cne $Group -or $m.buildId -cne $Id -or
        $m.files -isnot [array] -or $m.files.Count -ne $ids.Count) { throw "归档清单无效：$Id" }
    $files=@(for ($i=0;$i -lt $ids.Count;$i++) {
        $f=$m.files[$i]; $member=$ids[$i]
        if ($f -isnot [Collections.IDictionary] -or $f.id -cne $member -or $f.name -cne $bins[$member].name -or
            $f.sha256 -cnotmatch '^[a-f0-9]{64}$' -or $f.size -isnot [long] -or $f.size -le 0) {
            throw '归档包含不受支持的文件。'
        }
        $path=Assert-LocalPath (Join-Path $dir $f.name)
        $file=Get-Item -LiteralPath $path
        if($file.PSIsContainer -or $file.Length -ne $f.size){ throw "归档文件大小不匹配：$($f.name)" }
        if($Verify){
            $digest=Artifact-Digest $path
            if($f.sha256 -cne $digest.sha256 -or $f.size -ne $digest.size){throw "归档文件哈希不匹配：$($f.name)"}
        }
        $copy=Public-File $f; $copy.path=$path; $copy
    })
    if ((Build-Id $Group $files) -cne $Id) { throw '归档版本指纹不匹配。' }
    [ordered]@{manifest=$m;files=$files}
}
function Active-Pointer([string]$Group) {
    $p=Read-Object (Join-Path $store "active/$Group.json")
    if($p -and ($p.schema -ne 1 -or $p.component -cne $Group -or $p.buildId -cnotmatch '^[a-f0-9]{64}$')){
        throw "活动版本指针无效：$Group"
    }
    $p
}
function Active-Build([string]$Group,$Stock) {
    $p=Active-Pointer $Group
    if(-not $p){return $Stock}
    Archived-Build $Group $p.buildId -Verify
}
function Catalogue {
    $stock=@{};$active=@{};$archives=@{};$issues=@{};$selected=@{};$selectionId=@{}
    foreach($g in 'server','base-plan','battle-solver') {
        $stock[$g]=Default-Build $g
        try {
            $selected[$g]=[IO.File]::Exists((Assert-LocalPath (Join-Path $store "active/$g.json")))
            $p=Active-Pointer $g
            $selectionId[$g]=if($p){$p.buildId}elseif($stock[$g]){$stock[$g].manifest.buildId}else{'none'}
            $active[$g]=if($p){Archived-Build $g $p.buildId -Verify}else{$stock[$g]}
        } catch { $active[$g]=$null; $issues[$g]=$_.Exception.Message }
        $dir=Assert-LocalPath (Join-Path $store "archives/$g")
        $archives[$g]=@(if([IO.Directory]::Exists($dir)){
            foreach($folder in Get-ChildItem -LiteralPath $dir -Directory -Force | Sort-Object Name){
                if($folder.Name -cnotmatch '^[a-f0-9]{64}$'){continue}
                try { (Archived-Build $g $folder.Name).manifest }
                catch { [Console]::Error.WriteLine("已跳过归档 $($folder.Name)：$($_.Exception.Message)") }
            }
        })
    }
    $rows=@(foreach($id in $bins.Keys){
        $s=$bins[$id];$g=$s.group
        if($g){
            $a=$active[$g];$f=if($a){$a.files | Where-Object id -CEQ $id}
            [ordered]@{
                id=$id;label=$s.label;group=$g;managed=($g -ceq $id);selected=[bool]$selected[$g];selectionId=$selectionId[$g]
                activePath=$(if($f){$f.path});active=$(if($a){$a.manifest})
                installed=$(if($stock[$g]){$stock[$g].manifest});defaultArtifact=$(if($stock[$g]){$stock[$g].files | Where-Object id -CEQ $id}else{Artifact-Info $id})
                archives=$archives[$g];issue=$issues[$g]
            }
        } else {
            $f=Artifact-Info $id;$m=if($f){Make-Manifest $id @($f)}
            [ordered]@{
                id=$id;label=$s.label;group=$null;managed=$false;selected=$false;activePath=$(if($f){$f.path})
                active=$m;installed=$m;defaultArtifact=$f;archives=@();issue=$null
            }
        }
    })
    [ordered]@{schema=1;components=$rows}
}
function Assert-Expected([string]$Group) {
    if(-not $ExpectedActiveId){throw '需要先刷新并确认当前版本 ID。'}
    $p=Active-Pointer $Group
    $current=if(-not $p){Default-Build $Group}
    $actual=if($p){$p.buildId}elseif($current){$current.manifest.buildId}else{'none'}
    if($actual -cne $ExpectedActiveId){throw '当前版本已变化。请刷新后重新确认。'}
}
if($Action -eq 'list'){Catalogue | ConvertTo-Json -Depth 16 -Compress;return}
if(-not $Component){throw '请选择工具组件。'}
$definition=$bins[$Component];$group=$definition.group
if($Action -eq 'resolve'){
    if($group){
        $s=Active-Build $group (Default-Build $group)
        $f=if($s){$s.files | Where-Object id -CEQ $Component}
    } else { $s=$null;$f=Artifact-Info $Component }
    if(-not $f){throw '缺少工具构建产物，或同组配套文件不齐全。'}
    $files=if($s){$s.files}else{@($f)}
    [ordered]@{
        component=$Component;managed=($group -ceq $Component);group=$group;activePath=$f.path
        buildId=$(if($s){$s.manifest.buildId});files=@($files)
    } | ConvertTo-Json -Depth 16 -Compress
    return
}
if($Action -eq 'stamp'){
    if(-not $Artifact -or -not $Version){throw '标注构建需要实际生成的产物路径及 Cargo 版本。'}
    $path=Assert-LocalPath $Artifact
    $prefix=[IO.Path]::GetFullPath((Join-Path $repo 'target'))+'\'
    if(-not $path.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase) -or [IO.Path]::GetFileName($path) -ine $definition.name){
        throw '只可标注本仓 target 中的对应 Cargo 构建产物。'
    }
    $digest=Artifact-Digest $path
    $stamp=[ordered]@{
        schema=1;id=$Component;sha256=$digest.sha256;size=$digest.size;version=$Version
        commit=$(if($Commit){$Commit});dirty=[bool]$Dirty;builtAt=[DateTime]::UtcNow.ToString('o')
    }
    Write-Object (Join-Path $store "stamps/$Component/$($digest.sha256).json") $stamp
    if($Sidecar){Write-Object ($path+'.version.json') $stamp}
    $stamp | ConvertTo-Json -Compress
    return
}
if($group -cne $Component){throw '此组件不可独立切换；服务端和资源打包器应一起切换。'}
$lockPath=Assert-LocalPath (Join-Path $store 'catalogue.lock')
[void][IO.Directory]::CreateDirectory($store)
try {$lock=[IO.File]::Open($lockPath,[IO.FileMode]::OpenOrCreate,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)}
catch {throw '另一个版本管理操作正在运行，请稍后重试。'}
try {
    $pointer=Assert-LocalPath (Join-Path $store "active/$group.json")
    switch($Action){
        'archive' {
            $b=Default-Build $group
            if(-not $b){throw '缺少此版本所需的本机工具；请先完整构建。'}
            if($BuildId -and $BuildId -cne $b.manifest.buildId){throw '构建产物已变化，请刷新后重试。'}
            $b.manifest.createdAt=[DateTime]::UtcNow.ToString('o')
            $dir=Assert-LocalPath (Join-Path $store "archives/$group/$($b.manifest.buildId)")
            if(-not [IO.Directory]::Exists($dir)){
                $stage=$dir+'.stage-'+[guid]::NewGuid().ToString('N')
                [void][IO.Directory]::CreateDirectory($stage)
                try {
                    foreach($f in $b.files){
                        $dest=Join-Path $stage $f.name
                        [IO.File]::Copy($f.path,$dest)
                        $copy=Artifact-Digest $dest
                        if($f.sha256 -cne $copy.sha256 -or $f.size -ne $copy.size){throw '归档时构建产物已变化。'}
                    }
                    Write-Object (Join-Path $stage 'manifest.json') $b.manifest
                    [IO.Directory]::Move($stage,$dir)
                } finally {
                    if([IO.Directory]::Exists($stage)){
                        foreach($name in @($b.files.name)+'manifest.json'){[IO.File]::Delete((Join-Path $stage $name))}
                        [IO.Directory]::Delete($stage)
                    }
                }
            } else {$null=Archived-Build $group $b.manifest.buildId -Verify}
        }
        'activate' {
            Assert-Expected $group
            if(-not $BuildId){throw '请选择一个已归档版本。'}
            $null=Archived-Build $group $BuildId -Verify
            Write-Object $pointer @{schema=1;component=$group;buildId=$BuildId}
        }
        'default' {
            Assert-Expected $group
            if(-not (Default-Build $group)){throw '默认构建不完整，无法恢复。'}
            [IO.File]::Delete($pointer)
        }
    }
} finally {$lock.Dispose()}
Catalogue | ConvertTo-Json -Depth 16 -Compress
