#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')][string]$Tag,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'archive.ps1')
$parts = @('windows-x64-core','windows-x64-gpui')
$assets = [ordered]@{}
foreach ($platform in ($parts + @('windows-x64-desktop','windows-x64-management','linux-x64'))) {
    $assets[$platform] = Read-ReleasePackage $Directory $platform $Tag $Commit
}
foreach ($kind in 'windows-x64-desktop','windows-x64-management') {
    $manifest = $assets[$kind].Manifest
    foreach ($platform in $parts) {
        if ($manifest.sources[$platform].sha256 -cne $assets[$platform].Sha256) {
            throw "$kind was assembled from a different $platform build."
        }
    }
    $base = if ($kind -ceq 'windows-x64-desktop') { 'windows-x64-core' } else { 'windows-x64-service' }
    $expected = @(foreach ($platform in @($base,'windows-x64-gpui')) {
        & (Join-Path $PSScriptRoot 'components.ps1') $platform -DesktopOnly
    })
    if (Compare-Object -ReferenceObject @($expected.Id) -DifferenceObject @($manifest.components.id) -CaseSensitive) {
        throw "Unexpected distribution components: $kind"
    }
    $zip = [IO.Compression.ZipFile]::OpenRead($assets[$kind].Archive)
    try {
        $entries = @($zip.Entries | ForEach-Object { $_.FullName.Replace('\','/') })
        foreach ($path in @($expected.Path) + @('runtime/pwsh/pwsh.exe','runtime/pwsh/hostfxr.dll','runtime/pwsh/LICENSE.txt','runtime/pwsh/ThirdPartyNotices.txt','SHA256SUMS.txt','README.txt')) {
            if (@($entries | Where-Object { $_ -ceq $path }).Count -ne 1) { throw "Missing or duplicate file in $kind : $path" }
        }
        if ($entries -match '^start-gui\.vbs$|^(?:run|tmp|data)/') { throw "Unexpected runtime state in $kind" }
        if ($kind -ceq 'windows-x64-management' -and $entries -match 'il2cpp[-_]|^scripts/gpui/client-') {
            throw 'The management edition must not contain game launch tools.'
        }
    } finally { $zip.Dispose() }
}
[IO.File]::WriteAllLines([IO.Path]::GetFullPath((Join-Path $Directory 'SHA256SUMS.txt')),[string[]]$assets.Values.Checksum)
