# Dot-source from build scripts. Track only artifacts that Cargo reports were rebuilt.
function Invoke-VersionedCargo {
    param(
        [Parameter(Mandatory)][string]$Repo,
        [string]$Cargo = 'cargo',
        [Parameter(Mandatory)][string[]]$CargoArguments, [ref]$BuiltArtifacts
    )
    $repo = [IO.Path]::GetFullPath($Repo)
    $manager = Join-Path $repo 'scripts/gpui/tool-versions.ps1'
    $safe = 'safe.directory=' + ($repo -replace '\\','/')
    $commit = $null
    $dirty = $true
    try {
        $h = & git -c $safe -C $repo rev-parse --verify HEAD 2>$null
        if($LASTEXITCODE -eq 0 -and $h -cmatch '^[a-f0-9]{40}(?:[a-f0-9]{24})?$') {
            $commit = [string]$h
            $changes = @(& git -c $safe -C $repo status --porcelain --untracked-files=normal 2>$null)
            $dirty = $LASTEXITCODE -ne 0 -or $changes.Count -gt 0
        }
    } catch { } # Detached source archives still have an exact binary fingerprint and package version.
    . (Join-Path $repo 'scripts/lib/tool-catalog.ps1')
    $catalog = Get-DtnextToolCatalog
    $names = @{}
    foreach ($id in $catalog.Keys) {
        $spec = $catalog[$id]
        if ($spec['Versioned'] -eq $true) { $names[[IO.Path]::GetFileName($spec.WindowsPath)] = $id }
    }
    $artifacts = @{}; $reported = @{}
    & $Cargo @CargoArguments '--message-format=json-render-diagnostics' | ForEach-Object {
        # 跳过普通依赖的产物消息，桥 DLL 没有 executable 字段值，仍需从 filenames 提取。
        if ($_.Contains('"reason":"compiler-artifact"') -and
            $_.Contains('"executable":null') -and -not $_.Contains('il2cpp_bridge.dll')) { return }
        try { $event = $_ | ConvertFrom-Json -AsHashtable -ErrorAction Stop }
        catch { [Console]::Error.WriteLine($_); return }
        if ($event.reason -eq 'compiler-message' -and $event.message.rendered) {
            [Console]::Error.Write($event.message.rendered)
        }
        if ($event.reason -eq 'compiler-artifact' -and
            $event.package_id -cmatch '(?:@|#)([0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?)$') {
            $version = $Matches[1]
            $files = @($event.executable) + @($event.filenames | Where-Object { [IO.Path]::GetFileName($_) -ieq 'il2cpp_bridge.dll' })
            foreach ($file in $files) {
                if (-not $file) { continue }
                $name = [IO.Path]::GetFileName($file)
                $id = $names[$name]
                if($id -and [IO.File]::Exists($file)) {
                    $reported[$name] = $file
                    if($event.fresh -eq $false){$artifacts[$id]=@{file=$file;version=$version}}
                }
            }
        }
    }
    $code = $LASTEXITCODE
    if($null -ne $BuiltArtifacts){$BuiltArtifacts.Value=$reported}
    if ($code -ne 0 -or $artifacts.Count -eq 0) { return [int]$code }
    if ($commit) {
        try {
            $after = & git -c $safe -C $repo rev-parse --verify HEAD 2>$null
            if ($LASTEXITCODE -ne 0 -or $after -cne $commit) { $commit = $null; $dirty = $true }
            $dirty = $dirty -or @(& git -c $safe -C $repo status --porcelain --untracked-files=normal 2>$null).Count -gt 0 -or $LASTEXITCODE -ne 0
        } catch { $commit = $null; $dirty = $true }
    }
    foreach ($id in $artifacts.Keys) {
        $stamp = $artifacts[$id]
        $parameters = @{Action='stamp';Component=$id;Artifact=$stamp.file;Version=$stamp.version;Dirty=$dirty;Sidecar=$true}
        if($commit){$parameters.Commit=$commit}
        & $manager @parameters | Out-Null
        if($LASTEXITCODE -ne 0){[Console]::Error.WriteLine("未能标注 $id 的构建来源；版本目录仍显示文件指纹。")}
    }
    return [int]$code
}
