#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-service','windows-x64-gpui','linux-x64')][string]$Platform,
    [switch]$DesktopOnly
)

$catalog = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../../tools/xtask/catalog.json') -Raw | ConvertFrom-Json -AsHashtable
foreach ($spec in $catalog) {
    if ($Platform -ceq 'windows-x64-service' -and !$spec['service']) { continue }
    if ($DesktopOnly -and !$spec['desktop']) { continue }
    if (($spec.id -ceq 'gui') -ne ($Platform -ceq 'windows-x64-gpui')) { continue }
    $path = if ($Platform -ceq 'linux-x64') { $spec['unix'] } else { $spec.windows }
    if (-not $path) { continue }
    [pscustomobject]@{
        Id = $spec.id
        Package = $spec.package
        File = [IO.Path]::GetFileName($path)
        Path = $path
        CheckHelp = $spec['checkHelp'] -ne $false
    }
}
