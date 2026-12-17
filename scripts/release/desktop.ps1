#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [switch]$ManagementOnly, [switch]$FromCore,
    [string]$RuntimeZip, [switch]$Offline
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'archive.ps1')
. (Join-Path $PSScriptRoot 'desktop/runtime.ps1')
. (Join-Path $PSScriptRoot 'desktop/guide.ps1')
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$commit = git -C $repo rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or $commit -cnotmatch '^[a-f0-9]{40}$') { throw 'Could not identify the release commit.' }
$label = Get-ReleaseLabel $commit
$components = [Collections.Generic.List[object]]::new()
$sources = [ordered]@{}
$core = if ($ManagementOnly -and -not $FromCore) { 'windows-x64-service' } else { 'windows-x64-core' }
$bundle = if ($ManagementOnly) { 'windows-x64-management' } else { 'windows-x64-desktop' }
$manifest = [ordered]@{
    schema=1; release=$label; commit=$commit; dirty=$false; platform=$bundle
    builtAt=[DateTimeOffset]::UtcNow.ToString('o'); sources=$sources; components=$components
}

function Copy-PackageFile($Zip, [string]$Path, [string]$Destination) {
    $entries = @($Zip.Entries | Where-Object FullName -CIn @($Path, "./$Path"))
    if ($entries.Count -ne 1 -or $entries[0].Length -eq 0) { throw "Missing or ambiguous package entry: $Path" }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Destination))
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entries[0], $Destination)
}

Write-ReleasePackage $manifest {
    param($stage)
    foreach ($platform in @($core,'windows-x64-gpui')) {
        $part = Read-ReleasePackage $Directory $platform $label $commit
        $sources[$platform] = [ordered]@{ sha256=$part.Sha256; rustc=$part.Manifest.rustc }
        $zip = [IO.Compression.ZipFile]::OpenRead($part.Archive)
        try {
            # Never extract a path supplied by an archive or its manifest.
            $rules = if ($ManagementOnly -and $platform -eq 'windows-x64-core') { 'windows-x64-service' } else { $platform }
            foreach ($rule in & (Join-Path $PSScriptRoot 'components.ps1') $rules -DesktopOnly) {
                $rows = @($part.Manifest.components | Where-Object { $_.id -ceq $rule.Id -and $_.file -ceq $rule.Path })
                if ($rows.Count -ne 1) { throw "Invalid component in $platform package: $($rule.Id)" }
                $dest = Join-Path $stage $rule.Path
                Copy-PackageFile $zip $rule.Path $dest
                Copy-PackageFile $zip "$($rule.Path).version.json" "$dest.version.json"
                $stamp = Get-Content -LiteralPath "$dest.version.json" -Raw | ConvertFrom-Json -AsHashtable
                $hash = (Get-FileHash -LiteralPath $dest).Hash.ToLowerInvariant()
                if ($stamp.schema -ne 1 -or $stamp.id -cne $rule.Id -or $stamp.release -cne $label -or
                    $stamp.commit -cne $commit -or $stamp.dirty -ne $false -or $stamp.sha256 -cne $hash -or
                    $rows[0].sha256 -cne $hash -or $stamp.size -ne (Get-Item -LiteralPath $dest).Length) {
                    throw "Component version or checksum mismatch: $($rule.Id)"
                }
                foreach ($key in @('release','commit','dirty','version','target','profile','size')) {
                    if ($stamp[$key] -cne $rows[0][$key]) { throw "Inconsistent $key on $($rule.Id)" }
                }
                $components.Add($rows[0])
            }
        } finally { $zip.Dispose() }
    }

    # Read public runtime files from the same commit, never from a user's working copy.
    $files = @(
        'LICENSE', 'NOTICE.md', 'THIRD_PARTY.md', 'config/dtnext.toml', 'config/resources.toml'
        'tools/dtnext-gpui/vendor/proc-macro-error2/DTNEXT-PATCH.md'
        'tools/dtnext-gpui/vendor/proc-macro-error2/LICENSE-APACHE'
        'tools/dtnext-gpui/vendor/proc-macro-error2/LICENSE-MIT'
        'scripts/lib/tool-catalog.ps1', 'scripts/lib/desktop/volume.ps1', 'scripts/lib/desktop/management.ps1', 'scripts/lib/desktop/runtime-checks.ps1'
        'scripts/gpui/manage-query.ps1', 'scripts/gpui/base-snapshot.ps1'
        'scripts/lib/desktop/upgrade.ps1', 'scripts/gpui/desktop-update.ps1'
        'scripts/gpui/profile-copy.ps1', 'scripts/gpui/save-action.ps1', 'scripts/gpui/save-base-room.ps1'
        'scripts/gpui/save-overview.ps1', 'scripts/gpui/save-replay.ps1', 'scripts/gpui/save-squad.ps1'
        'scripts/gpui/save-stronghold.ps1', 'scripts/gpui/server-discover.ps1', 'scripts/gpui/tool-versions.ps1'
        'README.md'
    )
    if (-not $ManagementOnly) {
        $files += @(
            'scripts/start-client.ps1', 'scripts/start-history.ps1'
            'scripts/lib/ClientLaunch.psm1', 'scripts/lib/ClientRuntimeAudit.psm1'
            'scripts/lib/desktop/bridge-cli.ps1', 'scripts/lib/desktop/client.ps1', 'scripts/lib/desktop/content-package.ps1'
            'scripts/lib/desktop/plugin-settings.ps1'
            'scripts/gpui/bridge-resolve.ps1', 'scripts/gpui/client-action.ps1', 'scripts/gpui/client-inspect.ps1'
            'scripts/gpui/client-live.ps1', 'scripts/gpui/client-plugins.ps1', 'scripts/gpui/client-remote.ps1'
            'scripts/gpui/friends.ps1', 'scripts/gpui/official-import.ps1'
        )
    }
    $runtime = Join-Path $stage 'runtime.zip'
    git -C $repo archive --format=zip --output=$runtime $commit -- @files
    if ($LASTEXITCODE -ne 0) { throw 'Failed to collect desktop runtime files.' }
    $zip = [IO.Compression.ZipFile]::OpenRead($runtime)
    try {
        foreach ($path in $files) {
            $relative = $path -creplace '^scripts/release/desktop/', ''
            Copy-PackageFile $zip $path (Join-Path $stage $relative)
        }
    } finally { $zip.Dispose() }
    Remove-Item -LiteralPath $runtime -Force
    Export-DesktopGuide $stage -ManagementOnly:$ManagementOnly
    $sources['powershell'] = Add-DesktopRuntime $stage $repo $RuntimeZip -Offline:$Offline
}
