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
foreach ($platform in ($parts + @('windows-x64-desktop','linux-x64'))) {
    $assets[$platform] = Read-ReleasePackage $Directory $platform $Tag $Commit
}
foreach ($platform in $parts) {
    if ($assets['windows-x64-desktop'].Manifest.sources[$platform].sha256 -cne $assets[$platform].Sha256) {
        throw "Desktop package was assembled from a different $platform build."
    }
}
[IO.File]::WriteAllLines([IO.Path]::GetFullPath((Join-Path $Directory 'SHA256SUMS.txt')),[string[]]$assets.Values.Checksum)
