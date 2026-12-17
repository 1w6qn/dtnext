#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-service','windows-x64-gpui','linux-x64')][string]$Platform,
    [switch]$DesktopOnly
)

. (Join-Path $PSScriptRoot '../lib/tool-catalog.ps1')
$catalog = Get-DtnextToolCatalog
# The release bootstrap is not a Cargo command or a selectable tool build.
$catalog['launcher'] = @{ Package='dtnext-gpui'; WindowsPath='DoctorateNext.exe'; CheckHelp=$false; Gui=$true }
$service = @('server','data-package','base-plan')
$desktop = $service + @('battle-plan','bridge-cli','bridge-dll','launcher','gui')
foreach ($id in $catalog.Keys) {
    if ($Platform -ceq 'windows-x64-service' -and $id -cnotin $service) { continue }
    if ($DesktopOnly -and $id -cnotin $desktop) { continue }
    $spec = $catalog[$id]
    $gui = $spec['Gui'] -eq $true
    if ($gui -ne ($Platform -ceq 'windows-x64-gpui')) { continue }
    $path = if ($Platform -ceq 'linux-x64') { $spec['UnixPath'] } else { $spec['WindowsPath'] }
    if (-not $path) { continue }
    [pscustomobject]@{
        Id = $id
        Package = $spec.Package
        File = [IO.Path]::GetFileName($path)
        Path = $path
        CheckHelp = $spec['CheckHelp'] -ne $false
        Features = [string[]]@($spec['Features'] | Where-Object { $_ })
    }
}
